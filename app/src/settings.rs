//! The settings (the core keeps them: core/src/settings.rs), with the GNOME keyring for
//! passwords and tokens, saved shortly after a change.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use balloon_core::settings::{SecretStore, Settings as Core};
use gtk::{gio, glib};
use serde_json::{Map, Value};

const SCHEMA: &str = "io.github.sebastius.SloppyBalloon";
/// secrets kept before the app was renamed; moved to SCHEMA when found
const OLD_SCHEMA: &str = "io.github.sebastius.Balloon";

fn schema(name: &str) -> libsecret::Schema {
    let attrs = HashMap::from([
        ("network", libsecret::SchemaAttributeType::String),
        ("field", libsecret::SchemaAttributeType::String),
    ]);
    libsecret::Schema::new(name, libsecret::SchemaFlags::NONE, attrs)
}

/// The GNOME keyring.
struct Keyring;

impl SecretStore for Keyring {
    fn store(&self, network: String, field: String, value: String) -> bool {
        let attrs = HashMap::from([("network", network.as_str()), ("field", field.as_str())]);
        libsecret::password_store_sync(
            Some(&schema(SCHEMA)),
            attrs,
            Some(libsecret::COLLECTION_DEFAULT),
            &format!("Sloppy Balloon {field}"),
            &value,
            gio::Cancellable::NONE,
        )
        .is_ok()
    }

    fn lookup(&self, network: String, field: String) -> Option<String> {
        let attrs = || HashMap::from([("network", network.as_str()), ("field", field.as_str())]);
        if let Ok(Some(v)) =
            libsecret::password_lookup_sync(Some(&schema(SCHEMA)), attrs(), gio::Cancellable::NONE)
        {
            return Some(v.to_string());
        }
        let old = schema(OLD_SCHEMA);
        let v = libsecret::password_lookup_sync(Some(&old), attrs(), gio::Cancellable::NONE)
            .ok()??
            .to_string();
        if self.store(network.clone(), field.clone(), v.clone()) {
            let _ = libsecret::password_clear_sync(Some(&old), attrs(), gio::Cancellable::NONE);
        }
        Some(v)
    }

    fn clear(&self, network: String, field: String) {
        for s in [SCHEMA, OLD_SCHEMA] {
            let attrs = HashMap::from([("network", network.as_str()), ("field", field.as_str())]);
            let _ = libsecret::password_clear_sync(Some(&schema(s)), attrs, gio::Cancellable::NONE);
        }
    }
}

pub fn config_dir() -> PathBuf {
    glib::user_config_dir().join("sloppy-balloon")
}

pub struct Settings {
    core: Arc<Core>,
    data: RefCell<Map<String, Value>>,
    defaults: Map<String, Value>,
    save_id: RefCell<Option<glib::SourceId>>,
}

impl Settings {
    pub fn open() -> Rc<Settings> {
        let path = config_dir().join("settings.json");
        let core = Core::open(path.to_string_lossy().into_owned(), Some(Arc::new(Keyring)));
        let parse = |s: String| match serde_json::from_str(&s) {
            Ok(Value::Object(m)) => m,
            _ => Map::new(),
        };
        let data = parse(core.all());
        let defaults = parse(core.defaults());
        Rc::new(Settings {
            core,
            data: RefCell::new(data),
            defaults,
            save_id: RefCell::new(None),
        })
    }

    pub fn get(&self, key: &str) -> Value {
        self.data
            .borrow()
            .get(key)
            .or_else(|| self.defaults.get(key))
            .cloned()
            .unwrap_or(Value::Null)
    }

    pub fn bool(&self, key: &str) -> bool {
        self.get(key).as_bool().unwrap_or(false)
    }

    pub fn str(&self, key: &str) -> String {
        self.get(key).as_str().unwrap_or("").to_string()
    }

    pub fn set(self: &Rc<Self>, key: &str, value: Value) {
        if self.data.borrow().get(key) == Some(&value) {
            return;
        }
        self.data.borrow_mut().insert(key.into(), value);
        self.save_soon();
    }

    /// The networks' settings (copies).
    pub fn networks(&self) -> Vec<Map<String, Value>> {
        match self.get("networks") {
            Value::Array(a) => a
                .into_iter()
                .filter_map(|n| {
                    if let Value::Object(m) = n {
                        Some(m)
                    } else {
                        None
                    }
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Change one network's settings.
    pub fn edit_network(self: &Rc<Self>, id: &str, f: impl FnOnce(&mut Map<String, Value>)) {
        {
            let mut data = self.data.borrow_mut();
            let Some(Value::Array(nets)) = data.get_mut("networks") else {
                return;
            };
            let Some(Value::Object(n)) = nets
                .iter_mut()
                .find(|n| n.get("id").and_then(Value::as_str) == Some(id))
            else {
                return;
            };
            f(n);
        }
        self.save_soon();
    }

    /// One network's settings (a copy).
    pub fn network(&self, id: &str) -> Option<Map<String, Value>> {
        self.networks()
            .into_iter()
            .find(|n| n.get("id").and_then(Value::as_str) == Some(id))
    }

    /// A new network: it gets an id; returns its settings as kept.
    pub fn add_network(self: &Rc<Self>, mut cfg: Map<String, Value>) -> Map<String, Value> {
        cfg.insert("id".into(), self.core.new_network_id().into());
        {
            let mut data = self.data.borrow_mut();
            let nets = data
                .entry("networks")
                .or_insert_with(|| Value::Array(Vec::new()));
            if !nets.is_array() {
                *nets = Value::Array(Vec::new());
            }
            if let Value::Array(a) = nets {
                a.push(Value::Object(cfg.clone()));
            }
        }
        self.save_soon();
        cfg
    }

    /// Put a network's settings in place of the old ones.
    pub fn replace_network(self: &Rc<Self>, cfg: Map<String, Value>) {
        let id = cfg
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        self.edit_network(&id, move |n| *n = cfg);
    }

    /// A network gone for good, with its passwords.
    pub fn remove_network(self: &Rc<Self>, id: &str) {
        if let Some(Value::Array(nets)) = self.data.borrow_mut().get_mut("networks") {
            nets.retain(|n| n.get("id").and_then(Value::as_str) != Some(id));
        }
        self.core.forget_secrets(id.to_string());
        self.save_soon();
    }

    pub fn save_soon(self: &Rc<Self>) {
        if self.save_id.borrow().is_some() {
            return;
        }
        let me = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || {
            if let Some(me) = me.upgrade() {
                me.save_id.borrow_mut().take();
                me.save();
            }
        });
        *self.save_id.borrow_mut() = Some(id);
    }

    pub fn save(&self) {
        let all = Value::Object(self.data.borrow().clone()).to_string();
        if let Err(e) = self.core.replace(all).and_then(|_| self.core.save()) {
            eprintln!("settings not saved: {e}");
        }
    }
}
