//! Tweak definitions as they are written in `tweaks/*.toml`.

use serde::{Deserialize, Serialize};

use crate::registry::RegPath;

/// How risky a tweak is for the average user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Risk {
    /// Harmless, cosmetic or easy to undo.
    Safe,
    /// Changes behavior the user may notice; read the description first.
    Caution,
    /// Lowers security or removes system components. Needs explicit confirmation.
    Danger,
}

/// A typed registry value as written in a definition.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RegValue {
    Dword(u32),
    Qword(u64),
    String(String),
    #[serde(rename = "expand_string")]
    ExpandString(String),
}

/// What reverting does to a value when there is no backup to restore from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum OnRevert {
    /// Write `revert` if given, otherwise delete the value.
    #[default]
    Value,
    /// Delete the whole key named by `path`, with everything under it.
    DeleteKey,
}

/// One registry value a tweak sets.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RegOp {
    /// Full key path, for example `HKCU\Control Panel\Mouse`.
    pub path: RegPath,
    /// Value name; an empty string is the key's default value.
    #[serde(default)]
    pub name: String,
    /// The value the tweak writes.
    pub value: RegValue,
    /// Windows' default, used to revert when no backup exists.
    /// When absent, reverting without a backup deletes the value.
    #[serde(default)]
    pub revert: Option<RegValue>,
    #[serde(default)]
    pub on_revert: OnRevert,
}

/// A tweak, loaded from one TOML file.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Tweak {
    pub id: String,
    pub title: String,
    pub description: String,
    pub category: Vec<String>,
    pub risk: Risk,
    #[serde(default)]
    pub recommended: bool,
    /// Restart Explorer after applying or reverting so the change shows up.
    #[serde(default)]
    pub restart_explorer: bool,
    /// The change only takes effect after a reboot.
    #[serde(default)]
    pub reboot_required: bool,
    /// Where the tweak came from, for attribution.
    #[serde(default)]
    pub credit: Option<String>,
    #[serde(default)]
    pub registry: Vec<RegOp>,
}

impl Tweak {
    /// True when any operation writes outside the current user's hive.
    pub fn needs_admin(&self) -> bool {
        self.registry.iter().any(|op| op.path.hive.needs_admin())
    }
}
