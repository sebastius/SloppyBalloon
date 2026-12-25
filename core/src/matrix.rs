//! A Matrix account in the model, through matrix-rust-sdk: the account is a network, its rooms
//! are buffers (private conversations as queries), grouped by their space.
//!
//! Each room's messages come from the SDK's timeline, which already folds edits, reactions,
//! deletions and replies into the message they belong to and decrypts what it can (later
//! too, when a key arrives). A timeline item becomes one line; when the item changes, the
//! line changes (LineChanged).
//!
//! The account-level things (logging in, the session to keep) reach the app as
//! [`MatrixEvent`]s; the session is the app's to keep safe (the keyring), as is the
//! passphrase of the store (encryption keys and the room cache) in `store_dir`.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eyeball_im::VectorDiff;
use futures_util::StreamExt;
use matrix_sdk::authentication::AuthSession;
use matrix_sdk::authentication::matrix::MatrixSession;
use matrix_sdk::authentication::oauth::OAuthSession;
use matrix_sdk::authentication::oauth::registration::{
    ApplicationType, ClientMetadata, Localized, OAuthGrantType,
};
use matrix_sdk::config::SyncSettings;
use matrix_sdk::encryption::recovery::RecoveryState;
use matrix_sdk::encryption::verification::{
    SasState, SasVerification, Verification, VerificationRequest, VerificationRequestState,
};
use matrix_sdk::encryption::{BackupDownloadStrategy, EncryptionSettings, VerificationState};
use matrix_sdk::room::edit::EditedContent;
use matrix_sdk::ruma::api::client::directory::get_public_rooms_filtered;
use matrix_sdk::ruma::api::client::room::{Visibility, create_room};
use matrix_sdk::ruma::directory::Filter;
use matrix_sdk::ruma::events::InitialStateEvent;
use matrix_sdk::ruma::events::key::verification::request::ToDeviceKeyVerificationRequestEvent;
use matrix_sdk::ruma::events::room::encryption::RoomEncryptionEventContent;
use matrix_sdk::ruma::events::room::message::{
    MessageType, RoomMessageEventContent, RoomMessageEventContentWithoutRelation,
};
use matrix_sdk::ruma::events::room::power_levels::UserPowerLevel;
use matrix_sdk::ruma::events::space::child::SpaceChildEventContent;
use matrix_sdk::ruma::profile::{ProfileFieldName, ProfileFieldValue};
use matrix_sdk::ruma::serde::Raw;
use matrix_sdk::ruma::{EventId, OwnedEventId, OwnedRoomId, OwnedUserId, RoomId, UserId};
use matrix_sdk::store::RoomLoadSettings;
use matrix_sdk::utils::UrlOrQuery;
use matrix_sdk::{Client, LoopCtrl, Room, RoomMemberships, SessionChange};
use matrix_sdk_ui::timeline::{
    AttachmentConfig, AttachmentSource, EventTimelineItem, MembershipChange, MsgLikeKind, RoomExt,
    Timeline, TimelineDetails, TimelineEventItemId, TimelineFocus, TimelineItem,
    TimelineItemContent,
};
use tokio::task::JoinHandle;
use url::Url;
// only for its "bundled" feature: the SQLite the store uses, built in
use rusqlite as _;

use crate::commands::{self, Input};
use crate::conn::runtime;
use crate::model::{
    BufferKind, Line, LineKind, Member, ModelEvent, NetStatus, Quote, Reaction, Session,
};
use crate::proto::ISupport;

/// How to reach and log in to a Matrix account.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct MatrixConfig {
    /// The server: a name (matrix.org) or a URL (https://matrix.example.org).
    pub homeserver: String,
    /// What the account is called in the app.
    pub name: String,
    /// The user to log in as (alice, or @alice:example.org), with password: only when there
    /// is no session yet.
    pub user: String,
    pub password: String,
    /// A session from an earlier login (MatrixEvent::Session), as the core gave it; "" none.
    pub session: String,
    /// Where the account keeps its encryption keys and cache: a folder of its own.
    pub store_dir: String,
    /// The passphrase the store is encrypted with; the same every time.
    pub store_passphrase: String,
    /// The name of this device, as others see it.
    pub device_name: String,
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum MatrixEvent {
    /// Logged in: keep the session (and give it back in MatrixConfig.session next time).
    /// Also when the tokens were renewed.
    Session { session: String, user_id: String },
    /// The server did not let us in: password wrong (or none), or the session ended.
    LoginFailed { message: String },
    /// Log in in the browser: open url; the browser comes back to us when done.
    OpenUrl { url: String },
    /// Something went wrong connecting or syncing; we try again.
    Error { message: String },
    /// The account's keys: recovery is "enabled", "disabled" (not set up), "incomplete"
    /// (set up, but this device lacks the keys: ask for the recovery key) or "unknown";
    /// verified: this device is trusted by the account.
    Security { recovery: String, verified: bool },
    /// Recovery was set up: the key to write down (asked for on a new device).
    RecoveryKey { key: String },
    /// Someone's character, from their profile: nick (as in the lines) appears as character.
    Appears {
        user_id: String,
        nick: String,
        character: String,
    },
    /// A file sent with send_file is in the room (error empty), or could not be sent.
    FileSent {
        buffer: u64,
        name: String,
        error: String,
    },
    /// What fetch_media got: the file (or its small picture: preview), its type and name;
    /// error: why not.
    Media {
        buffer: u64,
        msgid: String,
        preview: bool,
        data: Vec<u8>,
        mime: String,
        name: String,
        error: String,
    },
    /// The people we ignore (user ids), at login and whenever that changes.
    Ignored { users: Vec<String> },
    /// What find_rooms found for search (error: why it found nothing).
    RoomsFound {
        search: String,
        rooms: Vec<PublicRoom>,
        error: String,
    },
    /// We were invited to a room: its buffer (under the group "invites") shows it until we
    /// join (accept_invite) or close it (declines).
    Invited {
        buffer: u64,
        room: String,
        inviter: String,
        direct: bool,
    },
    /// Our character went into our profile (saved), or could not (the server keeps no such
    /// field: say it in the room instead).
    CharacterSaved { saved: bool },
    /// A device being verified (flow: its id for verify_*). state: "requested" (another
    /// device asks: accept or cancel), "waiting" (for the other device), "emojis" (compare
    /// them: confirm or mismatch), "done" or "cancelled" (reason says why).
    Verification {
        flow: String,
        user: String,
        device: String,
        state: String,
        emojis: Vec<String>,
        reason: String,
    },
}

/// A room in a server's room directory.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PublicRoom {
    /// What to join it by: its address (#room:server) if it has one, else its id.
    pub address: String,
    pub name: String,
    pub topic: String,
    pub members: u64,
}

#[uniffi::export(with_foreign)]
pub trait MatrixListener: Send + Sync {
    fn on_event(&self, event: MatrixEvent);
}

/// A room we show: its buffer, its timeline and what came from it.
struct RoomState {
    buf: u64,
    timeline: Option<Arc<Timeline>>,
    /// the timeline item's unique id -> (our line id, the line as last shown)
    lines: HashMap<String, (u64, Line)>,
    tasks: Vec<JoinHandle<()>>,
}

/// A thread we show in a buffer of its own.
struct ThreadState {
    room: OwnedRoomId,
    root: OwnedEventId,
    timeline: Option<Arc<Timeline>>,
    lines: HashMap<String, (u64, Line)>,
    tasks: Vec<JoinHandle<()>>,
}

#[derive(Default)]
struct State {
    net: u64,
    rooms: HashMap<OwnedRoomId, RoomState>,
    by_buf: HashMap<u64, OwnedRoomId>,
    /// rooms we were told about but are no longer in: left
    gone: HashSet<OwnedRoomId>,
    tasks: Vec<JoinHandle<()>>,
    /// threads shown, by their buffer
    threads: HashMap<u64, ThreadState>,
    /// the people whose character we asked their profile for
    looked_up: HashSet<OwnedUserId>,
    /// invitations shown, with their buffer
    invites: HashMap<OwnedRoomId, u64>,
    /// invitations accepted here: their room is shown once joined
    accepting: HashSet<OwnedRoomId>,
    /// Buffers asking for older messages now, and those whose start is shown.
    paginating: HashSet<u64>,
    at_start: HashSet<u64>,
    /// verifications going on, by flow id
    requests: HashMap<String, VerificationRequest>,
    sas: HashMap<String, SasVerification>,
}

struct Inner {
    session: Arc<Session>,
    app: Arc<dyn MatrixListener>,
    config: Mutex<MatrixConfig>,
    client: Mutex<Option<Client>>,
    state: Mutex<State>,
}

/// A Matrix account with its rooms in the session.
#[derive(uniffi::Object)]
pub struct MatrixAccount {
    inner: Arc<Inner>,
}

/// How the app calls itself to the server when logging in in the browser.
const APP_NAME: &str = "Sloppy Balloon";
const HOME_PAGE: &str = "https://sebastius.github.io/SloppyBalloon/";
/// The profile field with the character someone appears as.
const CHARACTER_FIELD: &str = "io.github.sebastius.balloon.character";

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[uniffi::export]
impl MatrixAccount {
    #[uniffi::constructor]
    pub fn new(
        session: Arc<Session>,
        config: MatrixConfig,
        listener: Arc<dyn MatrixListener>,
    ) -> Arc<Self> {
        let name = if config.name.is_empty() {
            config.homeserver.clone()
        } else {
            config.name.clone()
        };
        let net = session.edit(|e| e.add_network(&name, &config.user, ISupport::new()));
        let inner = Arc::new(Inner {
            session,
            app: listener,
            config: Mutex::new(config),
            client: Mutex::new(None),
            state: Mutex::new(State {
                net,
                ..State::default()
            }),
        });
        Arc::new(MatrixAccount { inner })
    }

    /// The account's network in the session.
    pub fn network(&self) -> u64 {
        lock(&self.inner.state).net
    }

    pub fn connect(&self) {
        self.disconnect();
        let inner = self.inner.clone();
        let task = runtime().spawn(async move { inner.run().await });
        lock(&self.inner.state).tasks.push(task);
    }

    pub fn disconnect(&self) {
        let tasks: Vec<JoinHandle<()>> = {
            let mut st = lock(&self.inner.state);
            let mut v = std::mem::take(&mut st.tasks);
            for r in st.rooms.values_mut() {
                v.append(&mut r.tasks);
                r.timeline = None;
            }
            for t in st.threads.values_mut() {
                v.append(&mut t.tasks);
                t.timeline = None;
            }
            // characters may have changed by the next time
            st.looked_up.clear();
            v
        };
        for t in tasks {
            t.abort();
        }
        *lock(&self.inner.client) = None;
        let net = self.network();
        self.inner
            .session
            .edit(|e| e.set_status(net, NetStatus::Disconnected));
    }

    /// Take the account out of the session (on removing it).
    pub fn remove(&self) {
        self.disconnect();
        let net = self.network();
        self.inner.session.edit(|e| e.remove_network(net));
    }

    pub fn set_config(&self, config: MatrixConfig) {
        let net = self.network();
        let name = config.name.clone();
        *lock(&self.inner.config) = config;
        if !name.is_empty() {
            self.inner.session.edit(|e| e.set_net_name(net, &name));
        }
    }

    pub fn is_connected(&self) -> bool {
        lock(&self.inner.client).is_some()
    }

    /// A line typed in buffer: a message, or one of the few commands Matrix has here.
    pub fn input(&self, buffer: u64, text: String) -> Input {
        if let Some((cmd, rest)) = commands::split(&text) {
            match cmd.as_str() {
                "me" => self.say(buffer, rest.to_string(), true),
                "clear" => {
                    self.inner.session.clear(buffer);
                    return Input::Clear { buffer };
                }
                "appear" | "appears" | "look" | "avatar" => {
                    return Input::Appear {
                        buffer,
                        character: rest.trim().to_string(),
                    };
                }
                "notice" => self.inner.send(buffer, MessageType::notice_plain(rest)),
                "ignore" | "unignore" if !rest.trim().is_empty() => {
                    self.ignore_user(buffer, rest.trim().to_string(), cmd == "ignore");
                }
                "ignore" => {
                    let inner = self.inner.clone();
                    runtime().spawn(async move {
                        let Some(client) = inner.client() else { return };
                        let users: Vec<String> = client
                            .subscribe_to_ignore_user_list_changes()
                            .get()
                            .iter()
                            .map(|u| u.to_string())
                            .collect();
                        let l = if users.is_empty() {
                            Line::coded(LineKind::Info, "ignore-none", vec![])
                        } else {
                            Line::coded(LineKind::Info, "ignore-list", vec![users.join(", ")])
                        };
                        inner.session.edit(|e| e.add_line(buffer, l));
                    });
                }
                "join" | "j" if !rest.trim().is_empty() => {
                    let inner = self.inner.clone();
                    let what = rest.trim().to_string();
                    runtime().spawn(async move { inner.join(buffer, &what).await });
                }
                "topic" => {
                    let inner = self.inner.clone();
                    let topic = rest.trim().to_string();
                    runtime().spawn(async move {
                        if let Some(room) = inner.room(buffer)
                            && let Err(e) = room.set_room_topic(&topic).await
                        {
                            inner.failed(buffer, &e.to_string());
                        }
                    });
                }
                "part" | "leave" | "close" => {
                    let inner = self.inner.clone();
                    runtime().spawn(async move { inner.leave(buffer).await });
                }
                _ => {
                    self.inner.session.edit(|e| {
                        e.add_line(
                            buffer,
                            Line::coded(LineKind::Error, "unknown-command", vec![cmd]),
                        )
                    });
                }
            }
            return Input::Done;
        }
        self.say(buffer, commands::message(&text).to_string(), false);
        Input::Done
    }

    /// Say text in buffer as a message, also when it starts with "/"; action: an emote.
    pub fn say(&self, buffer: u64, text: String, action: bool) {
        let text = text.replace('\n', " ");
        let content = if action {
            MessageType::emote_plain(text)
        } else {
            MessageType::text_plain(text)
        };
        self.inner.send(buffer, content);
    }

    /// Answer the line with msgid in buffer.
    pub fn reply(&self, buffer: u64, msgid: String, text: String) {
        let inner = self.inner.clone();
        runtime().spawn(async move {
            let (Some(tl), Ok(id)) = (inner.timeline(buffer), EventId::parse(&msgid)) else {
                return;
            };
            let content = RoomMessageEventContentWithoutRelation::text_plain(text);
            if let Err(e) = tl.send_reply(content, id).await {
                inner.failed(buffer, &e.to_string());
            }
        });
    }

    /// Change the text of our own line with msgid.
    pub fn edit(&self, buffer: u64, msgid: String, text: String) {
        let inner = self.inner.clone();
        runtime().spawn(async move {
            let (Some(tl), Ok(id)) = (inner.timeline(buffer), EventId::parse(&msgid)) else {
                return;
            };
            let content = EditedContent::RoomMessage(
                RoomMessageEventContentWithoutRelation::text_plain(text),
            );
            if let Err(e) = tl.edit(&TimelineEventItemId::EventId(id), content).await {
                inner.failed(buffer, &e.to_string());
            }
        });
    }

    /// Delete the line with msgid (ours, or anyone's with the power to).
    pub fn delete(&self, buffer: u64, msgid: String) {
        let inner = self.inner.clone();
        runtime().spawn(async move {
            let (Some(tl), Ok(id)) = (inner.timeline(buffer), EventId::parse(&msgid)) else {
                return;
            };
            if let Err(e) = tl.redact(&TimelineEventItemId::EventId(id), None).await {
                inner.failed(buffer, &e.to_string());
            }
        });
    }

    /// React to the line with msgid with key (an emoji); again: take the reaction back.
    pub fn react(&self, buffer: u64, msgid: String, key: String) {
        let inner = self.inner.clone();
        runtime().spawn(async move {
            let (Some(tl), Ok(id)) = (inner.timeline(buffer), EventId::parse(&msgid)) else {
                return;
            };
            if let Err(e) = tl
                .toggle_reaction(&TimelineEventItemId::EventId(id), &key)
                .await
            {
                inner.failed(buffer, &e.to_string());
            }
        });
    }

    /// We are typing in buffer (or stopped).
    pub fn typing(&self, buffer: u64, typing: bool) {
        let inner = self.inner.clone();
        runtime().spawn(async move {
            if let Some(room) = inner.room(buffer) {
                let _ = room.typing_notice(typing).await;
            }
        });
    }

    /// The user looks at buffer: mark it read.
    pub fn seen(&self, buffer: u64) {
        let inner = self.inner.clone();
        runtime().spawn(async move {
            if let Some(tl) = inner.timeline(buffer) {
                let _ = tl
                    .mark_as_read(matrix_sdk::ruma::api::client::receipt::create_receipt::v3::ReceiptType::Read)
                    .await;
            }
        });
    }

    /// Older messages in buffer, before what is there: one request at a time, and none once
    /// the room's start is reached.
    pub fn more(&self, buffer: u64) {
        {
            let mut st = lock(&self.inner.state);
            if st.at_start.contains(&buffer) || !st.paginating.insert(buffer) {
                return;
            }
        }
        let inner = self.inner.clone();
        runtime().spawn(async move {
            let start = match inner.timeline(buffer) {
                Some(tl) => tl.paginate_backwards(50).await.unwrap_or(false),
                None => false,
            };
            let mut st = lock(&inner.state);
            st.paginating.remove(&buffer);
            if start {
                st.at_start.insert(buffer);
            }
        });
    }

    /// Unlock the encryption keys kept on the server (key backup) with the recovery key
    /// (or passphrase). The answer comes as an Info or Error line in the server window.
    pub fn recover(&self, key: String) {
        let inner = self.inner.clone();
        runtime().spawn(async move {
            let Some(client) = inner.client() else {
                return;
            };
            let server = inner.server_buf();
            match client.encryption().recovery().recover(key.trim()).await {
                Ok(()) => inner
                    .session
                    .edit(|e| e.add_line(server, Line::coded(LineKind::Info, "recovered", vec![]))),
                Err(err) => inner.session.edit(|e| {
                    e.add_line(
                        server,
                        Line::coded(LineKind::Error, "recover-failed", vec![err.to_string()]),
                    )
                }),
            }
            inner.security(&client);
        });
    }

    /// Set up recovery (key backup and secret storage): the key comes as RecoveryKey.
    pub fn enable_recovery(&self) {
        let inner = self.inner.clone();
        runtime().spawn(async move {
            let Some(client) = inner.client() else {
                return;
            };
            match client.encryption().recovery().enable().await {
                Ok(key) => inner.app.on_event(MatrixEvent::RecoveryKey { key }),
                Err(e) => inner.app.on_event(MatrixEvent::Error {
                    message: e.to_string(),
                }),
            }
            inner.security(&client);
        });
    }

    /// Verify this device with another of the account's devices (they get asked).
    pub fn verify_self(&self) {
        let inner = self.inner.clone();
        runtime().spawn(async move {
            let Some(client) = inner.client() else {
                return;
            };
            let Some(me) = client.user_id().map(ToOwned::to_owned) else {
                return;
            };
            let req = match client.encryption().get_user_identity(&me).await {
                Ok(Some(id)) => id.request_verification().await.map_err(|e| e.to_string()),
                Ok(None) => Err("no-identity".to_string()),
                Err(e) => Err(e.to_string()),
            };
            match req {
                Ok(req) => inner.follow_request(req),
                Err(reason) => inner.app.on_event(MatrixEvent::Verification {
                    flow: String::new(),
                    user: me.to_string(),
                    device: String::new(),
                    state: "cancelled".into(),
                    emojis: Vec::new(),
                    reason,
                }),
            }
        });
    }

    /// Go along with a verification another device asked for.
    pub fn verify_accept(&self, flow: String) {
        let req = lock(&self.inner.state).requests.get(&flow).cloned();
        if let Some(req) = req {
            runtime().spawn(async move {
                let _ = req.accept().await;
            });
        }
    }

    /// The emojis are the same on both devices: trust it.
    pub fn verify_confirm(&self, flow: String) {
        let sas = lock(&self.inner.state).sas.get(&flow).cloned();
        if let Some(sas) = sas {
            runtime().spawn(async move {
                let _ = sas.confirm().await;
            });
        }
    }

    /// The emojis differ: stop, trusting nothing.
    pub fn verify_mismatch(&self, flow: String) {
        let sas = lock(&self.inner.state).sas.get(&flow).cloned();
        if let Some(sas) = sas {
            runtime().spawn(async move {
                let _ = sas.mismatch().await;
            });
        }
    }

    /// Keep our character in our profile, for the others to see (CharacterSaved says how
    /// it went).
    pub fn set_character(&self, character: String) {
        let inner = self.inner.clone();
        runtime().spawn(async move {
            let Some(client) = inner.client() else {
                return;
            };
            let saved = match ProfileFieldValue::new(CHARACTER_FIELD, serde_json::json!(character))
            {
                Ok(v) => client.account().set_profile_field(v).await.is_ok(),
                Err(_) => false,
            };
            inner.app.on_event(MatrixEvent::CharacterSaved { saved });
        });
    }

    /// Show the thread of the message msgid (in buffer) in a buffer of its own: its id.
    pub fn open_thread(&self, buffer: u64, msgid: String) -> Option<u64> {
        let inner = &self.inner;
        let root = EventId::parse(&msgid).ok()?;
        let room = inner.room(buffer)?;
        let rid = room.room_id().to_owned();
        let known = lock(&inner.state)
            .threads
            .iter()
            .find(|(_, t)| t.room == rid && t.root == root)
            .map(|(b, _)| *b);
        if known.is_some() {
            return known;
        }
        let net = inner.net();
        let buf = inner.session.edit(|e| {
            let (group, encrypted, text) = match e.st.bufs.get(&buffer) {
                Some(b) => (
                    b.group.clone(),
                    b.encrypted,
                    b.lines
                        .iter()
                        .rev()
                        .find(|l| l.msgid == msgid)
                        .map(|l| l.text.clone())
                        .unwrap_or_default(),
                ),
                None => (String::new(), false, String::new()),
            };
            let mut title: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if title.chars().count() > 30 {
                title = title.chars().take(29).collect::<String>() + "…";
            }
            let b = e.buffer(net, &format!("{rid}/{root}"), BufferKind::Channel);
            e.set_room(b, &format!("🧵 {title}"), &group, encrypted);
            e.set_joined(b, true);
            b
        });
        {
            let mut st = lock(&inner.state);
            st.by_buf.insert(buf, rid.clone());
            st.threads.insert(
                buf,
                ThreadState {
                    room: rid,
                    root: root.clone(),
                    timeline: None,
                    lines: HashMap::new(),
                    tasks: Vec::new(),
                },
            );
        }
        inner.start_thread(room, buf, root);
        Some(buf)
    }

    /// Ignore someone (on: or stop): a user id, or the name of someone in buffer's room. The
    /// server then sends nothing more of theirs, invitations included.
    pub fn ignore_user(&self, buffer: u64, who: String, on: bool) {
        let inner = self.inner.clone();
        runtime().spawn(async move {
            let Some(client) = inner.client() else { return };
            let user = match UserId::parse(who.as_str()) {
                Ok(u) => Some(u),
                Err(_) => match inner.room(buffer) {
                    Some(room) => room
                        .members(RoomMemberships::ACTIVE)
                        .await
                        .ok()
                        .and_then(|ms| {
                            ms.into_iter()
                                .find(|m| {
                                    m.name() == who
                                        || m.user_id().localpart().eq_ignore_ascii_case(&who)
                                })
                                .map(|m| m.user_id().to_owned())
                        }),
                    None => None,
                },
            };
            let Some(user) = user else {
                inner.failed(buffer, &format!("no one called {who}"));
                return;
            };
            let r = if on {
                client.account().ignore_user(&user).await
            } else {
                client.account().unignore_user(&user).await
            };
            let code = if on { "ignoring" } else { "not-ignoring" };
            match r {
                Ok(()) => inner.session.edit(|e| {
                    e.add_line(
                        buffer,
                        Line::coded(LineKind::Info, code, vec![user.to_string()]),
                    )
                }),
                Err(e) => inner.failed(buffer, &e.to_string()),
            }
        });
    }

    /// Report the message msgid in buffer to the homeserver's administrators.
    pub fn report(&self, buffer: u64, msgid: String, reason: String) {
        let inner = self.inner.clone();
        runtime().spawn(async move {
            let (Some(room), Ok(id)) = (inner.room(buffer), EventId::parse(&msgid)) else {
                return;
            };
            let reason = Some(reason).filter(|r| !r.trim().is_empty());
            match room.report_content(id, reason).await {
                Ok(_) => inner
                    .session
                    .edit(|e| e.add_line(buffer, Line::coded(LineKind::Info, "reported", vec![]))),
                Err(e) => inner.failed(buffer, &e.to_string()),
            }
        });
    }

    /// The file of message msgid in buffer, through our own homeserver (decrypted when it was
    /// encrypted); preview: a small picture of it, for an image only. A Media event.
    pub fn fetch_media(&self, buffer: u64, msgid: String, preview: bool) {
        use matrix_sdk::media::{MediaFormat, MediaRequestParameters, MediaThumbnailSettings};
        use matrix_sdk::ruma::events::room::MediaSource;
        let inner = self.inner.clone();
        runtime().spawn(async move {
            let got: Result<(Vec<u8>, String, String), String> = async {
                let tl = inner.timeline(buffer).ok_or("not in the room")?;
                let client = inner.client().ok_or("not connected")?;
                let id = EventId::parse(&msgid).map_err(|e| e.to_string())?;
                let item = tl.item_by_event_id(&id).await.ok_or("no such message")?;
                let TimelineItemContent::MsgLike(m) = item.content() else {
                    return Err("not a file".into());
                };
                let MsgLikeKind::Message(msg) = &m.kind else {
                    return Err("not a file".into());
                };
                let name = media_name(msg.msgtype());
                let (source, thumb, mime, size) = match msg.msgtype() {
                    MessageType::Image(c) => {
                        let i = c.info.as_deref();
                        (
                            c.source.clone(),
                            i.and_then(|i| i.thumbnail_source.clone()),
                            i.and_then(|i| i.mimetype.clone()),
                            i.and_then(|i| i.size).map(u64::from),
                        )
                    }
                    MessageType::Video(c) => {
                        let i = c.info.as_deref();
                        (
                            c.source.clone(),
                            i.and_then(|i| i.thumbnail_source.clone()),
                            i.and_then(|i| i.mimetype.clone()),
                            i.and_then(|i| i.size).map(u64::from),
                        )
                    }
                    MessageType::Audio(c) => {
                        let i = c.info.as_deref();
                        (
                            c.source.clone(),
                            None,
                            i.and_then(|i| i.mimetype.clone()),
                            i.and_then(|i| i.size).map(u64::from),
                        )
                    }
                    MessageType::File(c) => {
                        let i = c.info.as_deref();
                        (
                            c.source.clone(),
                            i.and_then(|i| i.thumbnail_source.clone()),
                            i.and_then(|i| i.mimetype.clone()),
                            i.and_then(|i| i.size).map(u64::from),
                        )
                    }
                    _ => return Err("not a file".into()),
                };
                let media = client.media();
                let get = |source: MediaSource, format: MediaFormat| {
                    let media = media.clone();
                    async move {
                        media
                            .get_media_content(&MediaRequestParameters { source, format }, true)
                            .await
                            .map_err(|e| e.to_string())
                    }
                };
                let small = || {
                    MediaFormat::Thumbnail(MediaThumbnailSettings::new(
                        800u32.into(),
                        600u32.into(),
                    ))
                };
                let data = if !preview {
                    get(source, MediaFormat::File).await?
                } else if let Some(t) = thumb {
                    // the sender's own small picture (encrypted too, when the file is)
                    get(t, MediaFormat::File).await?
                } else if !matches!(msg.msgtype(), MessageType::Image(_)) {
                    return Err("no picture".into());
                } else if let MediaSource::Plain(_) = &source {
                    // the server makes a small one; or else the picture itself
                    match get(source.clone(), small()).await {
                        Ok(d) => d,
                        Err(_) => get(source, MediaFormat::File).await?,
                    }
                } else if size.is_none_or(|s| s <= MAX_PREVIEW_FILE) {
                    get(source, MediaFormat::File).await?
                } else {
                    return Err("too big for a preview".into());
                };
                let mime = if preview {
                    String::new()
                } else {
                    mime.unwrap_or_default()
                };
                Ok((data, mime, name))
            }
            .await;
            let (data, mime, name, error) = match got {
                Ok((d, m, n)) => (d, m, n, String::new()),
                Err(e) => (vec![], String::new(), String::new(), e),
            };
            inner.app.on_event(MatrixEvent::Media {
                buffer,
                msgid,
                preview,
                data,
                mime,
                name,
                error,
            });
        });
    }

    /// Send a file to the room of buffer, through our own homeserver: encrypted when the
    /// room is. Pictures, video and sound go as such, the rest as a file. FileSent after.
    pub fn send_file(&self, buffer: u64, name: String, mime: String, data: Vec<u8>) {
        let inner = self.inner.clone();
        runtime().spawn(async move {
            let mime = mime
                .parse::<mime::Mime>()
                .unwrap_or(mime::APPLICATION_OCTET_STREAM);
            let error = match (inner.timeline(buffer), inner.room(buffer)) {
                (None, None) => "not in the room".to_string(),
                // the room's timeline is still being set up: straight to the room
                (None, Some(room)) => match room
                    .send_attachment(
                        name.clone(),
                        &mime,
                        data,
                        matrix_sdk::attachment::AttachmentConfig::new(),
                    )
                    .await
                {
                    Ok(_) => String::new(),
                    Err(e) => e.to_string(),
                },
                (Some(tl), _) => {
                    let source = AttachmentSource::Data {
                        bytes: data,
                        filename: name.clone(),
                    };
                    match tl
                        .send_attachment(source, mime, AttachmentConfig::default())
                        .await
                    {
                        Ok(()) => String::new(),
                        Err(e) => e.to_string(),
                    }
                }
            };
            inner.app.on_event(MatrixEvent::FileSent {
                buffer,
                name,
                error,
            });
        });
    }

    /// Look in the room directory of server ("": our own) for rooms matching search
    /// (everything when empty): RoomsFound.
    pub fn find_rooms(&self, search: String, server: String) {
        let inner = self.inner.clone();
        runtime().spawn(async move {
            let found = inner.find_rooms(&search, &server).await;
            let (rooms, error) = match found {
                Ok(r) => (r, String::new()),
                Err(e) => (Vec::new(), e),
            };
            inner.app.on_event(MatrixEvent::RoomsFound {
                search,
                rooms,
                error,
            });
        });
    }

    /// Join a room by its address or id, and show it.
    pub fn join_room(&self, address: String) {
        let inner = self.inner.clone();
        runtime().spawn(async move {
            let buf = inner.server_buf();
            inner.join(buf, &address).await
        });
    }

    /// Make a room (public: in the directory, anyone may join; else by invitation) and
    /// show it.
    pub fn create_room(&self, name: String, topic: String, public: bool, encrypted: bool) {
        let inner = self.inner.clone();
        runtime().spawn(async move {
            let Some(client) = inner.client() else {
                return;
            };
            let mut req = create_room::v3::Request::new();
            req.name = Some(name).filter(|n| !n.trim().is_empty());
            req.topic = Some(topic).filter(|t| !t.trim().is_empty());
            if public {
                req.visibility = Visibility::Public;
                req.preset = Some(create_room::v3::RoomPreset::PublicChat);
            } else {
                req.preset = Some(create_room::v3::RoomPreset::PrivateChat);
            }
            if encrypted {
                let ev = InitialStateEvent::with_empty_state_key(
                    RoomEncryptionEventContent::with_recommended_defaults(),
                );
                if let Ok(raw) = Raw::new(&ev) {
                    req.initial_state.push(raw.cast_unchecked());
                }
            }
            match client.create_room(req).await {
                Ok(room) => inner.show_when_joined(room.room_id()),
                Err(e) => inner.failed(inner.server_buf(), &e.to_string()),
            }
        });
    }

    /// Join the room of the invitation shown in buffer.
    pub fn accept_invite(&self, buffer: u64) {
        let inner = self.inner.clone();
        runtime().spawn(async move {
            let Some(room) = inner.room(buffer) else {
                return;
            };
            lock(&inner.state)
                .accepting
                .insert(room.room_id().to_owned());
            if let Err(e) = room.join().await {
                lock(&inner.state).accepting.remove(room.room_id());
                inner.failed(buffer, &e.to_string());
            }
        });
    }

    pub fn verify_cancel(&self, flow: String) {
        let (req, sas) = {
            let st = lock(&self.inner.state);
            (st.requests.get(&flow).cloned(), st.sas.get(&flow).cloned())
        };
        runtime().spawn(async move {
            if let Some(sas) = sas {
                let _ = sas.cancel().await;
            } else if let Some(req) = req {
                let _ = req.cancel().await;
            }
        });
    }
}

/// The SDK's files in a store directory, removed (only those: the directory may hold more).
fn fresh_store(dir: &std::path::Path) {
    for name in ["state", "crypto", "event-cache", "media"] {
        for end in ["", "-wal", "-shm", "-journal"] {
            let _ = std::fs::remove_file(dir.join(format!("matrix-sdk-{name}.sqlite3{end}")));
        }
    }
}

impl Inner {
    fn client(&self) -> Option<Client> {
        lock(&self.client).clone()
    }

    /// Ask someone's profile for their character, once: Appears when they have one.
    fn look_up(&self, user: &UserId, nick: &str) {
        if !lock(&self.state).looked_up.insert(user.to_owned()) {
            return;
        }
        let Some(client) = self.client() else {
            return;
        };
        let (user, nick, app) = (user.to_owned(), nick.to_string(), self.app.clone());
        runtime().spawn(async move {
            let field = ProfileFieldName::from(CHARACTER_FIELD);
            if let Ok(Some(v)) = client
                .account()
                .fetch_profile_field_of(user.clone(), field)
                .await
                && let Some(character) = v.value().as_str().filter(|c| !c.is_empty())
            {
                app.on_event(MatrixEvent::Appears {
                    user_id: user.to_string(),
                    nick,
                    character: character.to_string(),
                });
            }
        });
    }

    /// Tell the app how the account's keys are.
    fn security(&self, client: &Client) {
        let e = client.encryption();
        let recovery = match e.recovery().state() {
            RecoveryState::Enabled => "enabled",
            RecoveryState::Disabled => "disabled",
            RecoveryState::Incomplete => "incomplete",
            RecoveryState::Unknown => "unknown",
        };
        let verified = matches!(e.verification_state().get(), VerificationState::Verified);
        self.app.on_event(MatrixEvent::Security {
            recovery: recovery.into(),
            verified,
        });
    }

    fn verification(
        &self,
        flow: &str,
        user: &str,
        device: &str,
        state: &str,
        emojis: Vec<String>,
        reason: &str,
    ) {
        self.app.on_event(MatrixEvent::Verification {
            flow: flow.into(),
            user: user.into(),
            device: device.into(),
            state: state.into(),
            emojis,
            reason: reason.into(),
        });
    }

    /// Follow a verification request to its end, telling the app each step.
    fn follow_request(self: &Arc<Self>, req: VerificationRequest) {
        let flow = req.flow_id().to_string();
        lock(&self.state).requests.insert(flow.clone(), req.clone());
        let weak = Arc::downgrade(self);
        runtime().spawn(async move {
            let user = req.other_user_id().to_string();
            let mut changes = req.changes();
            let mut state = req.state();
            loop {
                let Some(inner) = weak.upgrade() else {
                    return;
                };
                match &state {
                    VerificationRequestState::Created { .. } => {
                        inner.verification(&flow, &user, "", "waiting", Vec::new(), "");
                    }
                    VerificationRequestState::Requested {
                        other_device_data, ..
                    } => {
                        let device = other_device_data
                            .display_name()
                            .unwrap_or(other_device_data.device_id().as_str())
                            .to_string();
                        inner.verification(&flow, &user, &device, "requested", Vec::new(), "");
                    }
                    VerificationRequestState::Ready { .. } => {
                        inner.verification(&flow, &user, "", "waiting", Vec::new(), "");
                        // who asked starts the comparing
                        if req.we_started()
                            && let Ok(Some(sas)) = req.start_sas().await
                        {
                            inner.follow_sas(sas, flow.clone());
                            return;
                        }
                    }
                    VerificationRequestState::Transitioned { verification } => {
                        if let Verification::SasV1(sas) = verification {
                            inner.follow_sas(sas.clone(), flow.clone());
                        } else {
                            let _ = req.cancel().await;
                        }
                        return;
                    }
                    VerificationRequestState::Done => {
                        inner.verification(&flow, &user, "", "done", Vec::new(), "");
                        lock(&inner.state).requests.remove(&flow);
                        return;
                    }
                    VerificationRequestState::Cancelled(info) => {
                        inner.verification(
                            &flow,
                            &user,
                            "",
                            "cancelled",
                            Vec::new(),
                            info.reason(),
                        );
                        lock(&inner.state).requests.remove(&flow);
                        return;
                    }
                }
                drop(inner);
                match changes.next().await {
                    Some(s) => state = s,
                    None => return,
                }
            }
        });
    }

    /// Comparing emojis: accept their start, show the emojis, then done or cancelled.
    fn follow_sas(self: &Arc<Self>, sas: SasVerification, flow: String) {
        lock(&self.state).sas.insert(flow.clone(), sas.clone());
        let weak = Arc::downgrade(self);
        runtime().spawn(async move {
            let user = sas.other_user_id().to_string();
            let device = sas
                .other_device()
                .display_name()
                .unwrap_or(sas.other_device().device_id().as_str())
                .to_string();
            let mut changes = sas.changes();
            let mut state = sas.state();
            loop {
                let Some(inner) = weak.upgrade() else {
                    return;
                };
                match &state {
                    SasState::Started { .. } if !sas.we_started() => {
                        let _ = sas.accept().await;
                    }
                    SasState::KeysExchanged { .. } => {
                        let emojis = match sas.emoji() {
                            Some(e) => e
                                .iter()
                                .map(|e| format!("{} {}", e.symbol, e.description))
                                .collect(),
                            None => sas
                                .decimals()
                                .map(|(a, b, c)| vec![format!("{a} {b} {c}")])
                                .unwrap_or_default(),
                        };
                        inner.verification(&flow, &user, &device, "emojis", emojis, "");
                    }
                    SasState::Confirmed => {
                        inner.verification(&flow, &user, &device, "waiting", Vec::new(), "");
                    }
                    SasState::Done { .. } => {
                        inner.verification(&flow, &user, &device, "done", Vec::new(), "");
                        let mut st = lock(&inner.state);
                        st.sas.remove(&flow);
                        st.requests.remove(&flow);
                        drop(st);
                        if let Some(c) = inner.client() {
                            inner.security(&c);
                        }
                        return;
                    }
                    SasState::Cancelled(info) => {
                        inner.verification(
                            &flow,
                            &user,
                            &device,
                            "cancelled",
                            Vec::new(),
                            info.reason(),
                        );
                        let mut st = lock(&inner.state);
                        st.sas.remove(&flow);
                        st.requests.remove(&flow);
                        return;
                    }
                    _ => {}
                }
                drop(inner);
                match changes.next().await {
                    Some(s) => state = s,
                    None => return,
                }
            }
        });
    }

    fn net(&self) -> u64 {
        lock(&self.state).net
    }

    fn server_buf(&self) -> u64 {
        let net = self.net();
        self.session
            .read(|s| s.nets.get(&net).map(|n| n.server))
            .unwrap_or(0)
    }

    fn room(&self, buf: u64) -> Option<Room> {
        let id = lock(&self.state).by_buf.get(&buf).cloned()?;
        self.client()?.get_room(&id)
    }

    fn timeline(&self, buf: u64) -> Option<Arc<Timeline>> {
        let st = lock(&self.state);
        if let Some(t) = st.threads.get(&buf) {
            return t.timeline.clone();
        }
        let id = st.by_buf.get(&buf)?;
        st.rooms.get(id)?.timeline.clone()
    }

    fn failed(&self, buf: u64, message: &str) {
        self.session.edit(|e| {
            e.add_line(
                buf,
                Line::coded(LineKind::Error, "matrix", vec![message.to_string()]),
            )
        });
    }

    fn send(self: &Arc<Self>, buf: u64, msgtype: MessageType) {
        let inner = self.clone();
        runtime().spawn(async move {
            let Some(tl) = inner.timeline(buf) else {
                inner.session.edit(|e| {
                    e.add_line(buf, Line::coded(LineKind::Error, "not-connected", vec![]))
                });
                return;
            };
            let content = RoomMessageEventContent::new(msgtype);
            if let Err(e) = tl.send(content.into()).await {
                inner.failed(buf, &e.to_string());
            }
        });
    }

    async fn join(self: &Arc<Self>, buf: u64, what: &str) {
        let Some(client) = self.client() else {
            return;
        };
        let r = match matrix_sdk::ruma::OwnedRoomOrAliasId::try_from(what) {
            Ok(id) => client
                .join_room_by_id_or_alias(&id, &[])
                .await
                .map(|room| self.show_when_joined(room.room_id())),
            Err(e) => {
                self.failed(buf, &e.to_string());
                return;
            }
        };
        if let Err(e) = r {
            self.failed(buf, &e.to_string());
        }
    }

    /// Show the room once it has its buffer (now, if it has one already).
    fn show_when_joined(&self, id: &RoomId) {
        let buf = {
            let mut st = lock(&self.state);
            let b = st.rooms.get(id).map(|r| r.buf);
            if b.is_none() {
                st.accepting.insert(id.to_owned());
            }
            b
        };
        if let Some(buffer) = buf {
            self.session
                .edit(|e| e.emit(ModelEvent::WantOpen { buffer }));
        }
    }

    async fn find_rooms(&self, search: &str, server: &str) -> Result<Vec<PublicRoom>, String> {
        let client = self.client().ok_or("not connected")?;
        let mut req = get_public_rooms_filtered::v3::Request::new();
        let mut filter = Filter::new();
        filter.generic_search_term = Some(search.trim().to_string()).filter(|s| !s.is_empty());
        req.filter = filter;
        req.limit = Some(50u32.into());
        if !server.trim().is_empty() {
            req.server = Some(
                matrix_sdk::ruma::OwnedServerName::try_from(server.trim())
                    .map_err(|e| e.to_string())?,
            );
        }
        let res = client
            .public_rooms_filtered(req)
            .await
            .map_err(|e| e.to_string())?;
        Ok(res
            .chunk
            .into_iter()
            .map(|r| PublicRoom {
                address: r
                    .canonical_alias
                    .as_ref()
                    .map(|a| a.to_string())
                    .unwrap_or_else(|| r.room_id.to_string()),
                name: r
                    .name
                    .clone()
                    .or_else(|| r.canonical_alias.as_ref().map(|a| a.to_string()))
                    .unwrap_or_else(|| r.room_id.to_string()),
                topic: r.topic.unwrap_or_default(),
                members: u64::from(r.num_joined_members),
            })
            .collect())
    }

    async fn leave(self: &Arc<Self>, buf: u64) {
        let thread = lock(&self.state).threads.remove(&buf);
        if let Some(t) = thread {
            for task in t.tasks {
                task.abort();
            }
            lock(&self.state).by_buf.remove(&buf);
            self.session.edit(|e| e.remove_buffer(buf));
            return;
        }
        if let Some(room) = self.room(buf)
            && let Err(e) = room.leave().await
        {
            self.failed(buf, &e.to_string());
        }
    }

    fn status(&self, status: NetStatus) {
        let net = self.net();
        self.session.edit(|e| e.set_status(net, status));
    }

    /// Log in (or take up the session), then sync until disconnected.
    async fn run(self: Arc<Self>) {
        let config = lock(&self.config).clone();
        self.status(NetStatus::Connecting {
            host: config.homeserver.clone(),
        });
        let client = loop {
            match self.login(&config).await {
                Ok(Some(c)) => break c,
                Ok(None) => {
                    self.status(NetStatus::Disconnected);
                    return;
                }
                Err(e) => {
                    self.app.on_event(MatrixEvent::Error { message: e });
                    self.status(NetStatus::WaitingToReconnect);
                    tokio::time::sleep(Duration::from_secs(15)).await;
                    self.status(NetStatus::Connecting {
                        host: config.homeserver.clone(),
                    });
                }
            }
        };
        *lock(&self.client) = Some(client.clone());
        let me = client.user_id().map(|u| u.to_string()).unwrap_or_default();
        let own = match client.account().get_display_name().await {
            Ok(Some(n)) => n,
            _ => client
                .user_id()
                .map(|u| u.localpart().to_string())
                .unwrap_or_default(),
        };
        let net = self.net();
        self.session.edit(|e| e.set_own_nick(net, &own));

        // tokens renewed: the app keeps the new session; ended: log in again
        let watch = {
            let inner = Arc::downgrade(&self);
            let client = client.clone();
            let mut changes = client.subscribe_to_session_changes();
            runtime().spawn(async move {
                while let Ok(change) = changes.recv().await {
                    let Some(inner) = inner.upgrade() else {
                        return;
                    };
                    match change {
                        SessionChange::TokensRefreshed => inner.keep_session(&client, &me),
                        SessionChange::UnknownToken(_) => {
                            inner.app.on_event(MatrixEvent::LoginFailed {
                                message: "session ended".into(),
                            });
                        }
                    }
                }
            })
        };
        lock(&self.state).tasks.push(watch);
        // the tokens may have been renewed before the watch began (taking up a session whose
        // access token had run out renews it at the first request, and the old refresh token
        // is then used up): the session as it is now, kept
        let user = client.user_id().map(|u| u.to_string()).unwrap_or_default();
        self.keep_session(&client, &user);

        // the people we ignore (on all our devices): the app hides what they said
        let ignoring = {
            let inner = Arc::downgrade(&self);
            let mut list = client.subscribe_to_ignore_user_list_changes();
            runtime().spawn(async move {
                let mut users = list.get();
                loop {
                    let Some(i) = inner.upgrade() else { return };
                    i.app.on_event(MatrixEvent::Ignored {
                        users: users.iter().map(|u| u.to_string()).collect(),
                    });
                    drop(i);
                    match list.next().await {
                        Some(u) => users = u,
                        None => return,
                    }
                }
            })
        };
        lock(&self.state).tasks.push(ignoring);

        // the keys: tell the app how they are, and when that changes
        let recovery = {
            let inner = Arc::downgrade(&self);
            let c = client.clone();
            let mut states = c.encryption().recovery().state_stream();
            runtime().spawn(async move {
                while states.next().await.is_some() {
                    let Some(inner) = inner.upgrade() else {
                        return;
                    };
                    inner.security(&c);
                }
            })
        };
        let verified = {
            let inner = Arc::downgrade(&self);
            let c = client.clone();
            let mut states = c.encryption().verification_state();
            runtime().spawn(async move {
                while states.next().await.is_some() {
                    let Some(inner) = inner.upgrade() else {
                        return;
                    };
                    inner.security(&c);
                }
            })
        };
        lock(&self.state).tasks.extend([recovery, verified]);
        // another device asks to verify
        let weak = Arc::downgrade(&self);
        client.add_event_handler(move |ev: ToDeviceKeyVerificationRequestEvent, c: Client| {
            let weak = weak.clone();
            async move {
                if let Some(req) = c
                    .encryption()
                    .get_verification_request(&ev.sender, &ev.content.transaction_id)
                    .await
                    && let Some(inner) = weak.upgrade()
                {
                    inner.follow_request(req);
                }
            }
        });

        self.status(NetStatus::LoggingIn);
        // the first sync: what is there (rooms, their state), then the rooms in the model
        let settings = SyncSettings::default().timeout(Duration::from_secs(30));
        loop {
            match client.sync_once(SyncSettings::default()).await {
                Ok(_) => break,
                Err(e) => {
                    self.app.on_event(MatrixEvent::Error {
                        message: e.to_string(),
                    });
                    self.status(NetStatus::WaitingToReconnect);
                    tokio::time::sleep(Duration::from_secs(15)).await;
                }
            }
        }
        self.status(NetStatus::Connected);
        self.rooms(&client).await;
        client
            .encryption()
            .wait_for_e2ee_initialization_tasks()
            .await;
        self.security(&client);
        let weak = Arc::downgrade(&self);
        let c = client.clone();
        let _ = client
            .sync_with_result_callback(settings, move |r| {
                let weak = weak.clone();
                let c = c.clone();
                async move {
                    let Some(inner) = weak.upgrade() else {
                        return Ok(LoopCtrl::Break);
                    };
                    match r {
                        Ok(_) => {
                            inner.status(NetStatus::Connected);
                            inner.rooms(&c).await;
                        }
                        Err(e) => {
                            inner.app.on_event(MatrixEvent::Error {
                                message: e.to_string(),
                            });
                            inner.status(NetStatus::WaitingToReconnect);
                            tokio::time::sleep(Duration::from_secs(5)).await;
                        }
                    }
                    Ok(LoopCtrl::Continue)
                }
            })
            .await;
    }

    /// A client logged in, with the session or else the password; None: no way in (the app
    /// heard LoginFailed). Err: try again later.
    async fn login(&self, config: &MatrixConfig) -> Result<Option<Client>, String> {
        let passphrase = Some(config.store_passphrase.as_str()).filter(|p| !p.is_empty());
        if config.session.is_empty() {
            // signing in anew makes a new device: the store of the one before cannot be used
            // by it (the SDK refuses a store of another device)
            fresh_store(std::path::Path::new(&config.store_dir));
        }
        let client = Client::builder()
            .server_name_or_homeserver_url(&config.homeserver)
            .sqlite_store(&config.store_dir, passphrase)
            .with_encryption_settings(EncryptionSettings {
                auto_enable_cross_signing: true,
                backup_download_strategy: BackupDownloadStrategy::AfterDecryptionFailure,
                auto_enable_backups: true,
            })
            .handle_refresh_tokens()
            .build()
            .await
            .map_err(|e| e.to_string())?;
        if !config.session.is_empty() {
            // a session of the browser login ({"oauth": ...}), or of a password
            let oauth = serde_json::from_str::<serde_json::Value>(&config.session)
                .ok()
                .and_then(|v| v.get("oauth").cloned())
                .and_then(|o| serde_json::from_value::<OAuthSession>(o).ok());
            if let Some(s) = oauth {
                client
                    .oauth()
                    .restore_session(s, RoomLoadSettings::default())
                    .await
                    .map_err(|e| e.to_string())?;
                return Ok(Some(client));
            }
            if let Ok(s) = serde_json::from_str::<MatrixSession>(&config.session) {
                client
                    .matrix_auth()
                    .restore_session(s, RoomLoadSettings::default())
                    .await
                    .map_err(|e| e.to_string())?;
                return Ok(Some(client));
            }
        }
        if config.password.is_empty() {
            // no password: in the browser, when the server logs in that way
            if client.oauth().server_metadata().await.is_ok() {
                return self.login_browser(client).await;
            }
            self.app.on_event(MatrixEvent::LoginFailed {
                message: "no password".into(),
            });
            return Ok(None);
        }
        let device = if config.device_name.is_empty() {
            "Sloppy Balloon"
        } else {
            &config.device_name
        };
        match client
            .matrix_auth()
            .login_username(&config.user, &config.password)
            .initial_device_display_name(device)
            .request_refresh_token()
            .send()
            .await
        {
            Ok(r) => {
                self.keep_session(&client, r.user_id.as_ref());
                Ok(Some(client))
            }
            Err(e) => {
                let forbidden = e
                    .as_client_api_error()
                    .is_some_and(|c| c.status_code.as_u16() == 403);
                if forbidden {
                    self.app.on_event(MatrixEvent::LoginFailed {
                        message: e.to_string(),
                    });
                    Ok(None)
                } else {
                    Err(e.to_string())
                }
            }
        }
    }

    /// Log in in the browser (OAuth 2.0, as with MAS): the app opens the server's page, which
    /// sends the browser back to a little server of ours on 127.0.0.1 with the answer.
    async fn login_browser(&self, client: Client) -> Result<Option<Client>, String> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let redirect =
            Url::parse(&format!("http://127.0.0.1:{port}/")).map_err(|e| e.to_string())?;
        let mut metadata = ClientMetadata::new(
            ApplicationType::Native,
            vec![OAuthGrantType::AuthorizationCode {
                redirect_uris: vec![redirect.clone()],
            }],
            Localized::new(
                Url::parse(HOME_PAGE).map_err(|e| e.to_string())?,
                std::iter::empty(),
            ),
        );
        metadata.client_name = Some(Localized::new(APP_NAME.to_string(), std::iter::empty()));
        let metadata = Raw::new(&metadata).map_err(|e| e.to_string())?;
        let data = client
            .oauth()
            .login(redirect, None, Some(metadata.into()), None)
            .build()
            .await
            .map_err(|e| e.to_string())?;
        self.status(NetStatus::LoggingIn);
        self.app.on_event(MatrixEvent::OpenUrl {
            url: data.url.to_string(),
        });
        // wait for the browser (a quarter of an hour at most)
        let answer = tokio::time::timeout(Duration::from_secs(900), redirected(&listener)).await;
        let Ok(Ok(query)) = answer else {
            client.oauth().abort_login(&data.state).await;
            self.app.on_event(MatrixEvent::LoginFailed {
                message: "browser login not finished".into(),
            });
            return Ok(None);
        };
        match client.oauth().finish_login(UrlOrQuery::Query(query)).await {
            Ok(()) => {
                let me = client.user_id().map(|u| u.to_string()).unwrap_or_default();
                self.keep_session(&client, &me);
                Ok(Some(client))
            }
            Err(e) => {
                self.app.on_event(MatrixEvent::LoginFailed {
                    message: e.to_string(),
                });
                Ok(None)
            }
        }
    }

    fn keep_session(&self, client: &Client, user_id: &str) {
        let json = match client.session() {
            Some(AuthSession::Matrix(s)) => serde_json::to_string(&s).ok(),
            Some(AuthSession::OAuth(s)) => {
                serde_json::to_string(&serde_json::json!({ "oauth": s })).ok()
            }
            _ => None,
        };
        if let Some(json) = json {
            lock(&self.config).session = json.clone();
            self.app.on_event(MatrixEvent::Session {
                session: json,
                user_id: user_id.to_string(),
            });
        }
    }

    /// The rooms as they are now: new ones get a buffer and a timeline, names and topics
    /// follow, rooms we left are left.
    async fn rooms(self: &Arc<Self>, client: &Client) {
        let joined = client.joined_rooms();
        // which space each room is in, by name
        let mut space_of: HashMap<OwnedRoomId, String> = HashMap::new();
        for space in joined.iter().filter(|r| r.is_space()) {
            let name = space
                .display_name()
                .await
                .map(|n| n.to_string())
                .unwrap_or_else(|_| space.room_id().to_string());
            if let Ok(children) = space
                .get_state_events_static::<SpaceChildEventContent>()
                .await
            {
                for raw in children {
                    if let Ok(ev) = raw.deserialize()
                        && let Ok(id) = RoomId::parse(ev.state_key())
                    {
                        space_of.entry(id).or_insert_with(|| name.clone());
                    }
                }
            }
        }
        let net = self.net();
        let mut now: HashSet<OwnedRoomId> = HashSet::new();
        for room in joined.iter().filter(|r| !r.is_space()) {
            let id = room.room_id().to_owned();
            now.insert(id.clone());
            let direct = room.is_direct().await.unwrap_or(false);
            let title = room
                .display_name()
                .await
                .map(|n| n.to_string())
                .unwrap_or_else(|_| id.to_string());
            let group = match space_of.get(&id) {
                Some(s) => s.clone(),
                None if direct => "people".to_string(),
                None => "rooms".to_string(),
            };
            let encrypted = room.encryption_state().is_encrypted();
            let topic = room.topic().unwrap_or_default();
            let known = lock(&self.state).rooms.get(&id).map(|r| r.buf);
            let buf = match known {
                Some(b) => b,
                None => {
                    let kind = if direct {
                        BufferKind::Query
                    } else {
                        BufferKind::Channel
                    };
                    let buf = self.session.edit(|e| {
                        let b = e.buffer(net, id.as_str(), kind);
                        e.set_room(b, &title, &group, encrypted);
                        e.set_joined(b, true);
                        b
                    });
                    {
                        let mut st = lock(&self.state);
                        st.gone.remove(&id);
                        st.by_buf.insert(buf, id.clone());
                        st.rooms.insert(
                            id.clone(),
                            RoomState {
                                buf,
                                timeline: None,
                                lines: HashMap::new(),
                                tasks: Vec::new(),
                            },
                        );
                    }
                    self.start_room(room.clone(), buf);
                    if lock(&self.state).accepting.remove(&id) {
                        self.session
                            .edit(|e| e.emit(ModelEvent::WantOpen { buffer: buf }));
                    }
                    buf
                }
            };
            let needs_timeline = lock(&self.state)
                .rooms
                .get(&id)
                .is_some_and(|r| r.tasks.is_empty());
            if needs_timeline {
                self.start_room(room.clone(), buf);
            }
            self.session.edit(|e| {
                e.set_room(buf, &title, &group, encrypted);
                let old = e.st.bufs.get(&buf).map(|b| b.topic.clone());
                if old.as_deref() != Some(topic.as_str()) {
                    e.set_topic(buf, &topic, None);
                }
            });
        }
        self.invites(client, &now).await;
        // threads shown, followed again after a reconnect
        let idle: Vec<(u64, OwnedRoomId, OwnedEventId)> = lock(&self.state)
            .threads
            .iter()
            .filter(|(_, t)| t.tasks.is_empty())
            .map(|(b, t)| (*b, t.room.clone(), t.root.clone()))
            .collect();
        for (buf, rid, root) in idle {
            if let Some(room) = client.get_room(&rid) {
                self.start_thread(room, buf, root);
            }
        }
        // rooms we are no longer in
        let left: Vec<(OwnedRoomId, u64)> = {
            let st = lock(&self.state);
            st.rooms
                .iter()
                .filter(|(id, _)| !now.contains(*id) && !st.gone.contains(*id))
                .map(|(id, r)| (id.clone(), r.buf))
                .collect()
        };
        for (id, buf) in left {
            {
                let mut st = lock(&self.state);
                st.gone.insert(id.clone());
                if let Some(r) = st.rooms.get_mut(&id) {
                    for t in r.tasks.drain(..) {
                        t.abort();
                    }
                    r.timeline = None;
                }
            }
            self.session.edit(|e| {
                e.set_joined(buf, false);
                e.clear_members(buf);
                e.members_reset(buf);
            });
        }
    }

    /// A thread's timeline (and the room's members) into its buffer.
    fn start_thread(self: &Arc<Self>, room: Room, buf: u64, root: OwnedEventId) {
        let inner = self.clone();
        let task = runtime().spawn(async move { inner.follow(room, buf, Some(root)).await });
        if let Some(t) = lock(&self.state).threads.get_mut(&buf) {
            t.tasks.push(task);
        }
    }

    /// A room's timeline, members and typing, kept up to date by tasks of its own.
    fn start_room(self: &Arc<Self>, room: Room, buf: u64) {
        let inner = self.clone();
        let r = room.clone();
        let timeline = runtime().spawn(async move { inner.follow(r, buf, None).await });
        let inner = Arc::downgrade(self);
        let typing = runtime().spawn(async move {
            let (_guard, mut rx) = room.subscribe_to_typing_notifications();
            while let Ok(users) = rx.recv().await {
                let Some(inner) = inner.upgrade() else {
                    return;
                };
                let mut nicks = Vec::new();
                let me = room.own_user_id().to_owned();
                for u in users.iter().filter(|u| **u != me) {
                    nicks.push(name_of(&room, u).await);
                }
                inner
                    .session
                    .edit(|e| e.emit(ModelEvent::Typing { buffer: buf, nicks }));
            }
        });
        let mut st = lock(&self.state);
        if let Some(rs) = st.rooms.values_mut().find(|r| r.buf == buf) {
            rs.tasks.push(timeline);
            rs.tasks.push(typing);
        }
    }

    /// Follow a room's timeline (without its threads), or one thread's, into buf.
    async fn follow(self: Arc<Self>, room: Room, buf: u64, thread: Option<OwnedEventId>) {
        let focus = match thread {
            Some(thread_id) => TimelineFocus::Thread { thread_id },
            None => TimelineFocus::Live {
                hide_threaded_events: true,
            },
        };
        let tl = match room.timeline_builder().with_focus(focus).build().await {
            Ok(t) => Arc::new(t),
            Err(e) => {
                self.failed(buf, &e.to_string());
                return;
            }
        };
        {
            let mut st = lock(&self.state);
            if let Some(t) = st.threads.get_mut(&buf) {
                t.timeline = Some(tl.clone());
            } else if let Some(rs) = st.rooms.values_mut().find(|r| r.buf == buf) {
                rs.timeline = Some(tl.clone());
            }
        }
        self.members(&room, buf).await;
        // some history to start with
        let _ = tl.paginate_backwards(40).await;
        let (items, mut stream) = tl.subscribe().await;
        let me = room.own_user_id().to_owned();
        self.session
            .edit(|e| e.emit(ModelEvent::HistoryBegin { buffer: buf }));
        let mut rewritten = false;
        for item in items.iter() {
            rewritten |= self.show(&room, buf, item, &me, true);
            fetch_reply(&tl, item);
        }
        self.session.edit(|e| {
            e.emit(ModelEvent::HistoryEnd { buffer: buf });
            if rewritten {
                e.emit(ModelEvent::Rewritten { buffer: buf });
            }
        });
        while let Some(diffs) = stream.next().await {
            let mut members_changed = false;
            let mut rewritten = false;
            for diff in diffs {
                let items: Vec<Arc<TimelineItem>> = match diff {
                    VectorDiff::Append { values } => values.into_iter().collect(),
                    VectorDiff::Reset { values } => values.into_iter().collect(),
                    VectorDiff::PushBack { value }
                    | VectorDiff::PushFront { value }
                    | VectorDiff::Insert { value, .. }
                    | VectorDiff::Set { value, .. } => vec![value],
                    _ => Vec::new(),
                };
                for item in items {
                    if item.as_event().is_some_and(|e| {
                        matches!(
                            e.content(),
                            TimelineItemContent::MembershipChange(_)
                                | TimelineItemContent::ProfileChange(_)
                        )
                    }) {
                        members_changed = true;
                    }
                    rewritten |= self.show(&room, buf, &item, &me, false);
                    fetch_reply(&tl, &item);
                }
            }
            if rewritten {
                self.session
                    .edit(|e| e.emit(ModelEvent::Rewritten { buffer: buf }));
            }
            if members_changed {
                self.members(&room, buf).await;
            }
        }
    }

    /// A timeline item as a line: added if new, changed if it was there. true: it went in
    /// between lines that were there (older history, a gap filled), not at the end.
    fn show(&self, room: &Room, buf: u64, item: &TimelineItem, me: &UserId, history: bool) -> bool {
        let Some(ev) = item.as_event() else {
            return false;
        };
        let Some(mut line) = line_of(ev, me) else {
            return false;
        };
        line.history = history;
        if matches!(
            line.kind,
            LineKind::Privmsg | LineKind::Action | LineKind::Notice
        ) {
            self.look_up(ev.sender(), &line.nick);
        }
        let uid = item.unique_id().0.clone();
        let rid = room.room_id().to_owned();
        // what buf showed of each item: a thread's own, or the room's
        let keep = |uid: String, v: (u64, Line)| {
            let mut st = lock(&self.state);
            if let Some(t) = st.threads.get_mut(&buf) {
                t.lines.insert(uid, v);
            } else if let Some(r) = st.rooms.get_mut(&rid) {
                r.lines.insert(uid, v);
            }
        };
        let known = {
            let st = lock(&self.state);
            match st.threads.get(&buf) {
                Some(t) => t.lines.get(&uid).cloned(),
                None => st.rooms.get(&rid).and_then(|r| r.lines.get(&uid).cloned()),
            }
        };
        match known {
            Some((id, old)) => {
                let mut cmp = line.clone();
                cmp.id = old.id;
                cmp.history = old.history;
                cmp.time = old.time;
                if cmp == old {
                    return false;
                }
                let mut new = None;
                self.session.edit(|e| {
                    e.change_line(buf, id, |l| {
                        let (lid, hist) = (l.id, l.history);
                        *l = cmp.clone();
                        l.id = lid;
                        l.history = hist;
                        new = Some(l.clone());
                    });
                });
                if let Some(n) = new {
                    keep(uid, (id, n));
                }
                false
            }
            None => {
                let (added, between) = self.session.edit(|e| {
                    let last =
                        e.st.bufs
                            .get(&buf)
                            .and_then(|b| b.lines.back())
                            .map(|l| l.time);
                    if last.is_some_and(|t| line.time < t) {
                        line.history = true;
                        (e.insert_line(buf, line), true)
                    } else {
                        e.add_line(buf, line);
                        (
                            e.st.bufs.get(&buf).and_then(|b| b.lines.back().cloned()),
                            false,
                        )
                    }
                });
                if let Some(l) = added {
                    keep(uid, (l.id, l));
                }
                between
            }
        }
    }

    /// The invitations as they are now: a buffer each (under "invites") with who invited
    /// us; gone when joined (the room's own buffer then) or declined.
    async fn invites(self: &Arc<Self>, client: &Client, joined: &HashSet<OwnedRoomId>) {
        let net = self.net();
        let mut now: HashSet<OwnedRoomId> = HashSet::new();
        for room in client.invited_rooms() {
            let id = room.room_id().to_owned();
            now.insert(id.clone());
            if lock(&self.state).invites.contains_key(&id) {
                continue;
            }
            let title = room
                .display_name()
                .await
                .map(|n| n.to_string())
                .unwrap_or_else(|_| id.to_string());
            let direct = room.is_direct().await.unwrap_or(false);
            let inviter = match room.invite_details().await {
                Ok(i) => i
                    .inviter
                    .map(|m| m.name().to_string())
                    .unwrap_or_else(|| i.inviter_id.to_string()),
                Err(_) => String::new(),
            };
            let kind = if direct {
                BufferKind::Query
            } else {
                BufferKind::Channel
            };
            let buf = self.session.edit(|e| {
                let b = e.buffer(net, id.as_str(), kind);
                e.set_room(b, &title, "invites", false);
                e.set_joined(b, false);
                e.add_line(
                    b,
                    Line::event(LineKind::Invite, &inviter, vec![title.clone()]),
                );
                b
            });
            {
                let mut st = lock(&self.state);
                st.invites.insert(id.clone(), buf);
                st.by_buf.insert(buf, id);
            }
            self.app.on_event(MatrixEvent::Invited {
                buffer: buf,
                room: title,
                inviter,
                direct,
            });
        }
        let ended: Vec<(OwnedRoomId, u64)> = lock(&self.state)
            .invites
            .iter()
            .filter(|(id, _)| !now.contains(*id))
            .map(|(id, b)| (id.clone(), *b))
            .collect();
        for (id, buf) in ended {
            {
                let mut st = lock(&self.state);
                st.invites.remove(&id);
                if !joined.contains(&id) {
                    st.by_buf.remove(&buf);
                }
            }
            if !joined.contains(&id) {
                self.session.edit(|e| e.remove_buffer(buf));
            }
        }
    }

    async fn members(&self, room: &Room, buf: u64) {
        let Ok(members) = room.members(RoomMemberships::JOIN).await else {
            return;
        };
        let list: Vec<Member> = members
            .iter()
            .map(|m| {
                // we know who we are: our own name never needs the id after it
                let nick = if m.name_ambiguous() && m.user_id() != room.own_user_id() {
                    format!("{} ({})", m.name(), m.user_id())
                } else {
                    m.name().to_string()
                };
                let prefix = match m.power_level() {
                    UserPowerLevel::Infinite => "~",
                    UserPowerLevel::Int(p) if i64::from(p) >= 100 => "@",
                    UserPowerLevel::Int(p) if i64::from(p) >= 50 => "%",
                    UserPowerLevel::Int(p) if i64::from(p) > 0 => "+",
                    _ => "",
                };
                Member {
                    nick,
                    prefix: prefix.to_string(),
                    away: false,
                    account: Some(m.user_id().to_string()),
                    host: None,
                }
            })
            .collect();
        self.session.edit(|e| {
            e.clear_members(buf);
            for m in list {
                e.upsert_member(buf, m, false);
            }
            e.members_reset(buf);
        });
    }
}

/// What someone is called in room.
async fn name_of(room: &Room, user: &OwnedUserId) -> String {
    match room.get_member_no_sync(user).await {
        Ok(Some(m)) => m.name().to_string(),
        _ => user.localpart().to_string(),
    }
}

fn profile_name(
    details: &TimelineDetails<matrix_sdk_ui::timeline::Profile>,
    user: &UserId,
) -> String {
    match details {
        TimelineDetails::Ready(p) => p
            .display_name
            .clone()
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| user.localpart().to_string()),
        _ => user.localpart().to_string(),
    }
}

/// The text of a message, for a quote.
fn body_of(content: &TimelineItemContent) -> String {
    match content {
        TimelineItemContent::MsgLike(m) => match &m.kind {
            MsgLikeKind::Message(msg) => msg.body().to_string(),
            MsgLikeKind::Sticker(s) => s.content().body.clone(),
            _ => String::new(),
        },
        _ => String::new(),
    }
}

/// The browser coming back from logging in: the query of its request (code and state), after
/// telling it that it can be closed.
async fn redirected(listener: &tokio::net::TcpListener) -> std::io::Result<String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    loop {
        let (mut sock, _) = listener.accept().await?;
        let mut buf = vec![0u8; 8192];
        let mut n = 0;
        // the request line and headers
        while n < buf.len() {
            let got = sock.read(&mut buf[n..]).await?;
            if got == 0 {
                break;
            }
            n += got;
            if buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        let head = String::from_utf8_lossy(&buf[..n]).to_string();
        let target = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .unwrap_or("")
            .to_string();
        let query = target.split_once('?').map(|(_, q)| q.to_string());
        let page = "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>Sloppy Balloon</title></head>\
            <body style=\"font-family: sans-serif; text-align: center; margin-top: 4em\">\
            <h1>🎈</h1><p>Done: you can close this page and go back to Sloppy Balloon.</p></body></html>";
        let (status, body) = if query.is_some() {
            ("200 OK", page)
        } else {
            ("404 Not Found", "")
        };
        let reply = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = sock.write_all(reply.as_bytes()).await;
        let _ = sock.shutdown().await;
        if let Some(q) = query
            && (q.contains("code=") || q.contains("error="))
        {
            return Ok(q);
        }
    }
}

/// An answer whose quoted message is not known yet: ask for it (the item changes when it
/// comes).
fn fetch_reply(tl: &Arc<Timeline>, item: &TimelineItem) {
    let Some(ev) = item.as_event() else {
        return;
    };
    let TimelineItemContent::MsgLike(m) = ev.content() else {
        return;
    };
    let Some(r) = &m.in_reply_to else {
        return;
    };
    if !matches!(r.event, TimelineDetails::Unavailable) {
        return;
    }
    let Some(id) = ev.event_id().map(ToOwned::to_owned) else {
        return;
    };
    let tl = tl.clone();
    runtime().spawn(async move {
        let _ = tl.fetch_details_for_event(&id).await;
    });
}

/// What kind of file a message carries: image, video, audio, file; None: no file.
fn media_kind(m: &MessageType) -> Option<&'static str> {
    Some(match m {
        MessageType::Image(_) => "image",
        MessageType::Video(_) => "video",
        MessageType::Audio(_) => "audio",
        MessageType::File(_) => "file",
        _ => return None,
    })
}

/// An encrypted picture without a small one of its own is shown whole up to this size (or
/// when its size is not given).
const MAX_PREVIEW_FILE: u64 = 8 * 1024 * 1024;

/// A file's name: its file name when the body is a caption.
fn media_name(m: &MessageType) -> String {
    let named = match m {
        MessageType::Image(c) => c.filename.clone(),
        MessageType::Video(c) => c.filename.clone(),
        MessageType::Audio(c) => c.filename.clone(),
        MessageType::File(c) => c.filename.clone(),
        _ => None,
    };
    named.unwrap_or_else(|| m.body().to_string())
}

/// A timeline event as a line; None: nothing we show.
fn line_of(ev: &EventTimelineItem, me: &UserId) -> Option<Line> {
    let sender = ev.sender();
    let nick = profile_name(ev.sender_profile(), sender);
    let time = u64::from(ev.timestamp().0) as f64 / 1000.0;
    let mut line = match ev.content() {
        TimelineItemContent::MsgLike(m) => {
            let mut l = match &m.kind {
                MsgLikeKind::Message(msg) => {
                    let (kind, text, code) = match msg.msgtype() {
                        MessageType::Emote(e) => (LineKind::Action, e.body.clone(), ""),
                        MessageType::Notice(n) => (LineKind::Notice, n.body.clone(), ""),
                        MessageType::Text(t) => (LineKind::Privmsg, t.body.clone(), ""),
                        MessageType::Image(_)
                        | MessageType::File(_)
                        | MessageType::Video(_)
                        | MessageType::Audio(_) => {
                            (LineKind::Privmsg, media_name(msg.msgtype()), "media")
                        }
                        other => (LineKind::Privmsg, other.body().to_string(), ""),
                    };
                    let mut l = Line::new(kind, &nick, &text);
                    l.code = code.to_string();
                    if let Some(what) = media_kind(msg.msgtype()) {
                        l.tags.insert("media".into(), what.into());
                    }
                    l.edited = msg.is_edited();
                    l
                }
                MsgLikeKind::Sticker(s) => Line::new(LineKind::Privmsg, &nick, &s.content().body),
                MsgLikeKind::Redacted => {
                    let mut l = Line::new(LineKind::Privmsg, &nick, "");
                    l.deleted = true;
                    l
                }
                MsgLikeKind::UnableToDecrypt(_) => {
                    let mut l = Line::new(LineKind::Privmsg, &nick, "");
                    l.code = "undecryptable".into();
                    l
                }
                _ => return None,
            };
            if let Some(r) = &m.in_reply_to {
                l.reply = Some(match &r.event {
                    TimelineDetails::Ready(e) => Quote {
                        msgid: r.event_id.to_string(),
                        nick: profile_name(&e.sender_profile, &e.sender),
                        account: e.sender.to_string(),
                        text: body_of(&e.content),
                    },
                    _ => Quote {
                        msgid: r.event_id.to_string(),
                        nick: String::new(),
                        account: String::new(),
                        text: String::new(),
                    },
                });
            }
            if let Some(t) = &m.thread_summary {
                l.thread_replies = t.num_replies;
            }
            l
        }
        TimelineItemContent::MembershipChange(c) => {
            let who = c
                .display_name()
                .unwrap_or_else(|| c.user_id().localpart().to_string());
            match c.change()? {
                MembershipChange::Joined | MembershipChange::InvitationAccepted => {
                    Line::event(LineKind::Join, &who, vec![c.user_id().to_string()])
                }
                MembershipChange::Left => Line::event(LineKind::Part, &who, vec![String::new()]),
                MembershipChange::Kicked
                | MembershipChange::KickedAndBanned
                | MembershipChange::Banned => {
                    Line::event(LineKind::Kick, &nick, vec![who, String::new()])
                }
                MembershipChange::Invited => Line::event(LineKind::Invite, &nick, vec![who]),
                _ => return None,
            }
        }
        TimelineItemContent::ProfileChange(p) => {
            let change = p.displayname_change()?;
            let old = change
                .old
                .clone()
                .unwrap_or_else(|| p.user_id().localpart().to_string());
            let new = change
                .new
                .clone()
                .unwrap_or_else(|| p.user_id().localpart().to_string());
            Line::event(LineKind::Nick, &old, vec![new])
        }
        TimelineItemContent::OtherState(s) => match s.content() {
            matrix_sdk_ui::timeline::AnyOtherStateEventContentChange::RoomTopic(t) => {
                let topic = match t {
                    matrix_sdk::ruma::events::StateEventContentChange::Original {
                        content, ..
                    } => content.topic.clone(),
                    _ => String::new(),
                };
                let mut l = Line::event(LineKind::Topic, &nick, vec![topic]);
                l.code = "set".into();
                l
            }
            _ => return None,
        },
        _ => return None,
    };
    line.time = time;
    line.own = sender == me;
    line.highlight = ev.is_highlighted();
    line.msgid = ev.event_id().map(|e| e.to_string()).unwrap_or_default();
    line.tags.insert("account".into(), sender.to_string());
    line.reactions = ev
        .reactions()
        .iter()
        .map(|(key, by)| Reaction {
            key: key.clone(),
            count: by.len() as u32,
            own: by.contains_key(me),
            nicks: by.keys().map(|u| u.localpart().to_string()).collect(),
        })
        .collect();
    Some(line)
}

#[cfg(test)]
mod tests {
    use super::fresh_store;

    #[test]
    fn fresh_store_takes_only_the_sdk_files() {
        let dir = std::env::temp_dir().join(format!("balloon-store-{}", crate::settings::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        for f in [
            "matrix-sdk-crypto.sqlite3",
            "matrix-sdk-crypto.sqlite3-wal",
            "matrix-sdk-state.sqlite3",
            "notes.txt",
        ] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        fresh_store(&dir);
        let left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(left, ["notes.txt"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
