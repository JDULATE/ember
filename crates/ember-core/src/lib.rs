//! Ember's core: tweak definitions, a native registry engine with exact
//! backups, and the tweaks embedded in the binary.

pub mod actions;
pub mod apps;
pub mod backup;
pub mod catalog;
pub mod cleaner;
pub mod dns;
pub mod engine;
pub mod installer;
pub mod model;
pub mod nvidia;
pub mod power;
pub mod profiles;
pub mod registry;
pub mod run;
pub mod services;
pub mod startup;
pub mod sysinfo;
pub mod system;
pub mod tasks;

pub use backup::{BackupStore, FileStore};
pub use engine::{Engine, Outcome, Status};
pub use model::{Risk, Tweak};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid registry path: {0}")]
    BadPath(String),
    #[error("tweak {file}: {msg}")]
    BadTweak { file: String, msg: String },
    #[error("registry {path} [{name}]: {source}")]
    Registry {
        path: String,
        name: String,
        #[source]
        source: std::io::Error,
    },
    #[error("service {name}: {msg}")]
    Service { name: String, msg: String },
    #[error("power plan ({what}): {msg}")]
    Power { what: String, msg: String },
    #[error("app {name}: {msg}")]
    App { name: String, msg: String },
    #[error("{cmd}: {msg}")]
    Run { cmd: String, msg: String },
    #[error("{what}: {msg}")]
    Action { what: String, msg: String },
    #[error("perfil: {0}")]
    Profile(String),
    #[error("DNS ({what}): {msg}")]
    Dns { what: String, msg: String },
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("backup file: {0}")]
    Json(#[from] serde_json::Error),
}

/// The engine wired to the real registry and the default backup folder.
#[cfg(windows)]
pub fn system_engine() -> Engine<registry::WinSystem, FileStore> {
    Engine::new(registry::WinSystem, FileStore::default_location())
}
