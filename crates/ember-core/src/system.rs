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
        GetExitCodeProcess, INFINITE, LOGON_WITH_PROFILE, OpenProcess, OpenProcessToken,
        PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
        STARTUPINFOW, TerminateProcess, WaitForSingleObject,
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

    /// Quotes one argument the way CommandLineToArgvW reads it back.
    fn quote(arg: &str) -> String {
        if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
            return arg.to_string();
        }
        let mut out = String::from('"');
        let mut slashes = 0;
        for c in arg.chars() {
            match c {
                '\\' => slashes += 1,
                '"' => {
                    out.extend(std::iter::repeat_n('\\', slashes * 2 + 1));
                    out.push('"');
                    slashes = 0;
                    continue;
                }
                _ => {}
            }
            if c != '\\' {
                out.extend(std::iter::repeat_n('\\', slashes));
                slashes = 0;
                out.push(c);
            }
        }
        out.extend(std::iter::repeat_n('\\', slashes * 2));
        out.push('"');
        out
    }

    /// Starts a program with the signed-in user's normal token. Used from an
    /// elevated Ember for programs that must not run as administrator.
    fn spawn_unelevated(program: &str, args: &[String], flags: u32) -> Result<PROCESS_INFORMATION, String> {
        let token = unelevated_user_token().ok_or("no se encontró la sesión del usuario")?;
        let mut line: Vec<u16> = std::iter::once(quote(program))
            .chain(args.iter().map(|a| quote(a)))
            .collect::<Vec<_>>()
            .join(" ")
            .encode_utf16()
            .chain([0])
            .collect();
        let si = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            ..Default::default()
        };
        let mut pi = PROCESS_INFORMATION::default();
        unsafe {
            CreateProcessWithTokenW(
                token.0,
                LOGON_WITH_PROFILE,
                &HSTRING::from(program),
                Some(windows::core::PWSTR(line.as_mut_ptr())),
                CREATE_UNICODE_ENVIRONMENT | PROCESS_CREATION_FLAGS(flags),
                None,
                PCWSTR::null(),
                &si,
                &mut pi,
            )
        }
        .map_err(|e| e.message())?;
        Ok(pi)
    }

    /// Runs a program as the normal signed-in user and waits for it, returning
    /// its exit code. Without elevation it simply runs it.
    pub fn run_as_user(program: &str, args: &[String]) -> Result<u32, String> {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        if !is_elevated() {
            return Command::new(program)
                .args(args)
                .creation_flags(CREATE_NO_WINDOW)
                .status()
                .map(|s| s.code().unwrap_or(1) as u32)
                .map_err(|e| e.to_string());
        }
        let pi = spawn_unelevated(program, args, CREATE_NO_WINDOW)?;
        let thread = Owned(pi.hThread);
        let proc = Owned(pi.hProcess);
        drop(thread);
        let mut code = 1u32;
        unsafe {
            WaitForSingleObject(proc.0, INFINITE);
            let _ = GetExitCodeProcess(proc.0, &mut code);
        }
        Ok(code)
    }

    /// Starts Explorer as the normal user. From an elevated Ember, a plain
    /// spawn would give an elevated shell, and everything opened from it would
    /// run as administrator.
    fn start_explorer() -> bool {
        let path = explorer_path();
        if is_elevated() {
            return match spawn_unelevated(&path, &[], 0) {
                Ok(pi) => {
                    drop(Owned(pi.hThread));
                    drop(Owned(pi.hProcess));
                    true
                }
                Err(_) => false,
            };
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
pub use win::{is_elevated, restart_explorer, run_as_user};

#[cfg(not(windows))]
pub fn is_elevated() -> bool {
    false
}

#[cfg(not(windows))]
pub fn restart_explorer() -> bool {
    true
}

#[cfg(not(windows))]
pub fn run_as_user(program: &str, args: &[String]) -> Result<u32, String> {
    std::process::Command::new(program)
        .args(args)
        .status()
        .map(|s| s.code().unwrap_or(1) as u32)
        .map_err(|e| e.to_string())
}
