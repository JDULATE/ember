//! Service start types, read and changed through the Service Control Manager.

use serde::{Deserialize, Serialize};

use crate::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum StartType {
    Automatic,
    AutomaticDelayed,
    Manual,
    Disabled,
    /// Driver start types: only ever read and restored, never written by a definition.
    Boot,
    System,
}

pub trait Services {
    /// Names of every installed Win32 service.
    fn service_names(&self) -> Result<Vec<String>, Error>;
    /// The start type, or `None` when the service does not exist.
    fn start_type(&self, name: &str) -> Result<Option<StartType>, Error>;
    fn set_start_type(&mut self, name: &str, start: StartType) -> Result<(), Error>;
}

/// Matches a definition's name against installed services or apps, ignoring
/// case: exact, a prefix when it ends in `*` (per-user services such as
/// `CDPUserSvc_*` get a random suffix per session), a suffix when it starts with
/// `*` (Store apps carry a publisher prefix such as `4DF9E0F8.Netflix`), or a
/// substring with both.
pub fn expand<'a>(pattern: &str, installed: &'a [String]) -> Vec<&'a str> {
    let p = pattern.to_ascii_lowercase();
    let test: Box<dyn Fn(&str) -> bool> = match (p.strip_prefix('*'), p.strip_suffix('*')) {
        (Some(_), Some(_)) if p.len() >= 2 => {
            let mid = p[1..p.len() - 1].to_string();
            Box::new(move |n| n.contains(&mid))
        }
        (Some(suffix), None) => {
            let suffix = suffix.to_string();
            Box::new(move |n| n.ends_with(&suffix))
        }
        (None, Some(prefix)) => {
            let prefix = prefix.to_string();
            Box::new(move |n| n.starts_with(&prefix))
        }
        _ => Box::new(move |n| n == p),
    };
    installed
        .iter()
        .filter(|n| test(&n.to_ascii_lowercase()))
        .map(String::as_str)
        .collect()
}

#[cfg(windows)]
mod win {
    use windows::Win32::Foundation::{
        ERROR_INSUFFICIENT_BUFFER, ERROR_MORE_DATA, ERROR_SERVICE_DOES_NOT_EXIST,
    };
    use windows::Win32::System::Services::*;
    use windows::core::{BOOL, HSTRING, PCWSTR};

    use super::{Services, StartType};
    use crate::Error;
    use crate::registry::WinSystem;

    fn err(name: &str, e: windows::core::Error) -> Error {
        Error::Service {
            name: name.to_string(),
            msg: e.message(),
        }
    }

    /// An SCM or service handle closed on drop.
    struct Handle(SC_HANDLE);

    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseServiceHandle(self.0);
            }
        }
    }

    fn manager(access: u32) -> Result<Handle, Error> {
        unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), access) }
            .map(Handle)
            .map_err(|e| err("(SCM)", e))
    }

    fn open(name: &str, access: u32) -> Result<Option<Handle>, Error> {
        let scm = manager(SC_MANAGER_CONNECT)?;
        match unsafe { OpenServiceW(scm.0, &HSTRING::from(name), access) } {
            Ok(h) => Ok(Some(Handle(h))),
            Err(e) if e.code() == ERROR_SERVICE_DOES_NOT_EXIST.to_hresult() => Ok(None),
            Err(e) => Err(err(name, e)),
        }
    }

    fn delayed(h: &Handle, name: &str) -> Result<bool, Error> {
        let mut buf = [0u8; size_of::<SERVICE_DELAYED_AUTO_START_INFO>()];
        let mut needed = 0u32;
        unsafe {
            QueryServiceConfig2W(
                h.0,
                SERVICE_CONFIG_DELAYED_AUTO_START_INFO,
                Some(&mut buf),
                &mut needed,
            )
        }
        .map_err(|e| err(name, e))?;
        let info = unsafe { &*(buf.as_ptr() as *const SERVICE_DELAYED_AUTO_START_INFO) };
        Ok(info.fDelayedAutostart.as_bool())
    }

    impl Services for WinSystem {
        fn service_names(&self) -> Result<Vec<String>, Error> {
            let scm = manager(SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE)?;
            let mut buf: Vec<u8> = Vec::new();
            let mut names = Vec::new();
            let mut resume = 0u32;
            loop {
                let (mut needed, mut count) = (0u32, 0u32);
                let res = unsafe {
                    EnumServicesStatusExW(
                        scm.0,
                        SC_ENUM_PROCESS_INFO,
                        SERVICE_WIN32,
                        SERVICE_STATE_ALL,
                        if buf.is_empty() { None } else { Some(&mut buf) },
                        &mut needed,
                        &mut count,
                        Some(&mut resume),
                        PCWSTR::null(),
                    )
                };
                let entries = buf.as_ptr() as *const ENUM_SERVICE_STATUS_PROCESSW;
                for i in 0..count as usize {
                    let e = unsafe { &*entries.add(i) };
                    names.push(unsafe { e.lpServiceName.to_string() }.unwrap_or_default());
                }
                match res {
                    Ok(()) => return Ok(names),
                    Err(e) if e.code() == ERROR_MORE_DATA.to_hresult() => {
                        // Grow to what the SCM asked for and fetch the next batch.
                        buf.resize((needed as usize).max(buf.len()).max(64 * 1024), 0);
                    }
                    Err(e) => return Err(err("(enum)", e)),
                }
            }
        }

        fn start_type(&self, name: &str) -> Result<Option<StartType>, Error> {
            let Some(h) = open(name, SERVICE_QUERY_CONFIG)? else {
                return Ok(None);
            };
            let mut needed = 0u32;
            match unsafe { QueryServiceConfigW(h.0, None, 0, &mut needed) } {
                Err(e) if e.code() == ERROR_INSUFFICIENT_BUFFER.to_hresult() => {}
                Err(e) => return Err(err(name, e)),
                Ok(()) => {}
            }
            // u64 elements keep the buffer aligned for the struct.
            let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
            let cfg = buf.as_mut_ptr() as *mut QUERY_SERVICE_CONFIGW;
            unsafe { QueryServiceConfigW(h.0, Some(cfg), needed, &mut needed) }.map_err(|e| err(name, e))?;
            let start = unsafe { (*cfg).dwStartType };
            Ok(Some(match start {
                SERVICE_AUTO_START if delayed(&h, name)? => StartType::AutomaticDelayed,
                SERVICE_AUTO_START => StartType::Automatic,
                SERVICE_DEMAND_START => StartType::Manual,
                SERVICE_DISABLED => StartType::Disabled,
                SERVICE_BOOT_START => StartType::Boot,
                _ => StartType::System,
            }))
        }

        fn set_start_type(&mut self, name: &str, start: StartType) -> Result<(), Error> {
            let Some(h) = open(name, SERVICE_CHANGE_CONFIG | SERVICE_QUERY_CONFIG)? else {
                return Ok(());
            };
            let code = match start {
                StartType::Automatic | StartType::AutomaticDelayed => SERVICE_AUTO_START,
                StartType::Manual => SERVICE_DEMAND_START,
                StartType::Disabled => SERVICE_DISABLED,
                StartType::Boot => SERVICE_BOOT_START,
                StartType::System => SERVICE_SYSTEM_START,
            };
            unsafe {
                ChangeServiceConfigW(
                    h.0,
                    ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE),
                    code,
                    SERVICE_ERROR(SERVICE_NO_CHANGE),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    None,
                    PCWSTR::null(),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    PCWSTR::null(),
                )
            }
            .map_err(|e| err(name, e))?;
            if code == SERVICE_AUTO_START {
                let info = SERVICE_DELAYED_AUTO_START_INFO {
                    fDelayedAutostart: BOOL::from(start == StartType::AutomaticDelayed),
                };
                unsafe {
                    ChangeServiceConfig2W(
                        h.0,
                        SERVICE_CONFIG_DELAYED_AUTO_START_INFO,
                        Some(&info as *const _ as *const _),
                    )
                }
                .map_err(|e| err(name, e))?;
            }
            Ok(())
        }
    }
}

impl Services for crate::registry::MemSystem {
    fn service_names(&self) -> Result<Vec<String>, Error> {
        Ok(self.services.keys().cloned().collect())
    }

    fn start_type(&self, name: &str) -> Result<Option<StartType>, Error> {
        Ok(self
            .services
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, s)| *s))
    }

    fn set_start_type(&mut self, name: &str, start: StartType) -> Result<(), Error> {
        if self.locked_services.iter().any(|n| n.eq_ignore_ascii_case(name)) {
            return Err(Error::Service {
                name: name.to_string(),
                msg: "access denied".into(),
            });
        }
        if let Some((_, s)) = self
            .services
            .iter_mut()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
        {
            *s = start;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expand_matches_exact_and_prefix() {
        let installed: Vec<String> = ["CDPUserSvc_1a2b", "CDPSvc", "cdpusersvc_9z", "BITS"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(expand("bits", &installed), vec!["BITS"]);
        assert_eq!(
            expand("CDPUserSvc_*", &installed),
            vec!["CDPUserSvc_1a2b", "cdpusersvc_9z"]
        );
        assert!(expand("Nope", &installed).is_empty());
        let apps = [
            "4DF9E0F8.Netflix".to_string(),
            "Facebook.InstagramBeta".to_string(),
        ];
        assert_eq!(expand("*.netflix", &apps), vec!["4DF9E0F8.Netflix"]);
        assert_eq!(expand("*instagram*", &apps), vec!["Facebook.InstagramBeta"]);
    }
}
