//! The web: previews of links and pictures, and uploading files to a file host.
//!
//! Previews are off unless the app asks: fetching a link tells its site that you saw it.
//! What comes back is raw: a picture's bytes, which the app decodes with its own platform's
//! image library.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use regex::Regex;
use reqwest::{Client, Url};

use crate::conn::runtime;

/// The biggest picture fetched; a bigger one is not shown at all (no half pictures).
pub const IMAGE_MAX: usize = 15 * 1024 * 1024;
/// How much of a page is read for its title and description.
pub const PAGE_MAX: usize = 512 * 1024;

const AGENT: &str = "Sloppy Balloon";

/// A client for the web: the system's certificates, or (verify false) any certificate.
pub(crate) fn client(verify: bool, timeout: Duration) -> Option<Client> {
    Client::builder()
        .user_agent(AGENT)
        .timeout(timeout)
        .tls_danger_accept_invalid_certs(!verify)
        .build()
        .ok()
}

fn preview_client() -> Option<&'static Client> {
    static C: OnceLock<Option<Client>> = OnceLock::new();
    C.get_or_init(|| client(true, Duration::from_secs(20)))
        .as_ref()
}

// ------------------------------------------------------------------ previews

/// What a preview may be: only a picture, or a web page's card too.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum PreviewKind {
    Image,
    Link,
}

/// A picture (image set, no title), or a page's card: title, description, site, maybe a
/// picture.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Preview {
    pub kind: PreviewKind,
    pub title: String,
    pub description: String,
    pub site: String,
    /// the picture's bytes, as the site sent them (PNG, JPEG, GIF, WebP, ...)
    pub image: Option<Vec<u8>>,
}

#[uniffi::export(with_foreign)]
pub trait PreviewListener: Send + Sync {
    /// The preview of url (None: nothing to show). Called from the core's threads.
    fn on_preview(&self, url: String, want: PreviewKind, preview: Option<Preview>);
}

/// Fetch a preview of url in the background; listener hears once.
#[uniffi::export]
pub fn fetch_preview(url: String, want: PreviewKind, listener: Arc<dyn PreviewListener>) {
    runtime().spawn(async move {
        let p = preview(&url, want).await;
        listener.on_preview(url, want, p);
    });
}

enum Got {
    Image(Vec<u8>),
    Page(Vec<u8>),
}

/// GET url: a picture (whole, at most IMAGE_MAX) or the start of a web page.
async fn get(url: &str) -> Option<Got> {
    let u = Url::parse(url).ok()?;
    if !matches!(u.scheme(), "http" | "https") {
        return None;
    }
    let mut r = preview_client()?
        .get(u)
        .header("Accept", "image/*, text/html;q=0.9, */*;q=0.1")
        .send()
        .await
        .ok()?;
    if r.status() != 200 {
        return None;
    }
    let ctype = r
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .map(|v| {
            v.split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase()
        })
        .unwrap_or_default();
    let image = ctype.starts_with("image/");
    if !image && ctype != "text/html" && ctype != "application/xhtml+xml" {
        return None;
    }
    if image && r.content_length().is_some_and(|n| n as usize > IMAGE_MAX) {
        return None;
    }
    let cap = if image { IMAGE_MAX } else { PAGE_MAX };
    let mut data = Vec::new();
    while let Ok(Some(chunk)) = r.chunk().await {
        data.extend_from_slice(&chunk);
        if data.len() >= cap {
            if image {
                return None; // too big: no half pictures
            }
            data.truncate(cap);
            break;
        }
    }
    Some(if image {
        Got::Image(data)
    } else {
        Got::Page(data)
    })
}

async fn preview(url: &str, want: PreviewKind) -> Option<Preview> {
    let page = match get(url).await? {
        Got::Image(data) => {
            return Some(Preview {
                kind: PreviewKind::Image,
                title: String::new(),
                description: String::new(),
                site: String::new(),
                image: Some(data),
            });
        }
        Got::Page(_) if want == PreviewKind::Image => return None,
        Got::Page(p) => p,
    };
    let meta = page_meta(&String::from_utf8_lossy(&page));
    let title = clean(
        &meta
            .get(&["og:title", "twitter:title"])
            .unwrap_or(meta.title.clone()),
        120,
    );
    let description = clean(
        &meta
            .get(&["og:description", "twitter:description", "description"])
            .unwrap_or_default(),
        240,
    );
    if title.is_empty() && description.is_empty() {
        return None;
    }
    let base = Url::parse(url).ok()?;
    let mut site = clean(&meta.get(&["og:site_name"]).unwrap_or_default(), 60);
    if site.is_empty() {
        let host = base.host_str().unwrap_or("");
        site = host.strip_prefix("www.").unwrap_or(host).to_string();
    }
    let mut image = None;
    if let Some(img) = meta.get(&["og:image", "twitter:image"])
        && let Ok(u) = base.join(&unescape(&img))
        && let Some(Got::Image(data)) = get(u.as_str()).await
    {
        image = Some(data);
    }
    Some(Preview {
        kind: PreviewKind::Link,
        title,
        description,
        site,
        image,
    })
}

/// The og:/twitter: meta tags and the title at the start of a page.
#[derive(Default)]
struct Meta {
    tags: Vec<(String, String)>,
    title: String,
}

impl Meta {
    /// The first of these keys that the page has (the first tag of each counts).
    fn get(&self, keys: &[&str]) -> Option<String> {
        keys.iter()
            .find_map(|k| {
                self.tags
                    .iter()
                    .find(|(n, _)| n == k)
                    .map(|(_, v)| v.clone())
            })
            .filter(|v| !v.is_empty())
    }
}

fn page_meta(html: &str) -> Meta {
    static TAG: OnceLock<Regex> = OnceLock::new();
    static ATTR: OnceLock<Regex> = OnceLock::new();
    static TITLE: OnceLock<Regex> = OnceLock::new();
    static BODY: OnceLock<Regex> = OnceLock::new();
    let head = match BODY
        .get_or_init(|| Regex::new(r"(?i)<body").unwrap())
        .find(html)
    {
        Some(m) => &html[..m.start()],
        None => html,
    };
    let mut meta = Meta::default();
    let attr = ATTR.get_or_init(|| {
        Regex::new(
            r#"(?s)([A-Za-z_:][-A-Za-z0-9_:.]*)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+))"#,
        )
        .unwrap()
    });
    for t in TAG
        .get_or_init(|| Regex::new(r"(?is)<meta\b[^>]*>").unwrap())
        .find_iter(head)
    {
        let (mut key, mut content) = (String::new(), None);
        for c in attr.captures_iter(t.as_str()) {
            let v = c
                .get(2)
                .or(c.get(3))
                .or(c.get(4))
                .map_or("", |m| m.as_str());
            match c[1].to_ascii_lowercase().as_str() {
                "property" => key = v.to_lowercase(),
                "name" if key.is_empty() => key = v.to_lowercase(),
                "content" => content = Some(unescape(v)),
                _ => {}
            }
        }
        if let Some(c) = content
            && !key.is_empty()
            && !c.is_empty()
        {
            meta.tags.push((key, c));
        }
    }
    if let Some(c) = TITLE
        .get_or_init(|| Regex::new(r"(?is)<title[^>]*>(.*?)</title").unwrap())
        .captures(head)
    {
        meta.title = unescape(&c[1].chars().take(300).collect::<String>());
    }
    meta
}

/// HTML's character references: numbers, and the names a page's head uses.
fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest[1..]
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '#')
            .map(|e| e + 1)
            .unwrap_or(rest.len());
        let name = &rest[1..end];
        let c = if let Some(n) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
            u32::from_str_radix(n, 16).ok().map(numbered)
        } else if let Some(n) = name.strip_prefix('#') {
            n.parse().ok().map(numbered)
        } else {
            Some(match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => '\u{a0}',
                "hellip" => '…',
                "mdash" => '—',
                "ndash" => '–',
                "lsquo" => '‘',
                "rsquo" => '’',
                "ldquo" => '“',
                "rdquo" => '”',
                "laquo" => '«',
                "raquo" => '»',
                "copy" => '©',
                "reg" => '®',
                "trade" => '™',
                "euro" => '€',
                "middot" => '·',
                "bull" => '•',
                _ => '\0',
            })
            .filter(|&c| c != '\0')
        };
        match c {
            Some(c) if !name.is_empty() => {
                out.push(c);
                rest = &rest[end..];
                rest = rest.strip_prefix(';').unwrap_or(rest);
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// A numbered character reference; nonsense numbers make U+FFFD (as browsers do).
fn numbered(n: u32) -> char {
    char::from_u32(n)
        .filter(|&c| c != '\0')
        .unwrap_or('\u{fffd}')
}

/// Whitespace made single spaces, at most n characters (cut with an ellipsis).
fn clean(s: &str, n: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= n {
        return s;
    }
    let cut: String = s.chars().take(n - 1).collect();
    format!("{}…", cut.trim_end())
}

// ------------------------------------------------------------------ uploads

/// How an upload went.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum UploadResult {
    /// It is there, at this link.
    Done { url: String },
    /// The server said no (status 0: it could not be reached); message: what it said, if
    /// anything.
    Failed { status: u16, message: String },
    /// The Lounge takes no uploads (now).
    NotNow,
    /// The file is bigger than The Lounge takes.
    TooLarge { max: u64 },
    /// The Lounge did not hand out an upload token.
    NoAnswer,
}

#[uniffi::export(with_foreign)]
pub trait UploadListener: Send + Sync {
    /// Called once, from the core's threads.
    fn on_upload(&self, result: UploadResult);
}

/// The file hosts: catbox.moe (kept until nobody opened a file for two years) and its
/// Litterbox (gone after a while).
fn host_api(host: &str) -> &'static str {
    match host {
        "litterbox" => "https://litterbox.catbox.moe/resources/internals/api.php",
        _ => "https://catbox.moe/user/api.php",
    }
}

/// How long Litterbox keeps a file.
pub const LITTERBOX_TIMES: [&str; 4] = ["1h", "12h", "24h", "72h"];

fn part(name: String, content_type: &str, data: Vec<u8>) -> reqwest::multipart::Part {
    let ct = if content_type.is_empty() {
        "application/octet-stream"
    } else {
        content_type
    };
    let p = reqwest::multipart::Part::bytes(data).file_name(name);
    p.mime_str(ct)
        .unwrap_or_else(|_| reqwest::multipart::Part::bytes(Vec::new()))
}

/// Upload a file to a public file host ("catbox" or "litterbox"; litterbox_time is one of
/// LITTERBOX_TIMES).
#[uniffi::export]
pub fn upload_to_host(
    host: String,
    litterbox_time: String,
    name: String,
    content_type: String,
    data: Vec<u8>,
    listener: Arc<dyn UploadListener>,
) {
    runtime().spawn(async move {
        let api = host_api(&host).to_string();
        listener.on_upload(to_host(&api, &host, litterbox_time, name, content_type, data).await);
    });
}

async fn to_host(
    api: &str,
    host: &str,
    litterbox_time: String,
    name: String,
    content_type: String,
    data: Vec<u8>,
) -> UploadResult {
    {
        let mut form = reqwest::multipart::Form::new().text("reqtype", "fileupload");
        if host == "litterbox" {
            let t = if LITTERBOX_TIMES.contains(&litterbox_time.as_str()) {
                litterbox_time
            } else {
                "24h".into()
            };
            form = form.text("time", t);
        }
        form = form.part("fileToUpload", part(name, &content_type, data));
        let Some(c) = client(true, Duration::from_secs(300)) else {
            return UploadResult::Failed {
                status: 0,
                message: String::new(),
            };
        };
        match c.post(api).multipart(form).send().await {
            Err(e) => UploadResult::Failed {
                status: 0,
                message: e.to_string(),
            },
            Ok(r) => {
                let status = r.status().as_u16();
                let body = r.text().await.unwrap_or_default();
                let body = body.trim();
                if status == 200 && body.starts_with("https://") {
                    UploadResult::Done {
                        url: body.split_whitespace().next().unwrap_or(body).to_string(),
                    }
                } else {
                    UploadResult::Failed {
                        status,
                        message: body.chars().take(200).collect(),
                    }
                }
            }
        }
    }
}

/// The second half of an upload to The Lounge: POST the file with the token it gave.
pub(crate) async fn lounge_post(
    base: Url,
    verify: bool,
    token: &str,
    name: String,
    content_type: String,
    data: Vec<u8>,
) -> UploadResult {
    let Some(c) = client(verify, Duration::from_secs(300)) else {
        return UploadResult::Failed {
            status: 0,
            message: String::new(),
        };
    };
    let Ok(to) = base.join(&format!("uploads/new/{token}")) else {
        return UploadResult::Failed {
            status: 0,
            message: String::new(),
        };
    };
    let form = reqwest::multipart::Form::new().part("file", part(name, &content_type, data));
    match c.post(to).multipart(form).send().await {
        Err(e) => UploadResult::Failed {
            status: 0,
            message: e.to_string(),
        },
        Ok(r) => {
            let status = r.status().as_u16();
            let j: serde_json::Value =
                serde_json::from_str(&r.text().await.unwrap_or_default()).unwrap_or_default();
            match j
                .get("url")
                .and_then(|u| u.as_str())
                .and_then(|u| base.join(u).ok())
            {
                Some(u) if status == 200 => UploadResult::Done { url: u.to_string() },
                _ => UploadResult::Failed {
                    status,
                    message: j
                        .get("error")
                        .and_then(|e| e.as_str())
                        .unwrap_or("")
                        .to_string(),
                },
            }
        }
    }
}

/// The Lounge's web address, ending in a slash (its uploads are relative to it).
pub(crate) fn lounge_base(url: &str) -> Option<Url> {
    let mut u = url.trim().to_string();
    if !u.contains("://") {
        u = format!("https://{u}");
    }
    if !u.ends_with('/') {
        u.push('/');
    }
    Url::parse(&u).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meta() {
        let m = page_meta(
            r#"<html><head><title> A &amp; B
            page </title><meta property="og:title" content="The &quot;title&quot;">
            <META name=description content='Short &#8211; and &#x2014; sweet'>
            <meta property="og:image" content="/img.png?a=1&amp;b=2"></head>
            <body><meta property="og:description" content="not in the head">"#,
        );
        assert_eq!(m.get(&["og:title"]).as_deref(), Some("The \"title\""));
        assert_eq!(
            m.get(&["og:description", "description"]).as_deref(),
            Some("Short – and — sweet")
        );
        assert_eq!(clean(&m.title, 120), "A & B page");
        assert_eq!(m.get(&["og:image"]).as_deref(), Some("/img.png?a=1&b=2"));
        assert_eq!(clean("a  b\n c", 10), "a b c");
        assert_eq!(clean("abcdefghij klm", 10), "abcdefghi…");
        assert_eq!(unescape("x & y &bogus; &#0; &"), "x & y &bogus; \u{fffd} &");
    }

    /// A made-up catbox on localhost: answers each request with (status, body); gives back
    /// the requests it got.
    fn fake_host(
        answers: Vec<(u16, &'static str)>,
    ) -> (String, std::thread::JoinHandle<Vec<String>>) {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/api.php", l.local_addr().unwrap());
        let t = std::thread::spawn(move || {
            let mut got = Vec::new();
            for (status, body) in answers {
                let (mut s, _) = l.accept().unwrap();
                let mut req = Vec::new();
                let mut buf = [0u8; 65536];
                loop {
                    let n = s.read(&mut buf).unwrap();
                    req.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&req);
                    if let Some(h) = text.find("\r\n\r\n") {
                        let len = text[..h]
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse::<usize>().unwrap())
                            })
                            .unwrap_or(0);
                        if req.len() >= h + 4 + len {
                            break;
                        }
                    }
                }
                got.push(String::from_utf8_lossy(&req).into_owned());
                write!(
                    s,
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
            got
        });
        (url, t)
    }

    #[test]
    fn host_uploads() {
        let (api, server) = fake_host(vec![
            (200, "https://files.catbox.moe/abc123.png\n"),
            (412, "No file given"),
            (500, ""),
        ]);
        let up = |host: &str, time: &str| {
            runtime().block_on(to_host(
                &api,
                host,
                time.into(),
                "a picture.png".into(),
                "image/png".into(),
                b"PNGDATA".to_vec(),
            ))
        };
        assert_eq!(
            up("catbox", ""),
            UploadResult::Done {
                url: "https://files.catbox.moe/abc123.png".into()
            }
        );
        assert_eq!(
            up("litterbox", "1h"),
            UploadResult::Failed {
                status: 412,
                message: "No file given".into()
            }
        );
        assert_eq!(
            up("litterbox", "forever"),
            UploadResult::Failed {
                status: 500,
                message: String::new()
            }
        );
        let reqs = server.join().unwrap();
        assert!(reqs[0].contains("name=\"reqtype\"\r\n\r\nfileupload"));
        assert!(reqs[0].contains("name=\"fileToUpload\"; filename=\"a picture.png\"\r\nContent-Type: image/png\r\n\r\nPNGDATA"));
        assert!(!reqs[0].contains("name=\"time\""));
        assert!(reqs[1].contains("name=\"time\"\r\n\r\n1h"));
        assert!(reqs[2].contains("name=\"time\"\r\n\r\n24h")); // not one of Litterbox's: a day
        // nobody there
        let r = runtime().block_on(to_host(
            "http://127.0.0.1:9/x",
            "catbox",
            String::new(),
            "a".into(),
            String::new(),
            vec![1],
        ));
        assert!(matches!(r, UploadResult::Failed { status: 0, .. }), "{r:?}");
    }

    #[test]
    fn bases() {
        assert_eq!(
            lounge_base("chat.example.org").unwrap().as_str(),
            "https://chat.example.org/"
        );
        assert_eq!(
            lounge_base("http://example.org/lounge")
                .unwrap()
                .join("uploads/new/t")
                .unwrap()
                .as_str(),
            "http://example.org/lounge/uploads/new/t"
        );
    }
}
