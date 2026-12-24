//! The shared core of Sloppy Balloon: everything that is the same on every platform.
//!
//! The GTK app (app/) uses it as a Rust library; the apps for other systems will use it
//! through UniFFI bindings (Swift and Kotlin). See ARCHITECTURE.md in the repository.

pub mod comic;
pub mod commands;
pub mod conn;
pub mod exif;
pub mod format;
pub mod http;
pub mod i18n;
pub mod ignore;
pub mod irc;
pub mod lounge;
pub mod lounge_model;
pub mod matrix;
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
