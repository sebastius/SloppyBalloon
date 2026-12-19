//! The shared core of Sloppy Balloon: everything that is the same on every platform.
//!
//! The apps use it through UniFFI bindings (Python for the GTK app now; Swift and Kotlin
//! later). See ARCHITECTURE.md in the repository.

pub mod comic;
pub mod commands;
pub mod conn;
pub mod format;
pub mod http;
pub mod i18n;
pub mod irc;
pub mod lounge;
pub mod lounge_model;
pub mod model;
pub mod proto;
pub mod settings;
pub mod words;

uniffi::setup_scaffolding!();

/// The version of the core, to check that an app was built against the right one.
#[uniffi::export]
pub fn core_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}
