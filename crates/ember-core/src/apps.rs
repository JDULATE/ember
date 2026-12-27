//! Store (Appx) apps: listing, removing and reinstalling.

use crate::Error;

/// The Store apps a tweak can remove.
pub trait Apps {
    /// Names of the packages installed for the current user, plus, when Ember
    /// runs as administrator, the ones provisioned for new users.
    fn installed_apps(&self) -> Result<Vec<String>, Error>;
    /// Removes every package with this name. As administrator it removes it
    /// for all users and stops Windows from installing it for new ones.
    fn remove_app(&mut self, name: &str) -> Result<(), Error>;
    /// Installs an app again from the Microsoft Store, by its Store id.
    fn reinstall_app(&mut self, store_id: &str) -> Result<(), Error>;
}

/// Runs winget to install an app (`source` is `winget` or `msstore`), as the normal user: the Store refuses
/// installs from an elevated process for some apps.
pub fn winget_install(id: &str, source: &str) -> Result<(), Error> {
    let args: Vec<String> = [
        "install",
        "--id",
        id,
        "--exact",
        "--source",
        source,
        "--silent",
        "--accept-source-agreements",
        "--accept-package-agreements",
        "--disable-interactivity",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let program = crate::run::program_path("winget")?;
    match crate::system::run_as_user(&program, &args) {
        Ok(0) => Ok(()),
        // Already installed.
        Ok(0x8A15_002B) => Ok(()),
        Ok(code) => Err(Error::Run {
            cmd: format!("winget install {id}"),
            msg: format!("terminó con el código 0x{code:08X}"),
        }),
        Err(msg) => Err(Error::Run {
            cmd: format!("winget install {id}"),
            msg,
        }),
    }
}

#[cfg(windows)]
mod win {
    use std::collections::BTreeSet;

    use windows::Management::Deployment::{PackageManager, RemovalOptions};
    use windows::core::HSTRING;

    use super::Apps;
    use crate::Error;
    use crate::registry::WinSystem;

    fn err(name: &str, e: windows::core::Error) -> Error {
        Error::App {
            name: name.to_string(),
            msg: e.message(),
        }
    }

    impl Apps for WinSystem {
        fn installed_apps(&self) -> Result<Vec<String>, Error> {
            let pm = PackageManager::new().map_err(|e| err("PackageManager", e))?;
            let mut names = BTreeSet::new();
            let mine = pm
                .FindPackagesByUserSecurityId(&HSTRING::new())
                .map_err(|e| err("lista", e))?;
            for p in mine {
                if p.IsFramework().unwrap_or(true) || p.IsResourcePackage().unwrap_or(true) {
                    continue;
                }
                if let Ok(id) = p.Id()
                    && let Ok(n) = id.Name()
                {
                    names.insert(n.to_string_lossy());
                }
            }
            if crate::system::is_elevated()
                && let Ok(prov) = pm.FindProvisionedPackages()
            {
                for p in prov {
                    if let Ok(id) = p.Id()
                        && let Ok(n) = id.Name()
                    {
                        names.insert(n.to_string_lossy());
                    }
                }
            }
            Ok(names.into_iter().collect())
        }

        fn remove_app(&mut self, name: &str) -> Result<(), Error> {
            let pm = PackageManager::new().map_err(|e| err(name, e))?;
            let elevated = crate::system::is_elevated();
            // As administrator, look at every user's packages.
            let packages = if elevated {
                pm.FindPackages()
            } else {
                pm.FindPackagesByUserSecurityId(&HSTRING::new())
            }
            .map_err(|e| err(name, e))?;
            let mut families = BTreeSet::new();
            let mut first_error = None;
            for p in packages {
                let Ok(id) = p.Id() else { continue };
                if !id
                    .Name()
                    .is_ok_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name))
                {
                    continue;
                }
                if let Ok(f) = id.FamilyName() {
                    families.insert(f.to_string_lossy());
                }
                let Ok(full) = id.FullName() else { continue };
                let op = if elevated {
                    pm.RemovePackageWithOptionsAsync(&full, RemovalOptions::RemoveForAllUsers)
                } else {
                    pm.RemovePackageAsync(&full)
                };
                if let Err(e) = op.and_then(|op| op.join()) {
                    first_error.get_or_insert(err(name, e));
                }
            }
            if elevated {
                if let Ok(prov) = pm.FindProvisionedPackages() {
                    for p in prov {
                        if let Ok(id) = p.Id()
                            && id
                                .Name()
                                .is_ok_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name))
                            && let Ok(f) = id.FamilyName()
                        {
                            families.insert(f.to_string_lossy());
                        }
                    }
                }
                for f in &families {
                    // Not provisioned is fine: there is nothing to stop.
                    let _ = pm
                        .DeprovisionPackageForAllUsersAsync(&HSTRING::from(f.as_str()))
                        .and_then(|op| op.join());
                }
            }
            first_error.map_or(Ok(()), Err)
        }

        fn reinstall_app(&mut self, store_id: &str) -> Result<(), Error> {
            super::winget_install(store_id, "msstore")
        }
    }
}

impl Apps for crate::registry::MemSystem {
    fn installed_apps(&self) -> Result<Vec<String>, Error> {
        Ok(self.apps.iter().cloned().collect())
    }

    fn remove_app(&mut self, name: &str) -> Result<(), Error> {
        if self.failing_programs.contains(name) {
            return Err(Error::App {
                name: name.into(),
                msg: "0x80073CFA".into(),
            });
        }
        self.apps.retain(|a| !a.eq_ignore_ascii_case(name));
        Ok(())
    }

    fn reinstall_app(&mut self, store_id: &str) -> Result<(), Error> {
        self.reinstalled.push(store_id.to_string());
        Ok(())
    }
}
