//! NVIDIA driver settings through NVAPI's Driver Settings (DRS) interface, the
//! same store the NVIDIA Control Panel writes to. Only global DWORD settings.

use crate::Error;

/// "Power management mode".
pub const POWER_MODE: u32 = 0x1057_EB71;
/// "Prefer maximum performance".
pub const POWER_MODE_MAX: u32 = 1;
/// "Low latency mode" (maximum pre-rendered frames).
pub const LOW_LATENCY: u32 = 0x007B_A09E;
/// "On": the CPU queues one frame at most.
pub const LOW_LATENCY_ON: u32 = 1;

fn err(msg: impl Into<String>) -> Error {
    Error::Action {
        what: "NVIDIA".into(),
        msg: msg.into(),
    }
}

use std::collections::HashMap;
use std::sync::Mutex;

/// Every setting Ember reads. Opening a DRS session loads the driver's whole
/// settings store (~200 ms), so they are read together once per process.
const KNOWN: [u32; 2] = [POWER_MODE, LOW_LATENCY];

/// Each known setting's value, or why NVAPI cannot be used on this PC.
type Values = Result<HashMap<u32, Option<u32>>, String>;

/// `None` until the first read.
static CACHE: Mutex<Option<Values>> = Mutex::new(None);

fn cached<R>(f: impl FnOnce(&Values) -> R) -> R {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let values = cache.get_or_insert_with(|| {
        imp::with_session(false, |s| {
            let mut map = HashMap::new();
            for id in KNOWN {
                map.insert(id, s.get(id)?);
            }
            Ok(map)
        })
        .map_err(|e| e.to_string())
    });
    f(values)
}

fn remember(id: u32, value: Option<u32>) {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(Ok(map)) = cache.as_mut() {
        map.insert(id, value);
    }
}

/// The value a setting has in the global profile, or `None` when the user
/// never changed it from the driver's default.
pub fn global(id: u32) -> Result<Option<u32>, Error> {
    if !KNOWN.contains(&id) {
        return imp::with_session(false, |s| s.get(id));
    }
    cached(|values| match values {
        Ok(map) => Ok(map.get(&id).copied().flatten()),
        Err(msg) => Err(err(msg.clone())),
    })
}

pub fn set_global(id: u32, value: u32) -> Result<(), Error> {
    imp::with_session(true, |s| s.set(id, value))?;
    remember(id, Some(value));
    Ok(())
}

/// Puts a setting back to the driver's default.
pub fn reset_global(id: u32) -> Result<(), Error> {
    imp::with_session(true, |s| s.delete(id))?;
    remember(id, None);
    Ok(())
}

/// Whether this PC has an NVIDIA driver with NVAPI.
pub fn available() -> bool {
    cached(|values| values.is_ok())
}

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;

    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows::core::{s, w};

    use super::err;
    use crate::Error;

    // Function ids from NVAPI's public nvapi_interface.h.
    const INITIALIZE: u32 = 0x0150_E828;
    const CREATE_SESSION: u32 = 0x0694_D52E;
    const DESTROY_SESSION: u32 = 0xDAD9_CFF8;
    const LOAD_SETTINGS: u32 = 0x375D_BD6B;
    const SAVE_SETTINGS: u32 = 0xFCBC_7E14;
    const GET_GLOBAL_PROFILE: u32 = 0x617B_FF9F;
    const GET_SETTING: u32 = 0x73BF_8338;
    const SET_SETTING: u32 = 0x577D_D202;
    const DELETE_SETTING: u32 = 0xE4A2_6362;

    const OK: i32 = 0;
    const SETTING_NOT_FOUND: i32 = -160;
    const DWORD_TYPE: u32 = 0;

    /// NVDRS_SETTING_V1: 12 320 bytes.
    #[repr(C)]
    struct Setting {
        version: u32,
        name: [u16; 2048],
        id: u32,
        kind: u32,
        location: u32,
        is_current_predefined: u32,
        is_predefined_valid: u32,
        predefined: [u32; 1025],
        current: [u32; 1025],
    }

    const SETTING_VERSION: u32 = size_of::<Setting>() as u32 | (1 << 16);

    impl Setting {
        fn new() -> Box<Self> {
            // All-zero is a valid empty setting.
            let mut s: Box<Self> = unsafe { Box::new_zeroed().assume_init() };
            s.version = SETTING_VERSION;
            s
        }
    }

    type Handle = *mut c_void;
    type Query = unsafe extern "C" fn(u32) -> *mut c_void;

    pub struct Session {
        query: Query,
        session: Handle,
        profile: Handle,
    }

    fn check(what: &str, status: i32) -> Result<(), Error> {
        if status == OK {
            Ok(())
        } else {
            Err(err(format!("{what} falló (código {status})")))
        }
    }

    impl Session {
        fn func<T>(&self, id: u32) -> Result<T, Error> {
            let p = unsafe { (self.query)(id) };
            if p.is_null() {
                return Err(err(format!("el driver no tiene la función 0x{id:08X}")));
            }
            Ok(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&p) })
        }

        pub fn get(&self, id: u32) -> Result<Option<u32>, Error> {
            let f: unsafe extern "C" fn(Handle, Handle, u32, *mut Setting) -> i32 = self.func(GET_SETTING)?;
            let mut s = Setting::new();
            match unsafe { f(self.session, self.profile, id, &mut *s) } {
                SETTING_NOT_FOUND => Ok(None),
                OK if s.is_current_predefined != 0 => Ok(None),
                OK => Ok(Some(s.current[0])),
                code => Err(err(format!("leer el ajuste 0x{id:08X} falló (código {code})"))),
            }
        }

        pub fn set(&self, id: u32, value: u32) -> Result<(), Error> {
            let f: unsafe extern "C" fn(Handle, Handle, *mut Setting) -> i32 = self.func(SET_SETTING)?;
            let mut s = Setting::new();
            s.id = id;
            s.kind = DWORD_TYPE;
            s.current[0] = value;
            check("guardar el ajuste", unsafe {
                f(self.session, self.profile, &mut *s)
            })
        }

        pub fn delete(&self, id: u32) -> Result<(), Error> {
            let f: unsafe extern "C" fn(Handle, Handle, u32) -> i32 = self.func(DELETE_SETTING)?;
            match unsafe { f(self.session, self.profile, id) } {
                OK | SETTING_NOT_FOUND => Ok(()),
                code => Err(err(format!("restablecer el ajuste falló (código {code})"))),
            }
        }
    }

    /// Opens a DRS session on the global profile, runs `f`, and saves when
    /// `save` is set and `f` succeeded.
    pub fn with_session<R>(save: bool, f: impl FnOnce(&Session) -> Result<R, Error>) -> Result<R, Error> {
        let lib = unsafe { LoadLibraryW(w!("nvapi64.dll")) }
            .map_err(|_| err("no hay una gráfica NVIDIA con su driver instalado"))?;
        let query = unsafe { GetProcAddress(lib, s!("nvapi_QueryInterface")) }
            .ok_or_else(|| err("nvapi64.dll no es la de NVIDIA"))?;
        let query: Query = unsafe { std::mem::transmute(query) };
        let mut s = Session {
            query,
            session: std::ptr::null_mut(),
            profile: std::ptr::null_mut(),
        };
        let init: unsafe extern "C" fn() -> i32 = s.func(INITIALIZE)?;
        check("iniciar NVAPI", unsafe { init() })?;
        let create: unsafe extern "C" fn(*mut Handle) -> i32 = s.func(CREATE_SESSION)?;
        check("abrir los ajustes del driver", unsafe { create(&mut s.session) })?;

        let result = (|| {
            let load: unsafe extern "C" fn(Handle) -> i32 = s.func(LOAD_SETTINGS)?;
            check("cargar los ajustes del driver", unsafe { load(s.session) })?;
            let global: unsafe extern "C" fn(Handle, *mut Handle) -> i32 = s.func(GET_GLOBAL_PROFILE)?;
            check("abrir el perfil global", unsafe {
                global(s.session, &mut s.profile)
            })?;
            let out = f(&s)?;
            if save {
                let save: unsafe extern "C" fn(Handle) -> i32 = s.func(SAVE_SETTINGS)?;
                check("guardar los ajustes del driver", unsafe { save(s.session) })?;
            }
            Ok(out)
        })();

        if let Ok(destroy) = s.func::<unsafe extern "C" fn(Handle) -> i32>(DESTROY_SESSION) {
            unsafe { destroy(s.session) };
        }
        result
    }

    #[test]
    fn setting_has_the_driver_size() {
        assert_eq!(size_of::<Setting>(), 12_320);
    }
}

#[cfg(not(windows))]
mod imp {
    use crate::Error;

    pub struct Session;
    impl Session {
        pub fn get(&self, _: u32) -> Result<Option<u32>, Error> {
            unreachable!()
        }
        pub fn set(&self, _: u32, _: u32) -> Result<(), Error> {
            unreachable!()
        }
        pub fn delete(&self, _: u32) -> Result<(), Error> {
            unreachable!()
        }
    }
    pub fn with_session<R>(_: bool, _: impl FnOnce(&Session) -> Result<R, Error>) -> Result<R, Error> {
        Err(super::err("solo en Windows"))
    }
}
