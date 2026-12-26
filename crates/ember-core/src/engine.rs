//! Applying, reverting and checking tweaks against a registry.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::Error;
use crate::backup::{Backup, BackupEntry, BackupStore};
use crate::model::{OnRevert, Tweak};
use crate::registry::{RawValue, RegPath, Registry};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Every value matches what the tweak writes.
    Applied,
    /// No value matches.
    NotApplied,
    /// Some values match; `matching` of `total`.
    Partial { matching: usize, total: usize },
}

/// What the caller should do after a change so it takes effect.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Outcome {
    pub restart_explorer: bool,
    pub reboot_required: bool,
    /// Reverting restored the exact earlier values from a backup.
    pub from_backup: bool,
}

pub struct Engine<R, S> {
    pub registry: R,
    pub store: S,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl<R: Registry, S: BackupStore> Engine<R, S> {
    pub fn new(registry: R, store: S) -> Self {
        Self { registry, store }
    }

    pub fn status(&self, tweak: &Tweak) -> Result<Status, Error> {
        let total = tweak.registry.len();
        let mut matching = 0;
        for op in &tweak.registry {
            let current = self.registry.get(&op.path, &op.name)?;
            if current.and_then(|v| v.decode()).as_ref() == Some(&op.value) {
                matching += 1;
            }
        }
        Ok(match matching {
            0 => Status::NotApplied,
            m if m == total => Status::Applied,
            m => Status::Partial { matching: m, total },
        })
    }

    pub fn has_backup(&self, tweak: &Tweak) -> Result<bool, Error> {
        Ok(self.store.load(&tweak.id)?.is_some())
    }

    /// The first key on the way to `path` that does not exist yet.
    fn first_missing(&self, path: &RegPath) -> Result<Option<RegPath>, Error> {
        for p in path.prefixes() {
            if !self.registry.key_exists(&p)? {
                return Ok(Some(p));
            }
        }
        Ok(None)
    }

    /// Records the current state, then writes every value. If a write fails,
    /// the values already written are put back and the error is returned.
    pub fn apply(&mut self, tweak: &Tweak) -> Result<Outcome, Error> {
        // Keep the oldest backup: it holds the state before Ember touched anything.
        let existing = self.store.load(&tweak.id)?;
        let created_now = existing.is_none();
        let backup = match existing {
            Some(b) => b,
            None => {
                let mut entries = Vec::with_capacity(tweak.registry.len());
                for op in &tweak.registry {
                    entries.push(BackupEntry {
                        path: op.path.clone(),
                        name: op.name.clone(),
                        previous: self.registry.get(&op.path, &op.name)?,
                        created_key: self.first_missing(&op.path)?,
                    });
                }
                let b = Backup {
                    tweak_id: tweak.id.clone(),
                    created_at: now(),
                    entries,
                };
                // Saved before writing, so a crash halfway can still be reverted.
                self.store.save(&b)?;
                b
            }
        };

        for (i, op) in tweak.registry.iter().enumerate() {
            if let Err(e) = self.registry.set(&op.path, &op.name, &RawValue::from(&op.value)) {
                // Best effort: undo what this call wrote; the original error wins.
                if self.restore(&backup.entries[..i]).is_ok() && created_now {
                    let _ = self.store.remove(&tweak.id);
                }
                return Err(e);
            }
        }

        Ok(Outcome {
            restart_explorer: tweak.restart_explorer,
            reboot_required: tweak.reboot_required,
            from_backup: false,
        })
    }

    fn restore(&mut self, entries: &[BackupEntry]) -> Result<(), Error> {
        for e in entries.iter().rev() {
            match &e.previous {
                Some(v) => self.registry.set(&e.path, &e.name, v)?,
                None => self.registry.delete_value(&e.path, &e.name)?,
            }
        }
        let mut created: Vec<&RegPath> = entries.iter().filter_map(|e| e.created_key.as_ref()).collect();
        created.sort();
        created.dedup();
        for key in created {
            self.registry.delete_key(key)?;
        }
        Ok(())
    }

    /// Puts back the values from before `apply`. Without a backup it falls back
    /// to the Windows defaults written in the definition.
    pub fn revert(&mut self, tweak: &Tweak) -> Result<Outcome, Error> {
        let from_backup = match self.store.load(&tweak.id)? {
            Some(b) => {
                self.restore(&b.entries)?;
                self.store.remove(&tweak.id)?;
                true
            }
            None => {
                for op in &tweak.registry {
                    match (op.on_revert, &op.revert) {
                        (OnRevert::DeleteKey, _) => self.registry.delete_key(&op.path)?,
                        (OnRevert::Value, Some(v)) => {
                            self.registry.set(&op.path, &op.name, &RawValue::from(v))?
                        }
                        (OnRevert::Value, None) => self.registry.delete_value(&op.path, &op.name)?,
                    }
                }
                false
            }
        };
        Ok(Outcome {
            restart_explorer: tweak.restart_explorer,
            reboot_required: tweak.reboot_required,
            from_backup,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup::MemStore;
    use crate::model::RegValue;
    use crate::registry::MemRegistry;

    fn tweak(src: &str) -> Tweak {
        toml::from_str(src).unwrap()
    }

    const MOUSE: &str = r#"
        id = "mouse"
        title = "t"
        description = "d"
        category = ["General"]
        risk = "safe"
        [[registry]]
        path = 'HKCU\Control Panel\Mouse'
        name = "MouseSpeed"
        value = { string = "0" }
        revert = { string = "1" }
        [[registry]]
        path = 'HKCU\Control Panel\Mouse'
        name = "MouseThreshold1"
        value = { string = "0" }
        revert = { string = "6" }
    "#;

    #[test]
    fn apply_then_revert_restores_exact_previous_values() {
        let reg = MemRegistry::new()
            .with(
                "HKCU\\Control Panel\\Mouse",
                "MouseSpeed",
                RegValue::String("2".into()),
            )
            .with(
                "HKCU\\Control Panel\\Mouse",
                "MouseThreshold1",
                RegValue::String("9".into()),
            );
        let mut e = Engine::new(reg, MemStore::default());
        let t = tweak(MOUSE);

        assert_eq!(e.status(&t).unwrap(), Status::NotApplied);
        e.apply(&t).unwrap();
        assert_eq!(e.status(&t).unwrap(), Status::Applied);
        assert!(e.has_backup(&t).unwrap());

        let out = e.revert(&t).unwrap();
        assert!(out.from_backup);
        // The user's own values, not the Windows defaults in the definition.
        assert_eq!(
            e.registry.value("HKCU\\Control Panel\\Mouse", "MouseSpeed"),
            Some(RegValue::String("2".into()))
        );
        assert_eq!(
            e.registry.value("HKCU\\Control Panel\\Mouse", "MouseThreshold1"),
            Some(RegValue::String("9".into()))
        );
        assert!(!e.has_backup(&t).unwrap());
    }

    #[test]
    fn applying_twice_keeps_the_original_backup() {
        let reg = MemRegistry::new().with(
            "HKCU\\Control Panel\\Mouse",
            "MouseSpeed",
            RegValue::String("2".into()),
        );
        let mut e = Engine::new(reg, MemStore::default());
        let t = tweak(MOUSE);
        e.apply(&t).unwrap();
        e.apply(&t).unwrap();
        e.revert(&t).unwrap();
        assert_eq!(
            e.registry.value("HKCU\\Control Panel\\Mouse", "MouseSpeed"),
            Some(RegValue::String("2".into()))
        );
        // It did not exist before, so revert removes it.
        assert_eq!(
            e.registry.value("HKCU\\Control Panel\\Mouse", "MouseThreshold1"),
            None
        );
    }

    #[test]
    fn revert_deletes_keys_the_tweak_created() {
        let t = tweak(
            r#"
            id = "policy"
            title = "t"
            description = "d"
            category = ["Privacy"]
            risk = "safe"
            [[registry]]
            path = 'HKLM\SOFTWARE\Policies\Microsoft\Windows\WindowsAI'
            name = "AllowRecallEnablement"
            value = { dword = 0 }
        "#,
        );
        let reg = MemRegistry::new().with("HKLM\\SOFTWARE\\Policies\\Microsoft", "Keep", RegValue::Dword(1));
        let mut e = Engine::new(reg, MemStore::default());
        e.apply(&t).unwrap();
        let created: RegPath = "HKLM\\SOFTWARE\\Policies\\Microsoft\\Windows".parse().unwrap();
        assert!(e.registry.key_exists(&created).unwrap());
        e.revert(&t).unwrap();
        assert!(!e.registry.key_exists(&created).unwrap());
        assert_eq!(
            e.registry.value("HKLM\\SOFTWARE\\Policies\\Microsoft", "Keep"),
            Some(RegValue::Dword(1))
        );
    }

    #[test]
    fn revert_without_backup_uses_definition_defaults() {
        let mut e = Engine::new(MemRegistry::new(), MemStore::default());
        let t = tweak(MOUSE);
        e.apply(&t).unwrap();
        e.store.backups.clear();
        let out = e.revert(&t).unwrap();
        assert!(!out.from_backup);
        assert_eq!(
            e.registry.value("HKCU\\Control Panel\\Mouse", "MouseThreshold1"),
            Some(RegValue::String("6".into()))
        );
    }

    #[test]
    fn partial_status_and_delete_key_revert() {
        let t = tweak(
            r#"
            id = "ctx"
            title = "t"
            description = "d"
            category = ["General"]
            risk = "safe"
            [[registry]]
            path = 'HKCU\Software\Classes\CLSID\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}\InprocServer32'
            value = { string = "" }
            on_revert = "delete-key"
            [[registry]]
            path = 'HKCU\Software\X'
            name = "Y"
            value = { dword = 1 }
        "#,
        );
        let mut e = Engine::new(MemRegistry::new(), MemStore::default());
        e.registry
            .set(&t.registry[1].path, "Y", &RawValue::from(&RegValue::Dword(1)))
            .unwrap();
        assert_eq!(
            e.status(&t).unwrap(),
            Status::Partial {
                matching: 1,
                total: 2
            }
        );
        e.apply(&t).unwrap();
        e.store.backups.clear();
        e.revert(&t).unwrap();
        assert!(!e.registry.key_exists(&t.registry[0].path).unwrap());
    }

    /// A registry that fails on the n-th write, to test rollback.
    struct Flaky {
        inner: MemRegistry,
        fail_at: usize,
        writes: usize,
    }

    impl Registry for Flaky {
        fn get(&self, p: &RegPath, n: &str) -> Result<Option<RawValue>, Error> {
            self.inner.get(p, n)
        }
        fn set(&mut self, p: &RegPath, n: &str, v: &RawValue) -> Result<(), Error> {
            self.writes += 1;
            if self.writes == self.fail_at {
                return Err(Error::BadPath("simulated failure".into()));
            }
            self.inner.set(p, n, v)
        }
        fn delete_value(&mut self, p: &RegPath, n: &str) -> Result<(), Error> {
            self.inner.delete_value(p, n)
        }
        fn key_exists(&self, p: &RegPath) -> Result<bool, Error> {
            self.inner.key_exists(p)
        }
        fn delete_key(&mut self, p: &RegPath) -> Result<(), Error> {
            self.inner.delete_key(p)
        }
    }

    #[test]
    fn failed_apply_rolls_back_earlier_writes() {
        let inner = MemRegistry::new().with(
            "HKCU\\Control Panel\\Mouse",
            "MouseSpeed",
            RegValue::String("2".into()),
        );
        let reg = Flaky {
            inner,
            fail_at: 2,
            writes: 0,
        };
        let mut e = Engine::new(reg, MemStore::default());
        assert!(e.apply(&tweak(MOUSE)).is_err());
        assert_eq!(
            e.registry.inner.value("HKCU\\Control Panel\\Mouse", "MouseSpeed"),
            Some(RegValue::String("2".into()))
        );
    }
}
