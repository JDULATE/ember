//! Scheduled tasks, through the Task Scheduler COM API.

use crate::Error;

/// The scheduled tasks a tweak can turn off.
pub trait Tasks {
    /// Whether the task is enabled, or `None` when this PC does not have it.
    fn task_enabled(&self, path: &str) -> Result<Option<bool>, Error>;
    fn set_task_enabled(&mut self, path: &str, enabled: bool) -> Result<(), Error>;
}

#[cfg(windows)]
mod win {
    use windows::Win32::Foundation::{VARIANT_FALSE, VARIANT_TRUE};
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    };
    use windows::Win32::System::TaskScheduler::{IRegisteredTask, ITaskFolder, ITaskService, TaskScheduler};
    use windows::Win32::System::Variant::VARIANT;
    use windows::core::BSTR;

    use super::Tasks;
    use crate::Error;
    use crate::registry::WinSystem;

    fn err(path: &str, e: windows::core::Error) -> Error {
        Error::Action {
            what: format!("tarea {path}"),
            msg: e.message(),
        }
    }

    thread_local! {
        /// One connection per thread: connecting costs a few milliseconds and a
        /// tweak can name a dozen tasks.
        static ROOT: std::cell::RefCell<Option<ITaskFolder>> = const { std::cell::RefCell::new(None) };
    }

    fn root(path: &str) -> Result<ITaskFolder, Error> {
        if let Some(r) = ROOT.with(|r| r.borrow().clone()) {
            return Ok(r);
        }
        let folder = unsafe {
            // Single-threaded, as the window needs on the UI thread; fails
            // harmlessly when the thread already chose a COM model.
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let service: ITaskService =
                CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER).map_err(|e| err(path, e))?;
            let none = VARIANT::default();
            service
                .Connect(&none, &none, &none, &none)
                .map_err(|e| err(path, e))?;
            service.GetFolder(&BSTR::from("\\")).map_err(|e| err(path, e))?
        };
        ROOT.with(|r| *r.borrow_mut() = Some(folder.clone()));
        Ok(folder)
    }

    /// Opens a task by its full path, such as `\Microsoft\Windows\Autochk\Proxy`.
    /// `Ok(None)` when it does not exist.
    fn open(path: &str) -> Result<Option<IRegisteredTask>, Error> {
        match unsafe { root(path)?.GetTask(&BSTR::from(path)) } {
            Ok(t) => Ok(Some(t)),
            // ERROR_FILE_NOT_FOUND / ERROR_PATH_NOT_FOUND: not on this edition.
            Err(e) if matches!(e.code().0 as u32, 0x8007_0002 | 0x8007_0003) => Ok(None),
            Err(e) => Err(err(path, e)),
        }
    }

    impl Tasks for WinSystem {
        fn task_enabled(&self, path: &str) -> Result<Option<bool>, Error> {
            match open(path)? {
                Some(t) => Ok(Some(unsafe { t.Enabled() }.map_err(|e| err(path, e))?.as_bool())),
                None => Ok(None),
            }
        }

        fn set_task_enabled(&mut self, path: &str, enabled: bool) -> Result<(), Error> {
            let Some(t) = open(path)? else { return Ok(()) };
            unsafe { t.SetEnabled(if enabled { VARIANT_TRUE } else { VARIANT_FALSE }) }
                .map_err(|e| err(path, e))
        }
    }
}

impl Tasks for crate::registry::MemSystem {
    fn task_enabled(&self, path: &str) -> Result<Option<bool>, Error> {
        Ok(self.tasks.get(&path.to_ascii_lowercase()).copied())
    }

    fn set_task_enabled(&mut self, path: &str, enabled: bool) -> Result<(), Error> {
        if let Some(v) = self.tasks.get_mut(&path.to_ascii_lowercase()) {
            *v = enabled;
        }
        Ok(())
    }
}
