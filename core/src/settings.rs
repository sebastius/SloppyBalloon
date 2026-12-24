//! The settings and the networks (settings.json): which there are and their defaults, reading
//! (with older settings carried over), and writing them safely. Passwords and tokens go to the
//! platform's password store when there is one ([`SecretStore`], the app's), else into the
//! file, which only its owner can read.
//!
//! Values travel as JSON text, so every app reads them with its own JSON library.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value, json};

/// The fields of a network that are secrets.
/// (Matrix: the session, and the passphrase of the account's store.)
pub const SECRET_FIELDS: [&str; 5] = [
    "password",
    "sasl_password",
    "token",
    "session",
    "store_passphrase",
];

/// Every setting with its default value. "joins": show, compact (folded into one line) or
/// hide; "channels_width" and "members_width": dragged by the user (null: the toolkit's
/// default); "muted": "network/channel" (lowercase), no count and not bold.
const DEFAULTS: &str = r#"{
    "language": "auto",
    "color_scheme": "system",
    "default_view": "comic",
    "text_theme": "adwaita",
    "text_font": "Monospace 11",
    "ui_font_scale": 1.0,
    "show_timestamps": true,
    "timestamp_format": "%H:%M",
    "nick_colors": true,
    "mirc_colors": true,
    "joins": "compact",
    "show_channels": true,
    "show_motd": true,
    "comic_panels_per_row": 2,
    "channels_width": null,
    "members_width": null,
    "comic_font": "Comic Relief",
    "comic_font_size": 11.0,
    "comic_theme": "classic",
    "comic_dark": "system",
    "name_tags": true,
    "extra_rules": true,
    "my_character": "tux",
    "announce_character": false,
    "default_background": "",
    "backgrounds": {},
    "views": {},
    "notifications": true,
    "notify_queries": true,
    "highlight_words": [],
    "logging": false,
    "show_members": true,
    "collapsed_networks": [],
    "muted": [],
    "upload_host": "catbox",
    "litterbox_time": "24h",
    "image_previews": false,
    "link_previews": false,
    "send_typing": true,
    "networks": [],
    "window": {"width": 1200, "height": 800, "maximized": false},
    "last_buffer": null
}"#;

pub fn defaults() -> Map<String, Value> {
    match serde_json::from_str(DEFAULTS) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

/// The platform's password store, as the app has it (GNOME keyring, Windows Credential
/// Manager, Keychain, Android Keystore). Called on the thread that opens or saves.
#[uniffi::export(with_foreign)]
pub trait SecretStore: Send + Sync {
    /// Keep a secret; false if the store would not.
    fn store(&self, network: String, field: String, value: String) -> bool;
    fn lookup(&self, network: String, field: String) -> Option<String>;
    fn clear(&self, network: String, field: String);
}

#[derive(Debug, uniffi::Error)]
pub enum SettingsError {
    /// Not JSON, or not the JSON a setting takes.
    Invalid { reason: String },
    /// The file could not be written.
    Write { reason: String },
}

impl std::error::Error for SettingsError {}

impl std::fmt::Display for SettingsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SettingsError::Invalid { reason } | SettingsError::Write { reason } => {
                f.write_str(reason)
            }
        }
    }
}

/// A short random id for a new network.
pub fn new_id() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut h = RandomState::new().build_hasher();
    h.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos()),
    );
    format!("{:012x}", h.finish() & 0xffff_ffff_ffff)
}

#[derive(uniffi::Object)]
pub struct Settings {
    path: PathBuf,
    data: Mutex<Map<String, Value>>,
    secrets: Option<Arc<dyn SecretStore>>,
    /// the password store works (it stops being used once it fails)
    keyring: AtomicBool,
}

impl Settings {
    fn data(&self) -> std::sync::MutexGuard<'_, Map<String, Value>> {
        self.data.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Settings from a file's text: the defaults, what the file has over them, older
    /// settings carried over, every network an id.
    fn from_text(text: &str) -> Map<String, Value> {
        let mut data = defaults();
        if let Ok(Value::Object(m)) = serde_json::from_str::<Value>(text) {
            data.extend(m);
        }
        // an older setting: a switch for joins and parts
        if let Some(show) = data.remove("show_joins")
            && show == Value::Bool(false)
        {
            data.insert("joins".into(), "hide".into());
        }
        if !data["networks"].is_array() {
            data.insert("networks".into(), json!([]));
        }
        for n in data["networks"].as_array_mut().into_iter().flatten() {
            if let Value::Object(n) = n
                && !n.get("id").is_some_and(Value::is_string)
            {
                n.insert("id".into(), new_id().into());
            }
        }
        data
    }

    fn load_secrets(&self) {
        let Some(store) = &self.secrets else { return };
        let mut data = self.data();
        for n in data["networks"].as_array_mut().into_iter().flatten() {
            let Value::Object(n) = n else { continue };
            let id = n
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            for f in SECRET_FIELDS {
                let flag = n
                    .remove(&format!("{f}_in_keyring"))
                    .is_some_and(|v| v == Value::Bool(true));
                let has = n
                    .get(f)
                    .and_then(Value::as_str)
                    .is_some_and(|v| !v.is_empty());
                if flag
                    && !has
                    && self.keyring.load(Ordering::Relaxed)
                    && let Some(v) = store.lookup(id.clone(), f.into())
                {
                    n.insert(f.into(), v.into());
                }
            }
        }
    }

    /// What goes into the file: the secrets the store took are left out (and marked).
    fn for_file(&self) -> Map<String, Value> {
        let mut data = self.data().clone();
        for n in data["networks"].as_array_mut().into_iter().flatten() {
            let Value::Object(n) = n else { continue };
            let id = n
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            for f in SECRET_FIELDS {
                // emptied (a password once a session is there): out of the store as well,
                // where it would otherwise stay
                if n.get(f).and_then(Value::as_str) == Some("") {
                    if let Some(store) = &self.secrets
                        && self.keyring.load(Ordering::Relaxed)
                    {
                        store.clear(id.clone(), f.into());
                    }
                    continue;
                }
                let Some(v) = n
                    .get(f)
                    .and_then(Value::as_str)
                    .filter(|v| !v.is_empty())
                    .map(str::to_string)
                else {
                    continue;
                };
                if self.store_secret(&id, f, v) {
                    n.remove(f);
                    n.insert(format!("{f}_in_keyring"), true.into());
                }
            }
        }
        data
    }

    fn store_secret(&self, id: &str, field: &str, value: String) -> bool {
        let Some(store) = &self.secrets else {
            return false;
        };
        if !self.keyring.load(Ordering::Relaxed) {
            return false;
        }
        let ok = store.store(id.into(), field.into(), value);
        if !ok {
            self.keyring.store(false, Ordering::Relaxed);
        }
        ok
    }
}

#[uniffi::export]
impl Settings {
    /// The settings in the file at path (the defaults if there is none yet); secrets from
    /// the store, if there is one.
    #[uniffi::constructor]
    pub fn open(path: String, secrets: Option<Arc<dyn SecretStore>>) -> Arc<Self> {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let s = Arc::new(Settings {
            path: PathBuf::from(path),
            data: Mutex::new(Self::from_text(&text)),
            keyring: AtomicBool::new(secrets.is_some()),
            secrets,
        });
        s.load_secrets();
        s
    }

    /// All settings, secrets included, as a JSON object.
    pub fn all(&self) -> String {
        Value::Object(self.data().clone()).to_string()
    }

    /// One setting as JSON (its default if it is not set; null if there is no such setting).
    pub fn get(&self, key: String) -> String {
        let v = self.data().get(&key).cloned();
        v.or_else(|| defaults().remove(&key))
            .unwrap_or(Value::Null)
            .to_string()
    }

    /// Change a setting (value as JSON); true if it changed.
    pub fn set(&self, key: String, value: String) -> Result<bool, SettingsError> {
        let v: Value = serde_json::from_str(&value).map_err(|e| SettingsError::Invalid {
            reason: e.to_string(),
        })?;
        if key == "networks" && !v.is_array() {
            return Err(SettingsError::Invalid {
                reason: "networks is a list".into(),
            });
        }
        let mut data = self.data();
        if data.get(&key) == Some(&v) {
            return Ok(false);
        }
        data.insert(key, v);
        Ok(true)
    }

    /// All settings at once (a JSON object, as all() gives them).
    pub fn replace(&self, all: String) -> Result<(), SettingsError> {
        match serde_json::from_str::<Value>(&all) {
            Ok(Value::Object(m)) => {
                *self.data() = Self::from_text(&Value::Object(m).to_string());
                Ok(())
            }
            Ok(_) => Err(SettingsError::Invalid {
                reason: "the settings are an object".into(),
            }),
            Err(e) => Err(SettingsError::Invalid {
                reason: e.to_string(),
            }),
        }
    }

    /// Write the file: secrets to the store where it takes them, the rest in the file, which
    /// only its owner can read; written next to it first, then put in its place.
    pub fn save(&self) -> Result<(), SettingsError> {
        let data = self.for_file();
        let text = serde_json::to_string_pretty(&Value::Object(data)).map_err(|e| {
            SettingsError::Write {
                reason: e.to_string(),
            }
        })?;
        let err = |e: std::io::Error| SettingsError::Write {
            reason: e.to_string(),
        };
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).map_err(err)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        {
            use std::io::Write;
            let mut o = std::fs::OpenOptions::new();
            o.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                o.mode(0o600);
            }
            let mut f = o.open(&tmp).map_err(err)?;
            f.write_all(text.as_bytes()).map_err(err)?;
            f.sync_all().map_err(err)?;
        }
        std::fs::rename(&tmp, &self.path).map_err(err)
    }

    /// The password store is used (there is one, and it has not failed).
    pub fn keyring(&self) -> bool {
        self.keyring.load(Ordering::Relaxed)
    }

    /// A network's secrets out of the store (it was removed).
    pub fn forget_secrets(&self, network: String) {
        if let Some(store) = &self.secrets {
            for f in SECRET_FIELDS {
                store.clear(network.clone(), f.into());
            }
        }
    }

    /// An id for a new network.
    pub fn new_network_id(&self) -> String {
        new_id()
    }

    /// The defaults, as a JSON object.
    pub fn defaults(&self) -> String {
        Value::Object(defaults()).to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(Default)]
    struct Store {
        kept: Mutex<HashMap<(String, String), String>>,
        refuse: AtomicBool,
    }
    impl SecretStore for Store {
        fn store(&self, network: String, field: String, value: String) -> bool {
            if self.refuse.load(Ordering::Relaxed) {
                return false;
            }
            self.kept.lock().unwrap().insert((network, field), value);
            true
        }
        fn lookup(&self, network: String, field: String) -> Option<String> {
            self.kept.lock().unwrap().get(&(network, field)).cloned()
        }
        fn clear(&self, network: String, field: String) {
            self.kept.lock().unwrap().remove(&(network, field));
        }
    }

    fn tmp() -> String {
        let d = std::env::temp_dir().join(format!("balloon-settings-{}", new_id()));
        d.join("settings.json").to_string_lossy().into_owned()
    }

    #[test]
    fn defaults_and_older_settings() {
        let s = Settings::from_text(
            r#"{"show_joins": false, "comic_font_size": 13, "networks": [{"name": "x"}], "mine": 1}"#,
        );
        assert_eq!(s["joins"], "hide");
        assert!(!s.contains_key("show_joins"));
        assert_eq!(s["comic_font_size"], 13);
        assert_eq!(s["my_character"], "tux");
        assert_eq!(s["mine"], 1); // settings of a newer version stay
        assert_eq!(s["networks"][0]["id"].as_str().unwrap().len(), 12);
        assert_eq!(Settings::from_text("not json")["networks"], json!([]));
        assert_eq!(
            Settings::from_text(r#"{"networks": 5}"#)["networks"],
            json!([])
        );
    }

    #[test]
    fn get_set_save() {
        let path = tmp();
        let s = Settings::open(path.clone(), None);
        assert_eq!(s.get("comic_font".into()), "\"Comic Relief\"");
        assert_eq!(s.get("no such thing".into()), "null");
        assert!(s.set("comic_font".into(), "\"Ubuntu\"".into()).unwrap());
        assert!(!s.set("comic_font".into(), "\"Ubuntu\"".into()).unwrap());
        assert!(s.set("comic_font".into(), "not json".into()).is_err());
        assert!(s.set("networks".into(), "{}".into()).is_err());
        s.set(
            "networks".into(),
            r#"[{"id": "n1", "password": "geheim"}]"#.into(),
        )
        .unwrap();
        s.save().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        let again = Settings::open(path.clone(), None);
        assert_eq!(again.get("comic_font".into()), "\"Ubuntu\"");
        // no store: the password stays in the file
        assert!(std::fs::read_to_string(&path).unwrap().contains("geheim"));
        let _ = std::fs::remove_dir_all(std::path::Path::new(&path).parent().unwrap());
    }

    #[test]
    fn secrets() {
        let path = tmp();
        let store = Arc::new(Store::default());
        let s = Settings::open(path.clone(), Some(store.clone()));
        s.set(
            "networks".into(),
            r#"[{"id": "n1", "password": "geheim", "token": "", "user": "bas"}]"#.into(),
        )
        .unwrap();
        s.save().unwrap();
        let file = std::fs::read_to_string(&path).unwrap();
        assert!(
            !file.contains("geheim")
                && file.contains("password_in_keyring")
                && !file.contains("token_in_keyring")
        );
        assert_eq!(
            store.lookup("n1".into(), "password".into()).as_deref(),
            Some("geheim")
        );
        // read back: the password from the store, the flag gone
        let again = Settings::open(path.clone(), Some(store.clone()));
        let nets: Value = serde_json::from_str(&again.get("networks".into())).unwrap();
        assert_eq!(nets[0]["password"], "geheim");
        assert!(nets[0].get("password_in_keyring").is_none());
        // emptied (a session came instead): out of the store too
        again
            .set(
                "networks".into(),
                r#"[{"id": "n1", "password": "", "session": "s"}]"#.into(),
            )
            .unwrap();
        again.save().unwrap();
        assert_eq!(store.lookup("n1".into(), "password".into()), None);
        assert_eq!(
            store.lookup("n1".into(), "session".into()).as_deref(),
            Some("s")
        );
        // a store that refuses: into the file, and the store is not asked again
        store.refuse.store(true, Ordering::Relaxed);
        again
            .set(
                "networks".into(),
                r#"[{"id": "n1", "password": "nieuw"}]"#.into(),
            )
            .unwrap();
        again.save().unwrap();
        assert!(std::fs::read_to_string(&path).unwrap().contains("nieuw"));
        assert!(!again.keyring());
        again.forget_secrets("n1".into());
        assert_eq!(store.lookup("n1".into(), "password".into()), None);
        let _ = std::fs::remove_dir_all(std::path::Path::new(&path).parent().unwrap());
    }
}
