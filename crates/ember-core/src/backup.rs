//! What the registry held before a tweak was applied, so reverting restores it exactly.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::Error;
use crate::registry::{RawValue, RegPath};
use crate::services::StartType;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupEntry {
    pub path: RegPath,
    pub name: String,
    /// The value before the tweak, or `None` when it did not exist.
    pub previous: Option<RawValue>,
    /// The topmost key the tweak created, deleted again on revert.
    pub created_key: Option<RegPath>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceBackup {
    pub name: String,
    pub previous: StartType,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PowerBackup {
    /// The plan that was active before the tweak.
    pub previous_active: String,
    /// A plan the tweak created, deleted again on revert.
    #[serde(default)]
    pub created: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Backup {
    pub tweak_id: String,
    /// Seconds since the Unix epoch.
    pub created_at: u64,
    /// Registry values.
    #[serde(default)]
    pub entries: Vec<BackupEntry>,
    #[serde(default)]
    pub services: Vec<ServiceBackup>,
    #[serde(default)]
    pub power: Option<PowerBackup>,
    /// Store apps that were installed before the tweak removed them.
    #[serde(default)]
    pub apps: Vec<String>,
    /// The tweak's programs were run, so revert runs their undo.
    #[serde(default)]
    pub ran: bool,
    /// Programs not run because the PC already had their change; revert does
    /// not undo them.
    #[serde(default)]
    pub skipped_runs: Vec<usize>,
    #[serde(default)]
    pub action: Option<ActionBackup>,
    #[serde(default)]
    pub tasks: Vec<TaskBackup>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskBackup {
    pub path: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionBackup {
    /// What the action needs to undo itself, such as the earlier Terminal profile.
    #[serde(default)]
    pub state: Option<String>,
}

pub trait BackupStore {
    fn load(&self, tweak_id: &str) -> Result<Option<Backup>, Error>;
    fn save(&mut self, backup: &Backup) -> Result<(), Error>;
    fn remove(&mut self, tweak_id: &str) -> Result<(), Error>;
}

/// `%LOCALAPPDATA%\Ember\backups`, or `./backups` when the variable is missing.
pub fn default_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("Ember").join("backups")
}

/// Backups as one JSON file per tweak in a folder.
#[derive(Debug, Clone)]
pub struct FileStore {
    dir: PathBuf,
}

impl FileStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// `%LOCALAPPDATA%\Ember\backups`, or `./backups` when the variable is missing.
    pub fn default_location() -> Self {
        Self::new(default_dir())
    }

    pub fn dir(&self) -> &std::path::Path {
        &self.dir
    }

    fn file(&self, tweak_id: &str) -> PathBuf {
        self.dir.join(format!("{tweak_id}.json"))
    }
}

impl BackupStore for FileStore {
    fn load(&self, tweak_id: &str) -> Result<Option<Backup>, Error> {
        match fs::read(self.file(tweak_id)) {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn save(&mut self, backup: &Backup) -> Result<(), Error> {
        fs::create_dir_all(&self.dir)?;
        // Write to a temporary file first so a crash never leaves half a backup.
        let tmp = self.dir.join(format!("{}.json.tmp", backup.tweak_id));
        fs::write(&tmp, serde_json::to_vec_pretty(backup)?)?;
        fs::rename(tmp, self.file(&backup.tweak_id))?;
        Ok(())
    }

    fn remove(&mut self, tweak_id: &str) -> Result<(), Error> {
        match fs::remove_file(self.file(tweak_id)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }
}

/// Backups in memory, for tests.
#[derive(Debug, Default, Clone)]
pub struct MemStore {
    pub backups: HashMap<String, Backup>,
}

impl BackupStore for MemStore {
    fn load(&self, tweak_id: &str) -> Result<Option<Backup>, Error> {
        Ok(self.backups.get(tweak_id).cloned())
    }

    fn save(&mut self, backup: &Backup) -> Result<(), Error> {
        self.backups.insert(backup.tweak_id.clone(), backup.clone());
        Ok(())
    }

    fn remove(&mut self, tweak_id: &str) -> Result<(), Error> {
        self.backups.remove(tweak_id);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_store_round_trip() {
        let dir = std::env::temp_dir().join(format!("ember-test-{}", std::process::id()));
        let mut store = FileStore::new(&dir);
        let b = Backup {
            tweak_id: "t".into(),
            created_at: 1,
            entries: vec![BackupEntry {
                path: "HKCU\\X".parse().unwrap(),
                name: "Y".into(),
                previous: Some(RawValue {
                    vtype: 4,
                    bytes: vec![1, 0, 0, 0],
                }),
                created_key: None,
            }],
            services: vec![ServiceBackup {
                name: "BITS".into(),
                previous: StartType::AutomaticDelayed,
            }],
            power: Some(PowerBackup {
                previous_active: "a".into(),
                created: None,
            }),
            apps: vec!["Microsoft.BingNews".into()],
            ran: true,
            skipped_runs: vec![1],
            action: None,
            tasks: vec![TaskBackup {
                path: "\\Microsoft\\Windows\\Autochk\\Proxy".into(),
                enabled: true,
            }],
        };
        assert_eq!(store.load("t").unwrap(), None);
        store.save(&b).unwrap();
        assert_eq!(store.load("t").unwrap(), Some(b));
        store.remove("t").unwrap();
        store.remove("t").unwrap();
        assert_eq!(store.load("t").unwrap(), None);
        let _ = fs::remove_dir_all(dir);
    }
}
