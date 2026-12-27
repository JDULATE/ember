//! What the PC is, for the System page, and System Restore points.

use crate::Error;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Gpu {
    pub name: String,
    /// Dedicated video memory in bytes.
    pub vram: u64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SystemInfo {
    /// "Windows 11 Pro 25H2 (26200.1234)".
    pub os: String,
    pub cpu: String,
    pub threads: usize,
    pub ram_total: u64,
    pub ram_free: u64,
    pub gpus: Vec<Gpu>,
    /// System drive letter, such as "C:".
    pub drive: String,
    pub disk_total: u64,
    pub disk_free: u64,
    pub uptime_secs: u64,
}

/// Windows 11 still reports "Windows 10" in ProductName; the build tells them apart.
pub fn os_name(product: &str, build: u32) -> String {
    if build >= 22000 {
        product.replacen("Windows 10", "Windows 11", 1)
    } else {
        product.to_string()
    }
}

/// "3 d 4 h", "5 h 12 min" or "7 min".
pub fn uptime(secs: u64) -> String {
    let (d, h, m) = (secs / 86_400, secs / 3600 % 24, secs / 60 % 60);
    match (d, h) {
        (0, 0) => format!("{m} min"),
        (0, _) => format!("{h} h {m} min"),
        _ => format!("{d} d {h} h"),
    }
}

#[cfg(windows)]
mod win {
    use windows::Win32::Foundation::ERROR_SERVICE_DISABLED;
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1};
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    use windows::Win32::System::Restore::{
        BEGIN_SYSTEM_CHANGE, END_SYSTEM_CHANGE, MODIFY_SETTINGS, RESTOREPOINTINFOW, SRSetRestorePointW,
        STATEMGRSTATUS,
    };
    use windows::Win32::System::SystemInformation::{GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows::core::HSTRING;
    use winreg::RegKey;
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY, KEY_WRITE};

    use super::*;

    const NT: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";

    fn os() -> String {
        let Ok(k) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(NT, KEY_READ | KEY_WOW64_64KEY)
        else {
            return "Windows".into();
        };
        let product: String = k.get_value("ProductName").unwrap_or_else(|_| "Windows".into());
        let display: String = k.get_value("DisplayVersion").unwrap_or_default();
        let build: String = k.get_value("CurrentBuild").unwrap_or_default();
        let ubr: u32 = k.get_value("UBR").unwrap_or(0);
        let name = os_name(&product, build.parse().unwrap_or(0));
        format!("{name} {display} ({build}.{ubr})").replace("  ", " ")
    }

    fn cpu() -> String {
        RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey_with_flags(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", KEY_READ)
            .and_then(|k| k.get_value::<String, _>("ProcessorNameString"))
            .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
            .unwrap_or_else(|_| "Desconocido".into())
    }

    fn gpus() -> Vec<Gpu> {
        let mut out = Vec::new();
        let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
            return out;
        };
        let mut i = 0;
        while let Ok(adapter) = unsafe { factory.EnumAdapters1(i) } {
            i += 1;
            let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
                continue;
            };
            if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            let len = desc
                .Description
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(desc.Description.len());
            let name = String::from_utf16_lossy(&desc.Description[..len]);
            // The same GPU shows up once per output on some drivers.
            if !out.iter().any(|g: &Gpu| g.name == name) {
                out.push(Gpu {
                    name,
                    vram: desc.DedicatedVideoMemory as u64,
                });
            }
        }
        out
    }

    pub fn system_info() -> SystemInfo {
        let mut mem = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        let _ = unsafe { GlobalMemoryStatusEx(&mut mem) };
        let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        let (mut free, mut total) = (0u64, 0u64);
        let _ = unsafe {
            GetDiskFreeSpaceExW(
                &HSTRING::from(format!("{drive}\\")),
                None,
                Some(&mut total),
                Some(&mut free),
            )
        };
        SystemInfo {
            os: os(),
            cpu: cpu(),
            threads: std::thread::available_parallelism().map_or(1, |n| n.get()),
            ram_total: mem.ullTotalPhys,
            ram_free: mem.ullAvailPhys,
            gpus: gpus(),
            drive,
            disk_total: total,
            disk_free: free,
            uptime_secs: unsafe { GetTickCount64() } / 1000,
        }
    }

    const SR_KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\SystemRestore";
    const FREQUENCY: &str = "SystemRestorePointCreationFrequency";

    fn sr_call(info: &RESTOREPOINTINFOW) -> Result<i64, Error> {
        let mut status = STATEMGRSTATUS::default();
        if unsafe { SRSetRestorePointW(info, &mut status) }.as_bool() {
            return Ok(status.llSequenceNumber);
        }
        // The struct is packed: copy the field out instead of borrowing it.
        let code = { status.nStatus };
        let msg = if code == ERROR_SERVICE_DISABLED {
            "Restaurar sistema está desactivado; actívalo en Protección del sistema".to_string()
        } else {
            windows::core::Error::from_hresult(code.to_hresult()).message()
        };
        Err(Error::Action {
            what: "Punto de restauración".into(),
            msg,
        })
    }

    /// Creates a System Restore point. Windows skips a new point when one was
    /// made in the last 24 hours, so that limit is lifted for this call only
    /// and put back afterwards. Takes a few seconds to a minute.
    pub fn create_restore_point(description: &str) -> Result<(), Error> {
        let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
        let key = hklm
            .create_subkey_with_flags(SR_KEY, KEY_READ | KEY_WRITE | KEY_WOW64_64KEY)
            .ok();
        let previous: Option<u32> = key.as_ref().and_then(|(k, _)| k.get_value(FREQUENCY).ok());
        if let Some((k, _)) = &key {
            let _ = k.set_value(FREQUENCY, &0u32);
        }

        let mut info = RESTOREPOINTINFOW {
            dwEventType: BEGIN_SYSTEM_CHANGE,
            dwRestorePtType: MODIFY_SETTINGS,
            llSequenceNumber: 0,
            ..Default::default()
        };
        let mut text = [0u16; 256];
        for (dst, src) in text.iter_mut().zip(description.encode_utf16().take(255)) {
            *dst = src;
        }
        info.szDescription = text;
        let result = sr_call(&info).and_then(|seq| {
            info.dwEventType = END_SYSTEM_CHANGE;
            info.llSequenceNumber = seq;
            sr_call(&info).map(|_| ())
        });

        if let Some((k, _)) = &key {
            let _ = match previous {
                Some(v) => k.set_value(FREQUENCY, &v),
                None => k.delete_value(FREQUENCY),
            };
        }
        result
    }
}

#[cfg(windows)]
pub use win::{create_restore_point, system_info};

#[cfg(not(windows))]
pub fn system_info() -> SystemInfo {
    SystemInfo::default()
}

#[cfg(not(windows))]
pub fn create_restore_point(_description: &str) -> Result<(), Error> {
    Err(Error::Action {
        what: "Punto de restauración".into(),
        msg: "solo en Windows".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_11_is_named_by_build() {
        assert_eq!(os_name("Windows 10 Pro", 26200), "Windows 11 Pro");
        assert_eq!(os_name("Windows 10 Pro", 19045), "Windows 10 Pro");
    }

    #[test]
    fn uptime_reads_naturally() {
        assert_eq!(uptime(420), "7 min");
        assert_eq!(uptime(5 * 3600 + 12 * 60), "5 h 12 min");
        assert_eq!(uptime(3 * 86_400 + 4 * 3600), "3 d 4 h");
    }

    #[cfg(windows)]
    #[test]
    fn this_pc_is_described() {
        let i = system_info();
        assert!(i.os.starts_with("Windows"), "{}", i.os);
        assert!(i.ram_total > i.ram_free && i.ram_free > 0);
        assert!(i.disk_total > i.disk_free);
        assert!(i.threads >= 1);
    }
}
