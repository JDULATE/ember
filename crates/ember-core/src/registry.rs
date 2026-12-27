//! Registry access behind a trait, so the engine can be tested in memory.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::Error;
use crate::model::RegValue;

/// Registry value types, with their Win32 numbers.
pub const REG_SZ: u32 = 1;
pub const REG_EXPAND_SZ: u32 = 2;
pub const REG_BINARY: u32 = 3;
pub const REG_DWORD: u32 = 4;
pub const REG_QWORD: u32 = 11;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Hive {
    CurrentUser,
    LocalMachine,
    ClassesRoot,
    Users,
}

impl Hive {
    pub fn short(self) -> &'static str {
        match self {
            Hive::CurrentUser => "HKCU",
            Hive::LocalMachine => "HKLM",
            Hive::ClassesRoot => "HKCR",
            Hive::Users => "HKU",
        }
    }

    pub fn needs_admin(self) -> bool {
        !matches!(self, Hive::CurrentUser)
    }
}

/// A registry key: hive plus subkey, normalized to single backslashes.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RegPath {
    pub hive: Hive,
    pub subkey: String,
}

impl RegPath {
    /// The key's ancestors below the hive, shortest first, ending with the key itself.
    pub fn prefixes(&self) -> Vec<RegPath> {
        let parts: Vec<&str> = self.subkey.split('\\').collect();
        (1..=parts.len())
            .map(|n| RegPath {
                hive: self.hive,
                subkey: parts[..n].join("\\"),
            })
            .collect()
    }

    /// Case-insensitive key used for lookups, as the registry itself ignores case.
    fn folded(&self) -> (Hive, String) {
        (self.hive, self.subkey.to_ascii_lowercase())
    }
}

impl FromStr for RegPath {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self, Error> {
        let cleaned = s.trim().replace('/', "\\");
        let parts: Vec<&str> = cleaned.split('\\').filter(|p| !p.is_empty()).collect();
        let Some((root, rest)) = parts.split_first() else {
            return Err(Error::BadPath(s.to_string()));
        };
        let root = root.trim_end_matches(':').to_ascii_uppercase();
        let hive = match root.as_str() {
            "HKCU" | "HKEY_CURRENT_USER" => Hive::CurrentUser,
            "HKLM" | "HKEY_LOCAL_MACHINE" => Hive::LocalMachine,
            "HKCR" | "HKEY_CLASSES_ROOT" => Hive::ClassesRoot,
            "HKU" | "HKEY_USERS" => Hive::Users,
            _ => return Err(Error::BadPath(s.to_string())),
        };
        if rest.is_empty() {
            return Err(Error::BadPath(s.to_string()));
        }
        Ok(RegPath {
            hive,
            subkey: rest.join("\\"),
        })
    }
}

impl fmt::Display for RegPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}\\{}", self.hive.short(), self.subkey)
    }
}

impl Serialize for RegPath {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for RegPath {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

/// A value exactly as the registry stores it, of any type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawValue {
    pub vtype: u32,
    pub bytes: Vec<u8>,
}

fn utf16_bytes(s: &str) -> Vec<u8> {
    s.encode_utf16()
        .chain(std::iter::once(0))
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn utf16_string(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

impl From<&RegValue> for RawValue {
    fn from(v: &RegValue) -> Self {
        match v {
            RegValue::Dword(n) => RawValue {
                vtype: REG_DWORD,
                bytes: n.to_le_bytes().to_vec(),
            },
            RegValue::Qword(n) => RawValue {
                vtype: REG_QWORD,
                bytes: n.to_le_bytes().to_vec(),
            },
            RegValue::String(s) => RawValue {
                vtype: REG_SZ,
                bytes: utf16_bytes(s),
            },
            RegValue::ExpandString(s) => RawValue {
                vtype: REG_EXPAND_SZ,
                bytes: utf16_bytes(s),
            },
            RegValue::Binary(b) => RawValue {
                vtype: REG_BINARY,
                bytes: b.clone(),
            },
        }
    }
}

impl RawValue {
    /// The typed value, when it is one of the types definitions can express.
    pub fn decode(&self) -> Option<RegValue> {
        match self.vtype {
            REG_DWORD => Some(RegValue::Dword(u32::from_le_bytes(
                self.bytes.get(..4)?.try_into().ok()?,
            ))),
            REG_QWORD => Some(RegValue::Qword(u64::from_le_bytes(
                self.bytes.get(..8)?.try_into().ok()?,
            ))),
            REG_SZ => Some(RegValue::String(utf16_string(&self.bytes))),
            REG_EXPAND_SZ => Some(RegValue::ExpandString(utf16_string(&self.bytes))),
            REG_BINARY => Some(RegValue::Binary(self.bytes.clone())),
            _ => None,
        }
    }
}

/// The registry operations Ember needs. Missing keys or values are not errors
/// when reading or deleting.
pub trait Registry {
    fn get(&self, path: &RegPath, name: &str) -> Result<Option<RawValue>, Error>;
    /// Writes the value, creating the key and its parents when missing.
    fn set(&mut self, path: &RegPath, name: &str, value: &RawValue) -> Result<(), Error>;
    fn delete_value(&mut self, path: &RegPath, name: &str) -> Result<(), Error>;
    fn key_exists(&self, path: &RegPath) -> Result<bool, Error>;
    /// Deletes the key and everything under it.
    fn delete_key(&mut self, path: &RegPath) -> Result<(), Error>;
    /// Names of the key's direct subkeys; empty when the key is missing.
    fn subkeys(&self, path: &RegPath) -> Result<Vec<String>, Error>;
    /// The key's values with their names; empty when the key is missing.
    fn values(&self, path: &RegPath) -> Result<Vec<(String, RawValue)>, Error>;
}

/// An in-memory Windows (registry, services, power plans) for tests and dry runs.
#[derive(Debug, Default, Clone)]
pub struct MemSystem {
    /// Keys that exist, folded to lowercase.
    keys: BTreeMap<(Hive, String), ()>,
    /// Values by (key, lowercased name).
    values: BTreeMap<((Hive, String), String), RawValue>,
    /// Installed services and their start types.
    pub services: BTreeMap<String, crate::services::StartType>,
    /// Services whose start type cannot be changed, like protected ones on Windows.
    pub locked_services: std::collections::BTreeSet<String>,
    /// Power plan GUIDs, and the active one.
    pub power_schemes: Vec<String>,
    pub active_scheme: String,
    /// Installed Store apps by package name.
    pub apps: std::collections::BTreeSet<String>,
    /// Apps reinstalled through winget, by Store id.
    pub reinstalled: Vec<String>,
    /// Programs run, with their arguments.
    pub ran: Vec<Vec<String>>,
    /// Programs that fail when run.
    pub failing_programs: std::collections::BTreeSet<String>,
    /// Actions currently in effect.
    pub actions: Vec<crate::model::Action>,
    /// Scheduled tasks by lowercased path, and whether each is enabled.
    pub tasks: BTreeMap<String, bool>,
}

impl MemSystem {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with(mut self, path: &str, name: &str, value: RegValue) -> Self {
        let path: RegPath = path.parse().expect("valid test path");
        self.set(&path, name, &RawValue::from(&value))
            .expect("in-memory set");
        self
    }

    pub fn value(&self, path: &str, name: &str) -> Option<RegValue> {
        let path: RegPath = path.parse().ok()?;
        self.get(&path, name).ok().flatten()?.decode()
    }
}

impl Registry for MemSystem {
    fn get(&self, path: &RegPath, name: &str) -> Result<Option<RawValue>, Error> {
        Ok(self
            .values
            .get(&(path.folded(), name.to_ascii_lowercase()))
            .cloned())
    }

    fn set(&mut self, path: &RegPath, name: &str, value: &RawValue) -> Result<(), Error> {
        for p in path.prefixes() {
            self.keys.insert(p.folded(), ());
        }
        self.values
            .insert((path.folded(), name.to_ascii_lowercase()), value.clone());
        Ok(())
    }

    fn delete_value(&mut self, path: &RegPath, name: &str) -> Result<(), Error> {
        self.values.remove(&(path.folded(), name.to_ascii_lowercase()));
        Ok(())
    }

    fn key_exists(&self, path: &RegPath) -> Result<bool, Error> {
        Ok(self.keys.contains_key(&path.folded()))
    }

    fn delete_key(&mut self, path: &RegPath) -> Result<(), Error> {
        let (hive, sub) = path.folded();
        let under = |h: &Hive, s: &String| *h == hive && (*s == sub || s.starts_with(&format!("{sub}\\")));
        self.keys.retain(|(h, s), _| !under(h, s));
        self.values.retain(|((h, s), _), _| !under(h, s));
        Ok(())
    }

    fn subkeys(&self, path: &RegPath) -> Result<Vec<String>, Error> {
        let (hive, sub) = path.folded();
        let prefix = format!("{sub}\\");
        let mut out: Vec<String> = self
            .keys
            .keys()
            .filter(|(h, s)| *h == hive && s.starts_with(&prefix))
            .filter_map(|(_, s)| s[prefix.len()..].split('\\').next().map(str::to_string))
            .collect();
        out.dedup();
        Ok(out)
    }

    fn values(&self, path: &RegPath) -> Result<Vec<(String, RawValue)>, Error> {
        let key = path.folded();
        Ok(self
            .values
            .iter()
            .filter(|((k, _), _)| *k == key)
            .map(|((_, n), v)| (n.clone(), v.clone()))
            .collect())
    }
}

#[cfg(windows)]
pub use win::WinSystem;

#[cfg(windows)]
mod win {
    use std::io;

    use winreg::RegKey;
    use winreg::enums::*;

    use super::{Hive, RawValue, RegPath, Registry};
    use crate::Error;

    /// The real Windows registry, always through the 64-bit view.
    #[derive(Debug, Default, Clone, Copy)]
    pub struct WinSystem;

    fn root(h: Hive) -> RegKey {
        RegKey::predef(match h {
            Hive::CurrentUser => HKEY_CURRENT_USER,
            Hive::LocalMachine => HKEY_LOCAL_MACHINE,
            Hive::ClassesRoot => HKEY_CLASSES_ROOT,
            Hive::Users => HKEY_USERS,
        })
    }

    fn not_found(e: &io::Error) -> bool {
        e.kind() == io::ErrorKind::NotFound
    }

    fn err(path: &RegPath, name: &str, e: io::Error) -> Error {
        Error::Registry {
            path: path.to_string(),
            name: name.to_string(),
            source: e,
        }
    }

    fn vtype_from(n: u32) -> RegType {
        match n {
            1 => REG_SZ,
            2 => REG_EXPAND_SZ,
            3 => REG_BINARY,
            4 => REG_DWORD,
            5 => REG_DWORD_BIG_ENDIAN,
            6 => REG_LINK,
            7 => REG_MULTI_SZ,
            8 => REG_RESOURCE_LIST,
            9 => REG_FULL_RESOURCE_DESCRIPTOR,
            10 => REG_RESOURCE_REQUIREMENTS_LIST,
            11 => REG_QWORD,
            _ => REG_NONE,
        }
    }

    impl Registry for WinSystem {
        fn get(&self, path: &RegPath, name: &str) -> Result<Option<RawValue>, Error> {
            let key = match root(path.hive).open_subkey_with_flags(&path.subkey, KEY_READ | KEY_WOW64_64KEY) {
                Ok(k) => k,
                Err(e) if not_found(&e) => return Ok(None),
                Err(e) => return Err(err(path, name, e)),
            };
            match key.get_raw_value(name) {
                Ok(v) => Ok(Some(RawValue {
                    vtype: v.vtype as u32,
                    bytes: v.bytes.into_owned(),
                })),
                Err(e) if not_found(&e) => Ok(None),
                Err(e) => Err(err(path, name, e)),
            }
        }

        fn set(&mut self, path: &RegPath, name: &str, value: &RawValue) -> Result<(), Error> {
            let (key, _) = root(path.hive)
                .create_subkey_with_flags(&path.subkey, KEY_WRITE | KEY_WOW64_64KEY)
                .map_err(|e| err(path, name, e))?;
            let v = winreg::RegValue {
                bytes: value.bytes.as_slice().into(),
                vtype: vtype_from(value.vtype),
            };
            key.set_raw_value(name, &v).map_err(|e| err(path, name, e))
        }

        fn delete_value(&mut self, path: &RegPath, name: &str) -> Result<(), Error> {
            let key =
                match root(path.hive).open_subkey_with_flags(&path.subkey, KEY_SET_VALUE | KEY_WOW64_64KEY) {
                    Ok(k) => k,
                    Err(e) if not_found(&e) => return Ok(()),
                    Err(e) => return Err(err(path, name, e)),
                };
            match key.delete_value(name) {
                Err(e) if !not_found(&e) => Err(err(path, name, e)),
                _ => Ok(()),
            }
        }

        fn key_exists(&self, path: &RegPath) -> Result<bool, Error> {
            match root(path.hive).open_subkey_with_flags(&path.subkey, KEY_READ | KEY_WOW64_64KEY) {
                Ok(_) => Ok(true),
                Err(e) if not_found(&e) => Ok(false),
                Err(e) => Err(err(path, "", e)),
            }
        }

        fn delete_key(&mut self, path: &RegPath) -> Result<(), Error> {
            let (parent, leaf) = match path.subkey.rsplit_once('\\') {
                Some((p, l)) => (Some(p), l),
                None => (None, path.subkey.as_str()),
            };
            let base = root(path.hive);
            let parent_key = match parent {
                Some(p) => {
                    match base.open_subkey_with_flags(p, KEY_READ | KEY_WRITE | DELETE | KEY_WOW64_64KEY) {
                        Ok(k) => k,
                        Err(e) if not_found(&e) => return Ok(()),
                        Err(e) => return Err(err(path, "", e)),
                    }
                }
                None => base,
            };
            match parent_key.delete_subkey_all(leaf) {
                Err(e) if !not_found(&e) => Err(err(path, "", e)),
                _ => Ok(()),
            }
        }

        fn subkeys(&self, path: &RegPath) -> Result<Vec<String>, Error> {
            match root(path.hive).open_subkey_with_flags(&path.subkey, KEY_READ | KEY_WOW64_64KEY) {
                Ok(k) => Ok(k.enum_keys().filter_map(Result::ok).collect()),
                Err(e) if not_found(&e) => Ok(Vec::new()),
                Err(e) => Err(err(path, "", e)),
            }
        }

        fn values(&self, path: &RegPath) -> Result<Vec<(String, RawValue)>, Error> {
            match root(path.hive).open_subkey_with_flags(&path.subkey, KEY_READ | KEY_WOW64_64KEY) {
                Ok(k) => Ok(k
                    .enum_values()
                    .filter_map(Result::ok)
                    .map(|(n, v)| {
                        (
                            n,
                            RawValue {
                                vtype: v.vtype as u32,
                                bytes: v.bytes.into_owned(),
                            },
                        )
                    })
                    .collect()),
                Err(e) if not_found(&e) => Ok(Vec::new()),
                Err(e) => Err(err(path, "", e)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_powershell_and_long_forms() {
        let a: RegPath = "HKCU:\\Control Panel\\Mouse".parse().unwrap();
        let b: RegPath = "HKEY_CURRENT_USER\\\\Control Panel\\\\Mouse\\".parse().unwrap();
        assert_eq!(a, b);
        assert_eq!(a.to_string(), "HKCU\\Control Panel\\Mouse");
    }

    #[test]
    fn rejects_bad_paths() {
        assert!("HKXX\\Foo".parse::<RegPath>().is_err());
        assert!("HKLM".parse::<RegPath>().is_err());
        assert!("".parse::<RegPath>().is_err());
    }

    #[test]
    fn raw_round_trip() {
        for v in [
            RegValue::Dword(36),
            RegValue::Qword(1 << 40),
            RegValue::String("HH:mm".into()),
            RegValue::ExpandString("%SystemRoot%".into()),
            RegValue::String(String::new()),
        ] {
            assert_eq!(RawValue::from(&v).decode(), Some(v));
        }
    }

    #[test]
    fn mem_registry_is_case_insensitive_and_deletes_trees() {
        let mut r = MemSystem::new().with("HKCU\\A\\B\\C", "X", RegValue::Dword(1));
        assert_eq!(r.value("hkcu\\a\\b\\c", "x"), Some(RegValue::Dword(1)));
        assert!(r.key_exists(&"HKCU\\A\\B".parse().unwrap()).unwrap());
        r.delete_key(&"HKCU\\A\\B".parse().unwrap()).unwrap();
        assert!(!r.key_exists(&"HKCU\\A\\B\\C".parse().unwrap()).unwrap());
        assert!(r.key_exists(&"HKCU\\A".parse().unwrap()).unwrap());
        assert_eq!(r.value("HKCU\\A\\B\\C", "X"), None);
    }
}
