//! Process-level helpers: elevation check and restarting Explorer.

#[cfg(windows)]
mod win {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    use std::thread;
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        DuplicateTokenEx, GetTokenInformation, SecurityImpersonation, TOKEN_ALL_ACCESS, TOKEN_ASSIGN_PRIMARY,
        TOKEN_DUPLICATE, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation, TokenPrimary,
    };
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows::Win32::System::Threading::{
        CREATE_UNICODE_ENVIRONMENT, CreateProcessWithTokenW, GetCurrentProcess, GetCurrentProcessId,
        LOGON_WITH_PROFILE, OpenProcess, OpenProcessToken, PROCESS_INFORMATION,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, STARTUPINFOW, TerminateProcess,
    };
    use windows::core::{HSTRING, PCWSTR};

    /// A handle closed on drop.
    struct Owned(HANDLE);

    impl Drop for Owned {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    fn token_elevated(token: HANDLE) -> bool {
        let mut elevation = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        let ok = unsafe {
            GetTokenInformation(
                token,
                TokenElevation,
                Some(&mut elevation as *mut _ as *mut _),
                size_of::<TOKEN_ELEVATION>() as u32,
                &mut len,
            )
        }
        .is_ok();
        ok && elevation.TokenIsElevated != 0
    }

    /// True when Ember runs with administrator rights.
    pub fn is_elevated() -> bool {
        let mut token = HANDLE::default();
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.is_err() {
            return false;
        }
        let token = Owned(token);
        token_elevated(token.0)
    }

    fn pids_named(exe: &str) -> Vec<u32> {
        let mut pids = Vec::new();
        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
                return pids;
            };
            let snap = Owned(snap);
            let mut entry = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut more = Process32FirstW(snap.0, &mut entry).is_ok();
            while more {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                if String::from_utf16_lossy(&entry.szExeFile[..len]).eq_ignore_ascii_case(exe) {
                    pids.push(entry.th32ProcessID);
                }
                more = Process32NextW(snap.0, &mut entry).is_ok();
            }
        }
        pids
    }

    fn session_of(pid: u32) -> Option<u32> {
        let mut s = 0u32;
        unsafe { ProcessIdToSessionId(pid, &mut s) }.ok().map(|_| s)
    }

    /// A primary token of a normal, non-elevated process in our session.
    /// sihost.exe (Shell Infrastructure Host) runs as the signed-in user and
    /// survives Explorer restarts.
    fn unelevated_user_token() -> Option<Owned> {
        let my_session = session_of(unsafe { GetCurrentProcessId() })?;
        for name in ["sihost.exe", "ctfmon.exe", "RuntimeBroker.exe"] {
            for pid in pids_named(name) {
                if session_of(pid) != Some(my_session) {
                    continue;
                }
                unsafe {
                    let Ok(proc) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                        continue;
                    };
                    let proc = Owned(proc);
                    let mut tok = HANDLE::default();
                    if OpenProcessToken(
                        proc.0,
                        TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY,
                        &mut tok,
                    )
                    .is_err()
                    {
                        continue;
                    }
                    let tok = Owned(tok);
                    if token_elevated(tok.0) {
                        continue;
                    }
                    let mut primary = HANDLE::default();
                    if DuplicateTokenEx(
                        tok.0,
                        TOKEN_ALL_ACCESS,
                        None,
                        SecurityImpersonation,
                        TokenPrimary,
                        &mut primary,
                    )
                    .is_ok()
                    {
                        return Some(Owned(primary));
                    }
                }
            }
        }
        None
    }

    fn explorer_path() -> String {
        let windir = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        format!(r"{windir}\explorer.exe")
    }

    /// Starts Explorer as the normal user. From an elevated Ember, a plain
    /// spawn would give an elevated shell, and everything opened from it would
    /// run as administrator.
    fn start_explorer() -> bool {
        let path = explorer_path();
        if is_elevated() {
            let Some(token) = unelevated_user_token() else {
                return false;
            };
            let si = STARTUPINFOW {
                cb: size_of::<STARTUPINFOW>() as u32,
                ..Default::default()
            };
            let mut pi = PROCESS_INFORMATION::default();
            let ok = unsafe {
                CreateProcessWithTokenW(
                    token.0,
                    LOGON_WITH_PROFILE,
                    &HSTRING::from(path.as_str()),
                    None,
                    CREATE_UNICODE_ENVIRONMENT,
                    None,
                    PCWSTR::null(),
                    &si,
                    &mut pi,
                )
            }
            .is_ok();
            if ok {
                unsafe {
                    let _ = CloseHandle(pi.hThread);
                    let _ = CloseHandle(pi.hProcess);
                }
            }
            return ok;
        }
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        Command::new(path)
            .creation_flags(DETACHED_PROCESS)
            .spawn()
            .is_ok()
    }

    fn wait_until(timeout: Duration, mut done: impl FnMut() -> bool) -> bool {
        let start = Instant::now();
        while start.elapsed() < timeout {
            if done() {
                return true;
            }
            thread::sleep(Duration::from_millis(100));
        }
        done()
    }

    /// Ends Explorer and makes sure it comes back, so shell changes show up.
    /// Returns false if the shell could not be brought back.
    pub fn restart_explorer() -> bool {
        let old = pids_named("explorer.exe");
        for &pid in &old {
            unsafe {
                if let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, pid) {
                    let h = Owned(h);
                    let _ = TerminateProcess(h.0, 1);
                }
            }
        }
        // A terminated process stays listed for a moment; wait until it is gone
        // before deciding whether a new shell is running.
        wait_until(Duration::from_secs(3), || {
            pids_named("explorer.exe").iter().all(|p| !old.contains(p))
        });
        let new_shell = || pids_named("explorer.exe").iter().any(|p| !old.contains(p));
        // Windows often restarts the shell by itself; starting a second one while
        // it does would only open a File Explorer window.
        if wait_until(Duration::from_millis(1500), new_shell) {
            return true;
        }
        start_explorer() && wait_until(Duration::from_secs(5), new_shell)
    }
}

#[cfg(windows)]
pub use win::{is_elevated, restart_explorer};

#[cfg(not(windows))]
pub fn is_elevated() -> bool {
    false
}

#[cfg(not(windows))]
pub fn restart_explorer() -> bool {
    true
}
