//! Tweak definitions as they are written in `tweaks/*.toml`.

use serde::{Deserialize, Serialize};

use crate::registry::RegPath;
use crate::services::StartType;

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
    /// Raw bytes, such as `UserPreferencesMask`.
    Binary(Vec<u8>),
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
    /// Delete the value: Windows reads a missing value as its default. Same as
    /// `Value` without `revert`, but written out so it is a deliberate choice.
    DeleteValue,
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

/// One service whose start type a tweak changes.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceOp {
    /// Service name; a trailing `*` matches per-user instances such as `CDPUserSvc_*`.
    pub name: String,
    pub startup: StartType,
    /// Windows' default, used to revert when no backup exists.
    #[serde(default)]
    pub revert: Option<StartType>,
}

/// A power plan a tweak activates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PowerPlan {
    /// Ultimate Performance, created from Windows' hidden template if missing.
    Ultimate,
}

/// A Store (Appx) app a tweak removes.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AppOp {
    /// Package name, such as `Microsoft.BingNews`; a trailing `*` matches by prefix.
    pub package: String,
    /// Microsoft Store id used to reinstall the app on revert, through winget.
    #[serde(default)]
    pub store_id: Option<String>,
}

/// A scheduled task a tweak turns off; revert turns it back on.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TaskOp {
    /// Full path, such as `\Microsoft\Windows\Autochk\Proxy`.
    pub path: String,
}

/// A system program a tweak runs, for settings with no API of their own
/// (boot options, TCP settings, hibernation). Only programs from System32
/// and winget can be named.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RunOp {
    /// Program and arguments, for example `["bcdedit", "/set", "disabledynamictick", "yes"]`.
    pub apply: Vec<String>,
    /// What undoes it.
    pub revert: Vec<String>,
    /// A registry value that holds this value once the change is in effect.
    /// With it, Ember skips the program when the PC already has the change and
    /// then leaves it alone on revert, and status reads the real state.
    #[serde(default)]
    pub check: Option<RunCheck>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RunCheck {
    pub path: RegPath,
    pub name: String,
    pub value: RegValue,
}

/// Changes that need code of their own rather than a list of values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Action {
    /// Uninstall Microsoft Edge, keeping the browser profile. Reinstalled with winget.
    RemoveEdge,
    /// Uninstall OneDrive, leaving files in the OneDrive folder where they are.
    RemoveOnedrive,
    /// Make PowerShell 7 the default profile in Windows Terminal.
    PwshDefault,
    /// NVIDIA global setting "Power management mode": prefer maximum performance.
    NvidiaMaxPerformance,
    /// NVIDIA global setting "Low latency mode": on.
    NvidiaLowLatency,
}

impl Action {
    /// For the NVIDIA settings: the setting id and the value the action sets.
    pub fn nvidia_setting(self) -> Option<(u32, u32)> {
        use crate::nvidia::*;
        match self {
            Action::NvidiaMaxPerformance => Some((POWER_MODE, POWER_MODE_MAX)),
            Action::NvidiaLowLatency => Some((LOW_LATENCY, LOW_LATENCY_ON)),
            _ => None,
        }
    }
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
    #[serde(default)]
    pub services: Vec<ServiceOp>,
    #[serde(default)]
    pub power_plan: Option<PowerPlan>,
    #[serde(default)]
    pub apps: Vec<AppOp>,
    #[serde(default)]
    pub run: Vec<RunOp>,
    #[serde(default)]
    pub action: Option<Action>,
    #[serde(default)]
    pub tasks: Vec<TaskOp>,
}

impl Tweak {
    /// True when any operation writes outside the current user's hive, changes
    /// services, removes apps for every user or runs system programs, which only
    /// administrators may do.
    pub fn needs_admin(&self) -> bool {
        !self.services.is_empty()
            || !self.apps.is_empty()
            || !self.run.is_empty()
            || !self.tasks.is_empty()
            || matches!(
                self.action,
                Some(
                    Action::RemoveEdge
                        | Action::RemoveOnedrive
                        | Action::NvidiaMaxPerformance
                        | Action::NvidiaLowLatency
                )
            )
            || self.registry.iter().any(|op| op.path.hive.needs_admin())
    }

    /// True when the tweak does nothing at all.
    pub fn is_empty(&self) -> bool {
        self.registry.is_empty()
            && self.services.is_empty()
            && self.power_plan.is_none()
            && self.apps.is_empty()
            && self.run.is_empty()
            && self.action.is_none()
            && self.tasks.is_empty()
    }
}
