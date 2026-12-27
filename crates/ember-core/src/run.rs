//! Running the few system programs tweaks are allowed to name.

use crate::Error;

/// Programs a tweak may run. Everything else is rejected when the catalog
/// loads, so a definition cannot start arbitrary code.
pub const ALLOWED: &[&str] = &["bcdedit", "netsh", "powercfg", "winget"];

/// The full path of an allowed program: System32 for Windows' own tools, the
/// user's WindowsApps alias for winget.
pub fn program_path(name: &str) -> Result<String, Error> {
    let bad = || Error::Run {
        cmd: name.to_string(),
        msg: "programa no permitido".into(),
    };
    let name = ALLOWED
        .iter()
        .find(|a| a.eq_ignore_ascii_case(name))
        .ok_or_else(bad)?;
    if *name == "winget" {
        let base = std::env::var("LOCALAPPDATA").map_err(|_| bad())?;
        let path = format!(r"{base}\Microsoft\WindowsApps\winget.exe");
        if std::path::Path::new(&path).exists() {
            return Ok(path);
        }
        return Err(Error::Run {
            cmd: "winget".into(),
            msg: "winget no está instalado (App Installer de Microsoft Store)".into(),
        });
    }
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    Ok(format!(r"{root}\System32\{name}.exe"))
}

/// Runs system programs for tweaks.
pub trait Runner {
    fn run(&mut self, cmd: &[String]) -> Result<(), Error>;
}

/// The last line a program printed, as a short error message. Windows tools
/// print in the console's OEM code page, so this is lossy for accents.
fn last_line(out: &[u8]) -> String {
    String::from_utf8_lossy(out)
        .lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty())
        .unwrap_or("")
        .to_string()
}

#[cfg(windows)]
impl Runner for crate::registry::WinSystem {
    fn run(&mut self, cmd: &[String]) -> Result<(), Error> {
        let (name, args) = cmd.split_first().ok_or_else(|| Error::Run {
            cmd: String::new(),
            msg: "orden vacía".into(),
        })?;
        let program = program_path(name)?;
        let shown = cmd.join(" ");
        let mut command = std::process::Command::new(&program);
        command.args(args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let out = command.output().map_err(|e| Error::Run {
            cmd: shown.clone(),
            msg: e.to_string(),
        })?;
        if out.status.success() {
            return Ok(());
        }
        let mut msg = last_line(&out.stderr);
        if msg.is_empty() {
            msg = last_line(&out.stdout);
        }
        if msg.is_empty() {
            msg = format!("terminó con el código {}", out.status.code().unwrap_or(-1));
        }
        Err(Error::Run { cmd: shown, msg })
    }
}

impl Runner for crate::registry::MemSystem {
    fn run(&mut self, cmd: &[String]) -> Result<(), Error> {
        if cmd.first().is_some_and(|p| self.failing_programs.contains(p)) {
            return Err(Error::Run {
                cmd: cmd.join(" "),
                msg: "falló".into(),
            });
        }
        self.ran.push(cmd.to_vec());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_allowed_programs_resolve() {
        assert!(
            program_path("bcdedit")
                .unwrap()
                .ends_with(r"System32\bcdedit.exe")
        );
        assert!(program_path("NETSH").unwrap().ends_with(r"System32\netsh.exe"));
        assert!(program_path("powershell").is_err());
        assert!(program_path(r"..\..\evil").is_err());
    }
}
