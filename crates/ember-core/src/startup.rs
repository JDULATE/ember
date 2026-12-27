//! Programs that start with Windows, turned on and off the way Task Manager
//! does it: through the `StartupApproved` keys, without deleting anything.

use std::path::{Path, PathBuf};

use crate::Error;
use crate::registry::{RawValue, RegPath, Registry};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN32: &str = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";

/// Where an entry comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// `HKCU\...\Run`: only this user.
    UserRun,
    /// `HKLM\...\Run`: every user.
    MachineRun,
    /// The 32-bit view of `HKLM\...\Run`.
    MachineRun32,
    /// The user's Startup folder.
    UserFolder,
    /// The Startup folder of every user.
    CommonFolder,
}

impl Source {
    pub const ALL: [Source; 5] = [
        Source::UserRun,
        Source::MachineRun,
        Source::MachineRun32,
        Source::UserFolder,
        Source::CommonFolder,
    ];

    /// The key that lists the entries, for the registry sources.
    fn run_key(self) -> Option<RegPath> {
        let (hive, sub) = match self {
            Source::UserRun => ("HKCU", RUN),
            Source::MachineRun => ("HKLM", RUN),
            Source::MachineRun32 => ("HKLM", RUN32),
            _ => return None,
        };
        format!("{hive}\\{sub}").parse().ok()
    }

    /// The key that says which entries are turned off.
    fn approved_key(self) -> RegPath {
        let (hive, leaf) = match self {
            Source::UserRun => ("HKCU", "Run"),
            Source::MachineRun => ("HKLM", "Run"),
            Source::MachineRun32 => ("HKLM", "Run32"),
            Source::UserFolder => ("HKCU", "StartupFolder"),
            Source::CommonFolder => ("HKLM", "StartupFolder"),
        };
        format!("{hive}\\{APPROVED}\\{leaf}").parse().expect("valid path")
    }

    /// Whether changing it needs administrator rights.
    pub fn needs_admin(self) -> bool {
        matches!(
            self,
            Source::MachineRun | Source::MachineRun32 | Source::CommonFolder
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            Source::UserRun | Source::MachineRun32 | Source::MachineRun => "Registro",
            Source::UserFolder | Source::CommonFolder => "Carpeta Inicio",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The value name, or the file name in a Startup folder.
    pub name: String,
    /// The command line, or the file's path.
    pub command: String,
    pub source: Source,
    pub enabled: bool,
}

impl Entry {
    /// A readable name: the file name without `.lnk`.
    pub fn display_name(&self) -> &str {
        match self.source {
            Source::UserFolder | Source::CommonFolder => self.name.strip_suffix(".lnk").unwrap_or(&self.name),
            _ => &self.name,
        }
    }

    /// Whether this entry is for every user, so changing it needs admin.
    pub fn all_users(&self) -> bool {
        self.source.needs_admin()
    }
}

/// Task Manager marks an entry off with an odd first byte (3) and on with an
/// even one (2); entries with no mark are on.
fn is_enabled(mark: Option<&RawValue>) -> bool {
    match mark {
        Some(v) => v.bytes.first().is_none_or(|b| b & 1 == 0),
        None => true,
    }
}

/// The mark Task Manager writes: 12 bytes, the first one 2 or 3, then the time
/// it was turned off (zero when on).
fn mark(enabled: bool) -> RawValue {
    let mut bytes = vec![0u8; 12];
    if enabled {
        bytes[0] = 2;
    } else {
        bytes[0] = 3;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() / 100)
            .unwrap_or(0) as u64;
        // FILETIME counts 100 ns intervals since 1601.
        let filetime = now + 116_444_736_000_000_000;
        bytes[4..].copy_from_slice(&filetime.to_le_bytes());
    }
    RawValue {
        vtype: crate::registry::REG_BINARY,
        bytes,
    }
}

/// The Startup folders: the user's, then everyone's.
pub fn folders() -> [(Source, Option<PathBuf>); 2] {
    let under = |var: &str| {
        std::env::var_os(var).map(|p| PathBuf::from(p).join(r"Microsoft\Windows\Start Menu\Programs\Startup"))
    };
    [
        (Source::UserFolder, under("APPDATA")),
        (Source::CommonFolder, under("ProgramData")),
    ]
}

fn folder_entries(dir: &Path) -> Vec<(String, String)> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<(String, String)> = rd
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.eq_ignore_ascii_case("desktop.ini"))
        .map(|n| (n.clone(), dir.join(&n).display().to_string()))
        .collect();
    out.sort();
    out
}

/// Every startup entry: the registry ones from `reg`, the folder ones from
/// the given folders.
pub fn list(reg: &impl Registry, folders: &[(Source, Option<PathBuf>)]) -> Result<Vec<Entry>, Error> {
    let mut out = Vec::new();
    for source in [Source::UserRun, Source::MachineRun, Source::MachineRun32] {
        let key = source.run_key().expect("registry source");
        let approved = source.approved_key();
        let mut values = reg.values(&key)?;
        values.sort_by_key(|a| a.0.to_lowercase());
        for (name, raw) in values {
            if name.is_empty() {
                continue;
            }
            let command = match raw.decode() {
                Some(crate::model::RegValue::String(s) | crate::model::RegValue::ExpandString(s)) => s,
                _ => continue,
            };
            let enabled = is_enabled(reg.get(&approved, &name)?.as_ref());
            out.push(Entry {
                name,
                command,
                source,
                enabled,
            });
        }
    }
    for (source, dir) in folders {
        let Some(dir) = dir else { continue };
        let approved = source.approved_key();
        for (name, command) in folder_entries(dir) {
            let enabled = is_enabled(reg.get(&approved, &name)?.as_ref());
            out.push(Entry {
                name,
                command,
                source: *source,
                enabled,
            });
        }
    }
    Ok(out)
}

/// Turns an entry on or off. The entry itself is never touched.
pub fn set_enabled(reg: &mut impl Registry, entry: &Entry, enabled: bool) -> Result<(), Error> {
    reg.set(&entry.source.approved_key(), &entry.name, &mark(enabled))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::RegValue;
    use crate::registry::MemSystem;

    #[test]
    fn lists_and_toggles_registry_and_folder_entries() {
        let dir = std::env::temp_dir().join(format!("ember-startup-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Tool.lnk"), b"").unwrap();
        std::fs::write(dir.join("desktop.ini"), b"").unwrap();

        let mut reg = MemSystem::new()
            .with(
                &format!("HKCU\\{RUN}"),
                "Discord",
                RegValue::String("discord.exe".into()),
            )
            .with(
                &format!("HKLM\\{RUN}"),
                "SecurityHealth",
                RegValue::ExpandString("x.exe".into()),
            );
        let folders = [(Source::UserFolder, Some(dir.clone()))];

        let all = list(&reg, &folders).unwrap();
        assert_eq!(all.len(), 3);
        assert!(all.iter().all(|e| e.enabled));
        let tool = all.iter().find(|e| e.display_name() == "Tool").unwrap();
        assert!(!tool.all_users());

        let discord = all
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case("discord"))
            .unwrap();
        set_enabled(&mut reg, discord, false).unwrap();
        set_enabled(&mut reg, tool, false).unwrap();
        let after = list(&reg, &folders).unwrap();
        assert_eq!(after.iter().filter(|e| !e.enabled).count(), 2);
        // The entry is still there, so turning it back on restores it.
        set_enabled(&mut reg, discord, true).unwrap();
        assert_eq!(
            list(&reg, &folders)
                .unwrap()
                .iter()
                .filter(|e| !e.enabled)
                .count(),
            1
        );

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reads_task_manager_marks() {
        assert!(is_enabled(None));
        assert!(is_enabled(Some(&mark(true))));
        assert!(!is_enabled(Some(&mark(false))));
        let seven = RawValue {
            vtype: crate::registry::REG_BINARY,
            bytes: vec![7, 0, 0, 0],
        };
        assert!(!is_enabled(Some(&seven)));
    }
}
