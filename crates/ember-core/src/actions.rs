//! Tweaks that need code of their own: Edge, OneDrive and Windows Terminal.

use crate::Error;
use crate::model::Action;

/// Changes that are not a list of values, each with its own undo.
pub trait Actions {
    /// True when the change is in effect.
    fn action_applied(&self, a: Action) -> Result<bool, Error>;
    /// Makes the change. Returns what revert needs to put things back.
    fn apply_action(&mut self, a: Action) -> Result<Option<String>, Error>;
    /// Undoes the change, with what `apply_action` returned when known.
    fn revert_action(&mut self, a: Action, saved: Option<&str>) -> Result<(), Error>;
}

/// The profile Windows Terminal generates for PowerShell 7. Terminal derives it
/// from a fixed namespace, so it is the same on every PC.
pub const PWSH_PROFILE: &str = "{574e775e-4f2a-5b96-ac1e-a2962a402336}";
/// The Windows PowerShell 5 profile, Terminal's own default.
pub const POWERSHELL5_PROFILE: &str = "{61c54bbd-c2c6-5271-96e7-009a87ff44bf}";

/// Reads `"defaultProfile": "…"` from a Terminal settings file. The file may
/// hold comments and trailing commas, so it is not parsed as strict JSON.
pub fn default_profile(settings: &str) -> Option<&str> {
    let at = settings.find("\"defaultProfile\"")?;
    let rest = &settings[at + "\"defaultProfile\"".len()..];
    let rest = rest
        .trim_start()
        .strip_prefix(':')?
        .trim_start()
        .strip_prefix('"')?;
    rest.split('"').next()
}

/// The settings with `defaultProfile` set to `guid`, editing only that string
/// so comments and layout stay as the user left them.
pub fn with_default_profile(settings: &str, guid: &str) -> Option<String> {
    match settings.find("\"defaultProfile\"") {
        Some(at) => {
            let key_end = at + "\"defaultProfile\"".len();
            let colon = key_end + settings[key_end..].find(':')?;
            let open = colon + settings[colon..].find('"')?;
            let close = open + 1 + settings[open + 1..].find('"')?;
            Some(format!(
                "{}\"{guid}\"{}",
                &settings[..open],
                &settings[close + 1..]
            ))
        }
        None => {
            let brace = settings.find('{')?;
            Some(format!(
                "{}\n    \"defaultProfile\": \"{guid}\",{}",
                &settings[..=brace],
                &settings[brace + 1..]
            ))
        }
    }
}

/// Splits an uninstall command such as `"C:\x\setup.exe" /uninstall` into the
/// program and its arguments.
pub fn split_command(cmd: &str) -> Option<(String, Vec<String>)> {
    let cmd = cmd.trim();
    let (program, rest) = if let Some(r) = cmd.strip_prefix('"') {
        let end = r.find('"')?;
        (r[..end].to_string(), &r[end + 1..])
    } else {
        let end = cmd.to_ascii_lowercase().find(".exe")? + 4;
        (cmd[..end].to_string(), &cmd[end..])
    };
    Some((program, rest.split_whitespace().map(str::to_string).collect()))
}

#[cfg(windows)]
mod win {
    use std::path::{Path, PathBuf};

    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY};

    use super::*;
    use crate::registry::WinSystem;

    fn fail(a: Action, msg: impl Into<String>) -> Error {
        let what = match a {
            Action::RemoveEdge => "Microsoft Edge",
            Action::RemoveOnedrive => "OneDrive",
            Action::PwshDefault => "Windows Terminal",
            Action::NvidiaMaxPerformance | Action::NvidiaLowLatency => "NVIDIA",
        };
        Error::Action {
            what: what.into(),
            msg: msg.into(),
        }
    }

    fn env(name: &str) -> PathBuf {
        PathBuf::from(std::env::var_os(name).unwrap_or_default())
    }

    fn edge_dir() -> PathBuf {
        env("ProgramFiles(x86)").join(r"Microsoft\Edge\Application")
    }

    fn edge_installed() -> bool {
        edge_dir().join("msedge.exe").exists()
    }

    /// The setup.exe of the newest installed Edge version.
    fn edge_setup() -> Option<PathBuf> {
        let mut best: Option<(Vec<u32>, PathBuf)> = None;
        for e in std::fs::read_dir(edge_dir()).ok()?.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let Ok(version) = name.split('.').map(str::parse).collect::<Result<Vec<u32>, _>>() else {
                continue;
            };
            let setup = e.path().join(r"Installer\setup.exe");
            if setup.exists() && best.as_ref().is_none_or(|(v, _)| version > *v) {
                best = Some((version, setup));
            }
        }
        best.map(|(_, p)| p)
    }

    /// Edge's setup refuses `--uninstall` outside the EEA unless this legacy
    /// file exists, a check Microsoft left in place.
    fn edge_stub() -> PathBuf {
        env("SystemRoot").join(r"SystemApps\Microsoft.MicrosoftEdge_8wekyb3d8bbwe\MicrosoftEdge.exe")
    }

    const ONEDRIVE_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\OneDriveSetup.exe";

    /// OneDrive's uninstall command, from a per-user or a per-machine install.
    fn onedrive_uninstall() -> Option<String> {
        for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            if let Ok(k) =
                RegKey::predef(hive).open_subkey_with_flags(ONEDRIVE_KEY, KEY_READ | KEY_WOW64_64KEY)
                && let Ok(s) = k.get_value::<String, _>("UninstallString")
            {
                return Some(s);
            }
        }
        None
    }

    /// Known folders that OneDrive's folder backup moved into OneDrive. Removing
    /// OneDrive then would leave Desktop or Documents pointing at a folder whose
    /// files may only exist in the cloud.
    fn folders_in_onedrive() -> Vec<&'static str> {
        const FOLDERS: &[(&str, &str)] = &[
            ("Desktop", "Escritorio"),
            ("Personal", "Documentos"),
            ("My Pictures", "Imágenes"),
            ("My Music", "Música"),
            ("My Video", "Vídeos"),
        ];
        let Ok(k) = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders",
            KEY_READ,
        ) else {
            return Vec::new();
        };
        FOLDERS
            .iter()
            .filter(|(v, _)| {
                k.get_value::<String, _>(v)
                    .is_ok_and(|p| p.to_ascii_lowercase().contains("onedrive"))
            })
            .map(|(_, label)| *label)
            .collect()
    }

    fn terminal_settings() -> Option<PathBuf> {
        let local = env("LOCALAPPDATA");
        [
            r"Packages\Microsoft.WindowsTerminal_8wekyb3d8bbwe\LocalState\settings.json",
            r"Packages\Microsoft.WindowsTerminalPreview_8wekyb3d8bbwe\LocalState\settings.json",
            r"Microsoft\Windows Terminal\settings.json",
        ]
        .iter()
        .map(|p| local.join(p))
        .find(|p| p.exists())
    }

    fn pwsh_installed() -> bool {
        env("ProgramFiles").join(r"PowerShell\7\pwsh.exe").exists()
    }

    fn run_wait(a: Action, program: &Path, args: &[String]) -> Result<u32, Error> {
        use std::os::windows::process::CommandExt;
        std::process::Command::new(program)
            .args(args)
            .creation_flags(0x0800_0000)
            .status()
            .map(|s| s.code().unwrap_or(1) as u32)
            .map_err(|e| fail(a, e.to_string()))
    }

    fn set_profile(a: Action, guid: &str) -> Result<(), Error> {
        let path =
            terminal_settings().ok_or_else(|| fail(a, "no encontré la configuración de Windows Terminal"))?;
        let text = std::fs::read_to_string(&path)?;
        let new = with_default_profile(&text, guid)
            .ok_or_else(|| fail(a, "settings.json no tiene el formato esperado"))?;
        let tmp = path.with_extension("json.ember-tmp");
        std::fs::write(&tmp, new)?;
        std::fs::rename(&tmp, &path)?;
        Ok(())
    }

    impl Actions for WinSystem {
        fn action_applied(&self, a: Action) -> Result<bool, Error> {
            if let Some((id, value)) = a.nvidia_setting() {
                // No NVIDIA card: simply not applied.
                return Ok(crate::nvidia::global(id).ok().flatten() == Some(value));
            }
            Ok(match a {
                Action::RemoveEdge => !edge_installed(),
                Action::RemoveOnedrive => onedrive_uninstall().is_none(),
                Action::PwshDefault => terminal_settings()
                    .and_then(|p| std::fs::read_to_string(p).ok())
                    .is_some_and(|s| {
                        default_profile(&s).is_some_and(|g| g.eq_ignore_ascii_case(PWSH_PROFILE))
                    }),
                Action::NvidiaMaxPerformance | Action::NvidiaLowLatency => unreachable!(),
            })
        }

        fn apply_action(&mut self, a: Action) -> Result<Option<String>, Error> {
            if let Some((id, value)) = a.nvidia_setting() {
                // "default" when the user never changed it: revert resets it.
                let previous = crate::nvidia::global(id)?;
                crate::nvidia::set_global(id, value)?;
                return Ok(Some(previous.map_or("default".into(), |v| v.to_string())));
            }
            match a {
                Action::RemoveEdge => {
                    let setup = edge_setup().ok_or_else(|| fail(a, "no está instalado"))?;
                    let stub = edge_stub();
                    let mut created = false;
                    if !stub.exists() {
                        // Best effort; the uninstaller says so if it still refuses.
                        created = stub.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok())
                            && std::fs::write(&stub, b"").is_ok();
                    }
                    // Without --delete-profile: bookmarks and passwords stay on disk.
                    let args: Vec<String> = ["--uninstall", "--system-level", "--force-uninstall"]
                        .map(String::from)
                        .to_vec();
                    run_wait(a, &setup, &args)?;
                    if edge_installed() {
                        return Err(fail(a, "el desinstalador de Microsoft se negó a quitarlo"));
                    }
                    Ok(created.then(|| "stub".to_string()))
                }
                Action::RemoveOnedrive => {
                    let cmd = onedrive_uninstall().ok_or_else(|| fail(a, "no está instalado"))?;
                    let moved = folders_in_onedrive();
                    if !moved.is_empty() {
                        return Err(fail(
                            a,
                            format!(
                                "{} están en OneDrive; desactiva su copia de seguridad en OneDrive y vuelve a intentarlo",
                                moved.join(", ")
                            ),
                        ));
                    }
                    let (program, mut args) =
                        split_command(&cmd).ok_or_else(|| fail(a, "orden de desinstalación rara"))?;
                    args.push("/silent".into());
                    run_wait(a, Path::new(&program), &args)?;
                    if onedrive_uninstall().is_some() {
                        return Err(fail(a, "el desinstalador terminó sin quitarlo"));
                    }
                    Ok(None)
                }
                Action::PwshDefault => {
                    if !pwsh_installed() {
                        crate::apps::winget_install("Microsoft.PowerShell", "winget")?;
                    }
                    let previous = terminal_settings()
                        .and_then(|p| std::fs::read_to_string(p).ok())
                        .and_then(|s| default_profile(&s).map(str::to_string));
                    set_profile(a, PWSH_PROFILE)?;
                    Ok(previous)
                }
                Action::NvidiaMaxPerformance | Action::NvidiaLowLatency => unreachable!(),
            }
        }

        fn revert_action(&mut self, a: Action, saved: Option<&str>) -> Result<(), Error> {
            if let Some((id, _)) = a.nvidia_setting() {
                return match saved.and_then(|s| s.parse::<u32>().ok()) {
                    Some(v) => crate::nvidia::set_global(id, v),
                    None => crate::nvidia::reset_global(id),
                };
            }
            match a {
                Action::RemoveEdge => {
                    if !edge_installed() {
                        crate::apps::winget_install("Microsoft.Edge", "winget")?;
                    }
                    if saved == Some("stub") {
                        let _ = std::fs::remove_file(edge_stub());
                        let _ = edge_stub().parent().map(std::fs::remove_dir);
                    }
                    Ok(())
                }
                Action::RemoveOnedrive => {
                    if onedrive_uninstall().is_none() {
                        crate::apps::winget_install("Microsoft.OneDrive", "winget")?;
                    }
                    Ok(())
                }
                Action::PwshDefault => set_profile(a, saved.unwrap_or(POWERSHELL5_PROFILE)),
                Action::NvidiaMaxPerformance | Action::NvidiaLowLatency => unreachable!(),
            }
        }
    }
}

impl Actions for crate::registry::MemSystem {
    fn action_applied(&self, a: Action) -> Result<bool, Error> {
        Ok(self.actions.contains(&a))
    }

    fn apply_action(&mut self, a: Action) -> Result<Option<String>, Error> {
        if !self.actions.contains(&a) {
            self.actions.push(a);
        }
        Ok(Some("previous".into()))
    }

    fn revert_action(&mut self, a: Action, _saved: Option<&str>) -> Result<(), Error> {
        self.actions.retain(|x| *x != a);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SETTINGS: &str = r#"// Terminal settings
{
    "$schema": "https://aka.ms/terminal-profiles-schema",
    "defaultProfile": "{61c54bbd-c2c6-5271-96e7-009a87ff44bf}",
    "profiles": { "list": [ ], },
}"#;

    #[test]
    fn default_profile_is_read_and_replaced_in_place() {
        assert_eq!(default_profile(SETTINGS), Some(POWERSHELL5_PROFILE));
        let new = with_default_profile(SETTINGS, PWSH_PROFILE).unwrap();
        assert_eq!(default_profile(&new), Some(PWSH_PROFILE));
        // Everything else, comments and trailing commas included, is untouched.
        assert_eq!(new.replace(PWSH_PROFILE, POWERSHELL5_PROFILE), SETTINGS);
    }

    #[test]
    fn default_profile_is_added_when_missing() {
        let new = with_default_profile("{\n    \"profiles\": {}\n}", PWSH_PROFILE).unwrap();
        assert_eq!(default_profile(&new), Some(PWSH_PROFILE));
    }

    #[test]
    fn uninstall_commands_split() {
        let (p, a) = split_command(
            r#""C:\Program Files\Microsoft OneDrive\26.218\OneDriveSetup.exe"  /uninstall  /allusers"#,
        )
        .unwrap();
        assert_eq!(p, r"C:\Program Files\Microsoft OneDrive\26.218\OneDriveSetup.exe");
        assert_eq!(a, ["/uninstall", "/allusers"]);
        let (p, a) = split_command(r"C:\Users\x\OneDriveSetup.exe /uninstall").unwrap();
        assert_eq!(p, r"C:\Users\x\OneDriveSetup.exe");
        assert_eq!(a, ["/uninstall"]);
    }
}
