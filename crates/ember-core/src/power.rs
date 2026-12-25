//! Power plans through powrprof, identified by GUID so it works in any language.

use crate::Error;

/// Windows' built-in Ultimate Performance template.
pub const ULTIMATE: &str = "e9a42b02-d5df-448d-aa00-03f14749eb61";
/// Windows' built-in Balanced plan, the fallback when there is no backup.
pub const BALANCED: &str = "381b4222-f694-41f0-9685-ff5bb260df2e";

/// Where Windows stores each plan's name resource.
pub const SCHEMES_KEY: &str = r"HKLM\SYSTEM\CurrentControlSet\Control\Power\User\PowerSchemes";

/// GUIDs are passed around as lowercase `8-4-4-4-12` strings.
pub trait Power {
    fn active_scheme(&self) -> Result<String, Error>;
    fn schemes(&self) -> Result<Vec<String>, Error>;
    /// Copies a plan and returns the new plan's GUID.
    fn duplicate_scheme(&mut self, source: &str) -> Result<String, Error>;
    fn set_active_scheme(&mut self, guid: &str) -> Result<(), Error>;
    fn delete_scheme(&mut self, guid: &str) -> Result<(), Error>;
}

/// True when a plan's stored name points at Ultimate Performance's resource
/// (`powrprof.dll,-19`), which copies of the template keep.
pub fn is_ultimate_name(friendly: &str) -> bool {
    friendly.to_ascii_lowercase().contains("powrprof.dll,-19,")
}

#[cfg(windows)]
mod win {
    use windows::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS, HLOCAL, LocalFree, WIN32_ERROR};
    use windows::Win32::System::Power::*;
    use windows::core::GUID;

    use super::Power;
    use crate::Error;
    use crate::registry::WinSystem;

    fn check(what: &str, code: WIN32_ERROR) -> Result<(), Error> {
        if code == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(Error::Power {
                what: what.to_string(),
                msg: windows::core::Error::from(code.to_hresult()).message(),
            })
        }
    }

    fn parse(guid: &str) -> Result<GUID, Error> {
        let hex: String = guid.chars().filter(|c| c.is_ascii_hexdigit()).collect();
        u128::from_str_radix(&hex, 16)
            .ok()
            .filter(|_| hex.len() == 32)
            .map(GUID::from_u128)
            .ok_or_else(|| Error::Power {
                what: "GUID".into(),
                msg: format!("invalid GUID {guid}"),
            })
    }

    fn format(g: &GUID) -> String {
        format!("{:?}", g).to_ascii_lowercase()
    }

    /// Reads a GUID that powrprof allocated with LocalAlloc, then frees it.
    unsafe fn take(ptr: *mut GUID) -> String {
        let s = format(unsafe { &*ptr });
        unsafe {
            LocalFree(Some(HLOCAL(ptr as _)));
        }
        s
    }

    impl Power for WinSystem {
        fn active_scheme(&self) -> Result<String, Error> {
            let mut ptr: *mut GUID = std::ptr::null_mut();
            check("PowerGetActiveScheme", unsafe {
                PowerGetActiveScheme(None, &mut ptr)
            })?;
            Ok(unsafe { take(ptr) })
        }

        fn schemes(&self) -> Result<Vec<String>, Error> {
            let mut out = Vec::new();
            for index in 0.. {
                let mut g = GUID::zeroed();
                let mut size = size_of::<GUID>() as u32;
                let code = unsafe {
                    PowerEnumerate(
                        None,
                        None,
                        None,
                        ACCESS_SCHEME,
                        index,
                        Some(&mut g as *mut _ as *mut u8),
                        &mut size,
                    )
                };
                if code == ERROR_NO_MORE_ITEMS {
                    break;
                }
                check("PowerEnumerate", code)?;
                out.push(format(&g));
            }
            Ok(out)
        }

        fn duplicate_scheme(&mut self, source: &str) -> Result<String, Error> {
            let src = parse(source)?;
            let mut ptr: *mut GUID = std::ptr::null_mut();
            check("PowerDuplicateScheme", unsafe {
                PowerDuplicateScheme(None, &src, &mut ptr)
            })?;
            Ok(unsafe { take(ptr) })
        }

        fn set_active_scheme(&mut self, guid: &str) -> Result<(), Error> {
            let g = parse(guid)?;
            check("PowerSetActiveScheme", unsafe {
                PowerSetActiveScheme(None, Some(&g))
            })
        }

        fn delete_scheme(&mut self, guid: &str) -> Result<(), Error> {
            let g = parse(guid)?;
            check("PowerDeleteScheme", unsafe { PowerDeleteScheme(None, &g) })
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn guid_round_trip() {
            let g = parse(super::super::ULTIMATE).unwrap();
            assert_eq!(format(&g), super::super::ULTIMATE);
        }
    }
}

impl crate::registry::MemSystem {
    /// Adds a plan with its stored name, as Windows keeps it under `SCHEMES_KEY`.
    pub fn with_plan(mut self, guid: &str, friendly: &str, active: bool) -> Self {
        use crate::registry::Registry;
        let path = format!("{SCHEMES_KEY}\\{guid}").parse().expect("valid path");
        let value = crate::registry::RawValue::from(&crate::model::RegValue::ExpandString(friendly.into()));
        self.set(&path, "FriendlyName", &value).expect("in-memory set");
        self.power_schemes.push(guid.to_string());
        if active {
            self.active_scheme = guid.to_string();
        }
        self
    }
}

impl Power for crate::registry::MemSystem {
    fn active_scheme(&self) -> Result<String, Error> {
        Ok(self.active_scheme.clone())
    }

    fn schemes(&self) -> Result<Vec<String>, Error> {
        Ok(self.power_schemes.clone())
    }

    fn duplicate_scheme(&mut self, source: &str) -> Result<String, Error> {
        use crate::registry::Registry;
        let new = format!("00000000-0000-0000-0000-{:012}", self.power_schemes.len());
        let src = format!("{SCHEMES_KEY}\\{source}").parse().expect("valid path");
        let dst = format!("{SCHEMES_KEY}\\{new}").parse().expect("valid path");
        if let Some(v) = self.get(&src, "FriendlyName")? {
            self.set(&dst, "FriendlyName", &v)?;
        }
        self.power_schemes.push(new.clone());
        Ok(new)
    }

    fn set_active_scheme(&mut self, guid: &str) -> Result<(), Error> {
        self.active_scheme = guid.to_string();
        Ok(())
    }

    fn delete_scheme(&mut self, guid: &str) -> Result<(), Error> {
        use crate::registry::Registry;
        self.power_schemes.retain(|g| g != guid);
        self.delete_key(&format!("{SCHEMES_KEY}\\{guid}").parse().expect("valid path"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_ultimate_in_any_language() {
        assert!(is_ultimate_name(
            r"@%SystemRoot%\system32\powrprof.dll,-19,Ultimate Performance"
        ));
        assert!(is_ultimate_name(
            r"@%SystemRoot%\system32\powrprof.dll,-19,Máximo rendimiento"
        ));
        assert!(!is_ultimate_name(
            r"@%SystemRoot%\system32\powrprof.dll,-15,Balanced"
        ));
        assert!(!is_ultimate_name("AMD Ryzen High Performance"));
    }
}
