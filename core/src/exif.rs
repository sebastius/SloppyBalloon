//! Where a photo was taken: the GPS position some cameras and phones write into a picture
//! (EXIF, and XMP). Found in JPEG, PNG, WebP and HEIF (HEIC, AVIF), and taken out before a
//! picture is uploaded, leaving the rest (the picture itself, its orientation) as it was.

/// The picture says where it was taken.
#[uniffi::export]
pub fn has_location(data: Vec<u8>) -> bool {
    let mut d = data;
    location(&mut d, false)
}

/// The picture without the place it was taken (unchanged when it has none, or when it is
/// not a JPEG, PNG, WebP or HEIF).
#[uniffi::export]
pub fn without_location(data: Vec<u8>) -> Vec<u8> {
    let mut d = data;
    location(&mut d, true);
    d
}

/// Find (and with strip, remove) the location; whether there was one.
fn location(d: &mut Vec<u8>, strip: bool) -> bool {
    if d.starts_with(&[0xFF, 0xD8]) {
        jpeg(d, strip)
    } else if d.starts_with(b"\x89PNG\r\n\x1a\n") {
        png(d, strip)
    } else if d.len() >= 12 && &d[..4] == b"RIFF" && &d[8..12] == b"WEBP" {
        webp(d, strip)
    } else if d.len() >= 12 && &d[4..8] == b"ftyp" {
        heif(d, strip)
    } else {
        false
    }
}

const EXIF_HEADER: &[u8] = b"Exif\0\0";
const XMP_HEADER: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";

/// XMP that names a place.
fn xmp_has_gps(x: &[u8]) -> bool {
    [&b"GPSLatitude"[..], b"GPSLongitude"]
        .iter()
        .any(|w| x.windows(w.len()).any(|s| s == *w))
}

fn jpeg(d: &mut [u8], strip: bool) -> bool {
    let mut found = false;
    let mut i = 2;
    while i + 4 <= d.len() && d[i] == 0xFF {
        let marker = d[i + 1];
        if marker == 0xD9 || marker == 0xDA {
            break; // the end, or the picture's data: no more metadata
        }
        if (0xD0..=0xD7).contains(&marker) || marker == 0x01 || marker == 0xFF {
            i += if marker == 0xFF { 1 } else { 2 };
            continue;
        }
        let len = u16::from_be_bytes([d[i + 2], d[i + 3]]) as usize;
        let (start, end) = (i + 4, i + 2 + len);
        if len < 2 || end > d.len() {
            break;
        }
        if marker == 0xE1 {
            if d[start..end].starts_with(EXIF_HEADER) {
                found |= tiff(&mut d[start + EXIF_HEADER.len()..end], strip);
            } else if d[start..end].starts_with(XMP_HEADER) && xmp_has_gps(&d[start..end]) {
                found = true;
                // blanked rather than taken out: nothing moves, so the bytes around it cannot
                // become a new part that names a place (in a file made that way, found by
                // fuzzing); spaces are allowed as padding in XMP
                if strip {
                    d[start + XMP_HEADER.len()..end].fill(b' ');
                }
            }
        }
        i = end;
    }
    found
}

fn png(d: &mut Vec<u8>, strip: bool) -> bool {
    let mut found = false;
    let mut drop: Vec<(usize, usize)> = Vec::new();
    let mut i = 8;
    while i + 12 <= d.len() {
        let len = u32::from_be_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]) as usize;
        let (start, end) = (i + 8, i + 8 + len);
        if end + 4 > d.len() {
            break;
        }
        let kind: [u8; 4] = [d[i + 4], d[i + 5], d[i + 6], d[i + 7]];
        match &kind {
            b"eXIf" => {
                if tiff(&mut d[start..end], strip) {
                    found = true;
                    if strip {
                        let crc = crc32fast::hash(&d[i + 4..end]);
                        d[end..end + 4].copy_from_slice(&crc.to_be_bytes());
                    }
                }
            }
            b"iTXt" | b"tEXt" | b"zTXt" if xmp_has_gps(&d[start..end]) => {
                found = true;
                drop.push((i, end + 4));
            }
            b"IEND" => break,
            _ => {}
        }
        i = end + 4;
    }
    if strip {
        for (a, b) in drop.into_iter().rev() {
            d.drain(a..b);
        }
    }
    found
}

fn webp(d: &mut Vec<u8>, strip: bool) -> bool {
    let mut found = false;
    let mut drop: Vec<(usize, usize)> = Vec::new();
    let mut i = 12;
    while i + 8 <= d.len() {
        let len = u32::from_le_bytes([d[i + 4], d[i + 5], d[i + 6], d[i + 7]]) as usize;
        let (start, end) = (i + 8, i + 8 + len);
        if end > d.len() {
            break;
        }
        match &d[i..i + 4] {
            b"EXIF" => {
                let skip = if d[start..end].starts_with(EXIF_HEADER) {
                    EXIF_HEADER.len()
                } else {
                    0
                };
                found |= tiff(&mut d[start + skip..end], strip);
            }
            b"XMP " if xmp_has_gps(&d[start..end]) => {
                found = true;
                drop.push((i, end + (len & 1)));
            }
            _ => {}
        }
        i = end + (len & 1); // chunks are padded to an even length
    }
    if strip && !drop.is_empty() {
        for (a, b) in drop.into_iter().rev() {
            d.drain(a..b.min(d.len()));
        }
        // the RIFF size, and the flags of an extended WebP no longer saying it has XMP
        let size = (d.len() - 8) as u32;
        d[4..8].copy_from_slice(&size.to_le_bytes());
        if d.len() > 20 && &d[12..16] == b"VP8X" {
            d[20] &= !0x04;
        }
    }
    found
}

/// The boxes in d[from..to]: (type, start of the content, end).
fn boxes(d: &[u8], from: usize, to: usize) -> Vec<([u8; 4], usize, usize)> {
    let mut out = Vec::new();
    let mut i = from;
    while i + 8 <= to {
        let size = u32::from_be_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]) as usize;
        let kind = [d[i + 4], d[i + 5], d[i + 6], d[i + 7]];
        let (head, size) = match size {
            0 => (8, to - i),
            1 if i + 16 <= to => {
                let mut b = [0u8; 8];
                b.copy_from_slice(&d[i + 8..i + 16]);
                (16, u64::from_be_bytes(b) as usize)
            }
            1 => break,
            n => (8, n),
        };
        // a size from the file can be anything: past the end, or past what a number holds
        if size < head || i.checked_add(size).is_none_or(|end| end > to) {
            break;
        }
        out.push((kind, i + head, i + size));
        i += size;
    }
    out
}

/// A big-endian number of n bytes (0 to 8) at d[at..].
fn be(d: &[u8], at: usize, n: usize) -> Option<usize> {
    let b = d.get(at..at + n)?;
    Some(b.iter().fold(0usize, |v, x| (v << 8) | *x as usize))
}

/// HEIF (HEIC from phones, AVIF): the EXIF and XMP are items of the meta box, kept where
/// its iloc box says (in mdat, or in idat). Changed in place, their sizes unchanged.
fn heif(d: &mut [u8], strip: bool) -> bool {
    let top = boxes(d, 0, d.len());
    let Some(&(_, ms, me)) = top.iter().find(|b| &b.0 == b"meta") else {
        return false;
    };
    // meta is a full box: version and flags first
    let inner = boxes(d, ms + 4, me);
    let idat = inner.iter().find(|b| &b.0 == b"idat").map(|b| b.1);
    // the items: id -> whether it is EXIF or XMP
    let mut exif_items = Vec::new();
    let mut xmp_items = Vec::new();
    // a box can be empty, even one that should have a version (found by fuzzing)
    if let Some(&(_, is, ie)) = inner.iter().find(|b| &b.0 == b"iinf")
        && is < ie
    {
        let v = d[is];
        let first = is + 4 + if v == 0 { 2 } else { 4 };
        for (kind, s, e) in boxes(d, first, ie) {
            if &kind != b"infe" || s + 4 > e {
                continue;
            }
            let v = d[s];
            if v < 2 {
                continue;
            }
            let idn = if v == 2 { 2 } else { 4 };
            let Some(id) = be(d, s + 4, idn) else {
                continue;
            };
            let t = s + 4 + idn + 2;
            match d.get(t..t + 4) {
                Some(b"Exif") => exif_items.push(id),
                Some(b"mime") => {
                    let ct = &d[(t + 4).min(e)..e];
                    if ct.starts_with(b"application/rdf+xml") {
                        xmp_items.push(id);
                    }
                }
                _ => {}
            }
        }
    }
    if exif_items.is_empty() && xmp_items.is_empty() {
        return false;
    }
    // where the items are: id -> (start, end) in d
    let mut places: Vec<(usize, usize, usize)> = Vec::new();
    if let Some(&(_, ls, le)) = inner.iter().find(|b| &b.0 == b"iloc")
        && ls < le
    {
        let v = d[ls];
        let mut p = ls + 4;
        let (Some(a), Some(b)) = (be(d, p, 1), be(d, p + 1, 1)) else {
            return false;
        };
        let (off_n, len_n, base_n) = (a >> 4, a & 15, b >> 4);
        let idx_n = if v >= 1 { b & 15 } else { 0 };
        p += 2;
        let count_n = if v < 2 { 2 } else { 4 };
        let Some(count) = be(d, p, count_n) else {
            return false;
        };
        p += count_n;
        for _ in 0..count {
            if p > le {
                break;
            }
            let Some(id) = be(d, p, count_n) else { break };
            p += count_n;
            let mut method = 0;
            if v >= 1 {
                method = be(d, p, 2).unwrap_or(0) & 15;
                p += 2;
            }
            p += 2; // data reference index
            let base = be(d, p, base_n).unwrap_or(0);
            p += base_n;
            let Some(mut extents) = be(d, p, 2) else {
                break;
            };
            p += 2;
            // extents of no size are all the same place: one is enough (else a file can ask
            // for the same place 65535 times, each read in full; found by fuzzing)
            if idx_n + off_n + len_n == 0 {
                extents = extents.min(1);
            }
            for _ in 0..extents {
                if p > le {
                    break;
                }
                p += idx_n;
                let off = be(d, p, off_n).unwrap_or(0);
                p += off_n;
                let len = be(d, p, len_n).unwrap_or(0);
                p += len_n;
                // offsets and lengths from the file: added with care, they can be anything
                let start = match method {
                    0 => base.checked_add(off),
                    1 => idat.and_then(|i| i.checked_add(base)?.checked_add(off)),
                    _ => None,
                };
                if let Some(start) = start
                    && start.checked_add(len).is_some_and(|e| e <= d.len())
                {
                    // a length of 0: to the end of the file
                    let end = if len == 0 { d.len() } else { start + len };
                    places.push((id, start, end));
                }
            }
        }
    }
    // the same place twice is read once
    places.sort_unstable();
    places.dedup();
    let mut found = false;
    for &(id, start, end) in &places {
        if exif_items.contains(&id) {
            // first where the TIFF starts, after an "Exif\0\0" most of the time
            let Some(skip) = be(d, start, 4) else {
                continue;
            };
            let Some(t) = start.checked_add(4 + skip) else {
                continue;
            };
            if t < end {
                found |= tiff(&mut d[t..end], strip);
            }
        } else if xmp_items.contains(&id) && xmp_has_gps(&d[start..end]) {
            found = true;
            if strip {
                blank_xmp_gps(&mut d[start..end]);
            }
        }
    }
    found
}

/// In XMP that cannot change size: the GPS properties (exif:GPS...="..." attributes and
/// <exif:GPS...>...</exif:GPS...> elements) become spaces, which leaves valid XML.
fn blank_xmp_gps(x: &mut [u8]) {
    let mut i = 0;
    while let Some(k) = find(&x[i..], b"GPS") {
        let at = i + k;
        // the start of the name (its prefix): back to a space or '<'
        let mut s = at;
        while s > 0 && !matches!(x[s - 1], b' ' | b'\t' | b'\n' | b'\r' | b'<') {
            s -= 1;
        }
        let element = s > 0 && x[s - 1] == b'<';
        let name_end = (at..x.len())
            .find(|&j| !(x[j].is_ascii_alphanumeric() || matches!(x[j], b':' | b'_' | b'-' | b'.')))
            .unwrap_or(x.len());
        let name = x[s..name_end].to_vec();
        let end = if element {
            // to the end of </name>
            let mut close = b"</".to_vec();
            close.extend_from_slice(&name);
            close.push(b'>');
            find(&x[name_end..], &close).map(|c| name_end + c + close.len())
        } else {
            // name="value" or name='value'
            let mut j = name_end;
            while j < x.len() && matches!(x[j], b' ' | b'=') {
                j += 1;
            }
            match x.get(j) {
                Some(&q @ (b'"' | b'\'')) => find(&x[j + 1..], &[q]).map(|c| j + 1 + c + 1),
                _ => None,
            }
        };
        let s = if element { s - 1 } else { s };
        match end {
            Some(e) => {
                x[s..e].fill(b' ');
                i = e;
            }
            None => i = at + 3,
        }
    }
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).position(|w| w == n)
}

/// EXIF's TIFF structure: is there a GPS position, and (strip) take it out in place, its
/// size unchanged: the GPS directory and its values zeroed, its entry gone from the first
/// directory.
fn tiff(t: &mut [u8], strip: bool) -> bool {
    if t.len() < 8 {
        return false;
    }
    let le = match &t[..2] {
        b"II" => true,
        b"MM" => false,
        _ => return false,
    };
    let u16_at = |t: &[u8], at: usize| -> Option<usize> {
        let b = t.get(at..at + 2)?;
        Some(if le {
            u16::from_le_bytes([b[0], b[1]])
        } else {
            u16::from_be_bytes([b[0], b[1]])
        } as usize)
    };
    let u32_at = |t: &[u8], at: usize| -> Option<usize> {
        let b = t.get(at..at + 4)?;
        Some(if le {
            u32::from_le_bytes([b[0], b[1], b[2], b[3]])
        } else {
            u32::from_be_bytes([b[0], b[1], b[2], b[3]])
        } as usize)
    };
    let Some(ifd0) = u32_at(t, 4) else {
        return false;
    };
    let Some(n) = u16_at(t, ifd0) else {
        return false;
    };
    if ifd0 + 2 + 12 * n + 4 > t.len() {
        return false;
    }
    let Some(k) = (0..n).find(|k| u16_at(t, ifd0 + 2 + 12 * k) == Some(0x8825)) else {
        return false;
    };
    let entry = ifd0 + 2 + 12 * k;
    let Some(gps) = u32_at(t, entry + 8) else {
        return false;
    };
    let m = u16_at(t, gps).unwrap_or(0);
    let gps_end = gps + 2 + 12 * m + 4;
    if gps_end > t.len() {
        return false;
    }
    // latitude (2) or longitude (4) with a value
    let found = (0..m).any(|j| {
        let e = gps + 2 + 12 * j;
        matches!(u16_at(t, e), Some(2) | Some(4)) && u32_at(t, e + 4).is_some_and(|c| c > 0)
    });
    if !strip {
        return found;
    }
    // the values kept outside the directory, then the directory
    for j in 0..m {
        let e = gps + 2 + 12 * j;
        let size = match u16_at(t, e) {
            Some(_) => match u16_at(t, e + 2) {
                Some(1 | 2 | 6 | 7) => 1,
                Some(3 | 8) => 2,
                Some(4 | 9 | 11) => 4,
                Some(5 | 10 | 12) => 8,
                _ => 0,
            },
            None => 0,
        };
        let total = size * u32_at(t, e + 4).unwrap_or(0);
        if total > 4
            && let Some(off) = u32_at(t, e + 8)
            && off + total <= t.len()
        {
            t[off..off + total].fill(0);
        }
    }
    t[gps..gps_end].fill(0);
    // the GPS entry out of the first directory: the ones after it (and the next
    // directory's offset) move up, and the count goes down
    let tail = ifd0 + 2 + 12 * n + 4;
    t.copy_within(entry + 12..tail, entry);
    t[tail - 12..tail].fill(0);
    let count = (n - 1) as u16;
    let bytes = if le {
        count.to_le_bytes()
    } else {
        count.to_be_bytes()
    };
    t[ifd0..ifd0 + 2].copy_from_slice(&bytes);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box whose 64-bit size runs past what a number holds (found by fuzzing): no panic.
    #[test]
    fn huge_box_size() {
        let mut d = Vec::new();
        d.extend_from_slice(&[0, 0, 0, 12]);
        d.extend_from_slice(b"ftyp");
        d.extend_from_slice(&[0xff, 0xfe, 0xff, 0xff]);
        d.extend_from_slice(&[0, 0, 0, 1]);
        d.extend_from_slice(b"meta");
        d.extend_from_slice(&[0xff; 8]);
        d.extend_from_slice(&[0xff; 100]);
        assert!(!has_location(d.clone()));
        assert_eq!(without_location(d.clone()), d);
    }

    /// Taking out one XMP part makes the bytes around it into another (found by fuzzing).
    #[test]
    fn nested_xmp() {
        let xmp = |inner: &[u8]| {
            let mut body = XMP_HEADER.to_vec();
            body.extend_from_slice(b"<x exif:GPSLatitude=\"52,1N\"/>");
            body.extend_from_slice(inner);
            let mut seg = vec![0xFF, 0xE1];
            seg.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
            seg.extend_from_slice(&body);
            seg
        };
        // the outer part ends with a fill byte, the inner part's marker follows it
        let inner = xmp(b"");
        let mut d = vec![0xFF, 0xD8, 0xFF];
        let mut outer = xmp(&[0xFF]);
        outer.extend_from_slice(&inner[1..]);
        d.extend_from_slice(&outer);
        d.extend_from_slice(&[0xFF, 0xD9]);
        assert!(has_location(d.clone()));
        assert!(!has_location(without_location(d)));
    }

    #[test]
    fn xmp_blanked() {
        let mut x = br#"<rdf:Description exif:GPSLatitude="52,5N" tiff:Make="Cam" exif:GPSLongitude='4,18E'><exif:GPSAltitude>12</exif:GPSAltitude><tiff:Model>X</tiff:Model></rdf:Description>"#.to_vec();
        let n = x.len();
        blank_xmp_gps(&mut x);
        let t = String::from_utf8(x).unwrap();
        assert_eq!(t.len(), n);
        assert!(!t.contains("GPS"), "{t}");
        assert!(
            t.contains(r#"tiff:Make="Cam""#) && t.contains("<tiff:Model>X</tiff:Model>"),
            "{t}"
        );
        let squeezed = t.split_whitespace().collect::<Vec<_>>().join(" ");
        assert_eq!(
            squeezed,
            r#"<rdf:Description tiff:Make="Cam" > <tiff:Model>X</tiff:Model></rdf:Description>"#
        );
    }
}
