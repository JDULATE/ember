//! Applying, reverting and checking tweaks against a system.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::Error;
use crate::actions::Actions;
use crate::apps::Apps;
use crate::backup::TaskBackup;
use crate::backup::{ActionBackup, Backup, BackupEntry, BackupStore, PowerBackup, ServiceBackup};
use crate::model::RegOp;
use crate::model::{OnRevert, PowerPlan, Tweak};
use crate::power::{self, Power};
use crate::registry::{RawValue, RegPath, Registry};
use crate::run::Runner;
use crate::services::{self, Services};
use crate::tasks::Tasks;

/// Everything the engine touches: the registry, services, power plans, Store
/// apps, system programs and the special actions.
pub trait Platform: Registry + Services + Power + Apps + Runner + Actions + Tasks {}
impl<T: Registry + Services + Power + Apps + Runner + Actions + Tasks> Platform for T {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Every operation matches what the tweak sets.
    Applied,
    /// No operation matches.
    NotApplied,
    /// Some operations match; `matching` of `total`.
    Partial { matching: usize, total: usize },
}

/// What the caller should do after a change so it takes effect, and what went wrong
/// in best-effort steps.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    pub restart_explorer: bool,
    pub reboot_required: bool,
    /// Reverting restored the exact earlier values from a backup.
    pub from_backup: bool,
    /// Services Windows refused to change, such as protected ones. The rest of
    /// the tweak still went through.
    pub warnings: Vec<String>,
}

pub struct Engine<P, S> {
    pub sys: P,
    pub store: S,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl<P: Platform, S: BackupStore> Engine<P, S> {
    pub fn new(sys: P, store: S) -> Self {
        Self { sys, store }
    }

    /// The services an entry refers to. Per-user services (`CDPUserSvc_*`) are
    /// changed through their template (`CDPUserSvc`): Windows refuses changes to
    /// the per-session instances and creates new ones from the template.
    fn resolve(&self, pattern: &str, installed: &[String]) -> Result<Vec<String>, Error> {
        if let Some(template) = pattern.strip_suffix("_*")
            && self.sys.start_type(template)?.is_some()
        {
            return Ok(vec![template.to_string()]);
        }
        Ok(services::expand(pattern, installed)
            .into_iter()
            .map(str::to_string)
            .collect())
    }

    /// The tweak's registry operations, with a `*` key in a path expanded to
    /// every subkey that exists there, such as one per network adapter.
    fn reg_ops(&self, tweak: &Tweak) -> Result<Vec<RegOp>, Error> {
        let mut out = Vec::with_capacity(tweak.registry.len());
        for op in &tweak.registry {
            let sub = &op.path.subkey;
            let star = sub.split('\\').position(|p| p == "*");
            let Some(idx) = star else {
                out.push(op.clone());
                continue;
            };
            let parts: Vec<&str> = sub.split('\\').collect();
            let parent = RegPath {
                hive: op.path.hive,
                subkey: parts[..idx].join("\\"),
            };
            for child in self.sys.subkeys(&parent)? {
                let mut p = parts.clone();
                p[idx] = &child;
                let mut o = op.clone();
                o.path = RegPath {
                    hive: op.path.hive,
                    subkey: p.join("\\"),
                };
                out.push(o);
            }
        }
        Ok(out)
    }

    /// True when the plan's stored name is Ultimate Performance's.
    fn is_ultimate(&self, guid: &str) -> Result<bool, Error> {
        if guid.eq_ignore_ascii_case(power::ULTIMATE) {
            return Ok(true);
        }
        let path: RegPath = format!("{}\\{guid}", power::SCHEMES_KEY).parse()?;
        Ok(
            match self.sys.get(&path, "FriendlyName")?.and_then(|v| v.decode()) {
                Some(crate::model::RegValue::String(s) | crate::model::RegValue::ExpandString(s)) => {
                    power::is_ultimate_name(&s)
                }
                _ => false,
            },
        )
    }

    fn find_ultimate(&self) -> Result<Option<String>, Error> {
        for g in self.sys.schemes()? {
            if self.is_ultimate(&g)? {
                return Ok(Some(g));
            }
        }
        Ok(None)
    }

    pub fn status(&self, tweak: &Tweak) -> Result<Status, Error> {
        let ops = self.reg_ops(tweak)?;
        let mut total = ops.len();
        let mut matching = 0;
        for op in &ops {
            let current = self.sys.get(&op.path, &op.name)?;
            if current.and_then(|v| v.decode()).as_ref() == Some(&op.value) {
                matching += 1;
            }
        }
        if !tweak.services.is_empty() {
            let installed = self.sys.service_names()?;
            for op in &tweak.services {
                // Entries that only confirm Windows' own default say nothing about
                // whether the tweak was applied, and services missing on this
                // edition of Windows do not count either way.
                if op.revert == Some(op.startup) {
                    continue;
                }
                let names = self.resolve(&op.name, &installed)?;
                if names.is_empty() {
                    continue;
                }
                total += 1;
                let mut all = true;
                for n in &names {
                    if self.sys.start_type(n)? != Some(op.startup) {
                        all = false;
                        break;
                    }
                }
                matching += usize::from(all);
            }
        }
        if let Some(PowerPlan::Ultimate) = tweak.power_plan {
            total += 1;
            matching += usize::from(self.is_ultimate(&self.sys.active_scheme()?)?);
        }
        if !tweak.apps.is_empty() {
            // Installed apps are still to remove. Apps Ember removed count as done;
            // others that are not here count neither way, like missing services.
            let installed = self.sys.installed_apps()?;
            let removed = self.store.load(&tweak.id)?.map(|b| b.apps).unwrap_or_default();
            for op in &tweak.apps {
                if !services::expand(&op.package, &installed).is_empty() {
                    total += 1;
                } else if !services::expand(&op.package, &removed).is_empty() {
                    total += 1;
                    matching += 1;
                }
            }
        }
        if !tweak.run.is_empty() {
            // Programs with a check are read back; for the rest, Ember's own
            // record says whether they ran.
            let mut unchecked = false;
            for op in &tweak.run {
                match &op.check {
                    Some(c) => {
                        total += 1;
                        matching += usize::from(self.check_holds(c)?);
                    }
                    None => unchecked = true,
                }
            }
            if unchecked {
                total += 1;
                matching += usize::from(self.store.load(&tweak.id)?.is_some_and(|b| b.ran));
            }
        }
        if let Some(a) = tweak.action {
            total += 1;
            matching += usize::from(self.sys.action_applied(a)?);
        }
        for t in &tweak.tasks {
            // Tasks missing on this edition count neither way.
            if let Some(enabled) = self.sys.task_enabled(&t.path)? {
                total += 1;
                matching += usize::from(!enabled);
            }
        }
        Ok(match matching {
            // Nothing left to change, such as apps that are already gone.
            _ if total == 0 => Status::Applied,
            0 => Status::NotApplied,
            m if m == total => Status::Applied,
            m => Status::Partial { matching: m, total },
        })
    }

    fn check_holds(&self, c: &crate::model::RunCheck) -> Result<bool, Error> {
        Ok(self.sys.get(&c.path, &c.name)?.and_then(|v| v.decode()).as_ref() == Some(&c.value))
    }

    pub fn has_backup(&self, tweak: &Tweak) -> Result<bool, Error> {
        Ok(self.store.load(&tweak.id)?.is_some())
    }

    /// The first key on the way to `path` that does not exist yet.
    fn first_missing(&self, path: &RegPath) -> Result<Option<RegPath>, Error> {
        for p in path.prefixes() {
            if !self.sys.key_exists(&p)? {
                return Ok(Some(p));
            }
        }
        Ok(None)
    }

    fn snapshot(&self, tweak: &Tweak) -> Result<Backup, Error> {
        let ops = self.reg_ops(tweak)?;
        let mut entries = Vec::with_capacity(ops.len());
        for op in &ops {
            entries.push(BackupEntry {
                path: op.path.clone(),
                name: op.name.clone(),
                previous: self.sys.get(&op.path, &op.name)?,
                created_key: self.first_missing(&op.path)?,
            });
        }
        let mut svcs = Vec::new();
        if !tweak.services.is_empty() {
            let installed = self.sys.service_names()?;
            for op in &tweak.services {
                for n in self.resolve(&op.name, &installed)? {
                    if let Some(previous) = self.sys.start_type(&n)? {
                        svcs.push(ServiceBackup { name: n, previous });
                    }
                }
            }
        }
        let power = match tweak.power_plan {
            Some(_) => Some(PowerBackup {
                previous_active: self.sys.active_scheme()?,
                created: None,
            }),
            None => None,
        };
        let mut apps = Vec::new();
        if !tweak.apps.is_empty() {
            let installed = self.sys.installed_apps()?;
            for op in &tweak.apps {
                apps.extend(
                    services::expand(&op.package, &installed)
                        .into_iter()
                        .map(str::to_string),
                );
            }
            apps.sort();
            apps.dedup();
        }
        Ok(Backup {
            tweak_id: tweak.id.clone(),
            created_at: now(),
            entries,
            services: svcs,
            power,
            apps,
            ran: false,
            skipped_runs: Vec::new(),
            action: None,
            tasks: {
                let mut v = Vec::new();
                for t in &tweak.tasks {
                    if let Some(enabled) = self.sys.task_enabled(&t.path)? {
                        v.push(TaskBackup {
                            path: t.path.clone(),
                            enabled,
                        });
                    }
                }
                v
            },
        })
    }

    /// Records the current state, then applies every operation. Registry writes
    /// are all or nothing: if one fails, the ones already written are put back.
    /// Service changes are best effort and failures end up in `warnings`.
    pub fn apply(&mut self, tweak: &Tweak) -> Result<Outcome, Error> {
        // Keep the oldest backup: it holds the state before Ember touched anything.
        let existing = self.store.load(&tweak.id)?;
        let created_now = existing.is_none();
        let mut backup = match existing {
            Some(b) => b,
            None => {
                let b = self.snapshot(tweak)?;
                // Saved before writing, so a crash halfway can still be reverted.
                self.store.save(&b)?;
                b
            }
        };

        for (i, op) in self.reg_ops(tweak)?.iter().enumerate() {
            if let Err(e) = self.sys.set(&op.path, &op.name, &RawValue::from(&op.value)) {
                // Best effort: undo what this call wrote; the original error wins.
                let written = &backup.entries[..i.min(backup.entries.len())];
                if self.restore_registry(written).is_ok() && created_now {
                    let _ = self.store.remove(&tweak.id);
                }
                return Err(e);
            }
        }

        let mut warnings = Vec::new();
        if !tweak.services.is_empty() {
            let installed = self.sys.service_names()?;
            for op in &tweak.services {
                for n in self.resolve(&op.name, &installed)? {
                    // Writing an unchanged value is not harmless: it can add
                    // registry values (DelayedAutostart) that were not there.
                    if self.sys.start_type(&n)? == Some(op.startup) {
                        continue;
                    }
                    if let Err(e) = self.sys.set_start_type(&n, op.startup) {
                        warnings.push(e.to_string());
                    }
                }
            }
        }

        if let Some(PowerPlan::Ultimate) = tweak.power_plan {
            let guid = match self.find_ultimate()? {
                Some(g) => g,
                None => {
                    let g = self.sys.duplicate_scheme(power::ULTIMATE)?;
                    if let Some(p) = backup.power.as_mut().filter(|p| p.created.is_none()) {
                        p.created = Some(g.clone());
                        self.store.save(&backup)?;
                    }
                    g
                }
            };
            self.sys.set_active_scheme(&guid)?;
        }

        if !tweak.apps.is_empty() {
            let installed = self.sys.installed_apps()?;
            for op in &tweak.apps {
                for name in services::expand(&op.package, &installed) {
                    if let Err(e) = self.sys.remove_app(name) {
                        warnings.push(e.to_string());
                    }
                }
            }
        }

        if !tweak.run.is_empty() {
            if !backup.ran {
                // Changes the PC already had are left out of the undo.
                for (i, op) in tweak.run.iter().enumerate() {
                    if let Some(c) = &op.check
                        && self.check_holds(c)?
                    {
                        backup.skipped_runs.push(i);
                    }
                }
                // Recorded first, so a run that fails halfway can still be undone.
                backup.ran = true;
                self.store.save(&backup)?;
            }
            for (i, op) in tweak.run.iter().enumerate() {
                if backup.skipped_runs.contains(&i) {
                    continue;
                }
                self.sys.run(&op.apply)?;
            }
        }

        if let Some(a) = tweak.action
            && !self.sys.action_applied(a)?
        {
            let state = self.sys.apply_action(a)?;
            backup.action = Some(ActionBackup { state });
            self.store.save(&backup)?;
        }

        for t in &tweak.tasks {
            if self.sys.task_enabled(&t.path)? == Some(true)
                && let Err(e) = self.sys.set_task_enabled(&t.path, false)
            {
                warnings.push(e.to_string());
            }
        }

        Ok(Outcome {
            restart_explorer: tweak.restart_explorer,
            reboot_required: tweak.reboot_required,
            from_backup: false,
            warnings,
        })
    }

    /// Reinstalls the apps a backup says were there, through their Store ids.
    fn reinstall(
        &mut self,
        tweak: &Tweak,
        names: &[String],
        warnings: &mut Vec<String>,
    ) -> Result<(), Error> {
        if names.is_empty() {
            return Ok(());
        }
        let installed = self.sys.installed_apps()?;
        let mut done = Vec::new();
        for name in names {
            if installed.iter().any(|i| i.eq_ignore_ascii_case(name)) {
                continue;
            }
            let op = tweak
                .apps
                .iter()
                .find(|op| !services::expand(&op.package, std::slice::from_ref(name)).is_empty());
            match op.and_then(|op| op.store_id.as_deref()) {
                Some(id) if done.contains(&id) => {}
                Some(id) => {
                    done.push(id);
                    if let Err(e) = self.sys.reinstall_app(id) {
                        warnings.push(e.to_string());
                    }
                }
                None => warnings.push(format!("{name}: reinstálala desde Microsoft Store")),
            }
        }
        Ok(())
    }

    /// Runs the undo of every program except those in `skip`. Without a
    /// backup (`skip` is None), programs whose check shows the change is not
    /// in effect are left alone too.
    fn undo_runs(
        &mut self,
        tweak: &Tweak,
        skip: Option<&[usize]>,
        warnings: &mut Vec<String>,
    ) -> Result<(), Error> {
        for (i, op) in tweak.run.iter().enumerate().rev() {
            let leave = match (skip, &op.check) {
                (Some(skip), _) => skip.contains(&i),
                (None, Some(c)) => !self.check_holds(c)?,
                (None, None) => false,
            };
            if leave {
                continue;
            }
            if let Err(e) = self.sys.run(&op.revert) {
                warnings.push(e.to_string());
            }
        }
        Ok(())
    }

    fn restore_registry(&mut self, entries: &[BackupEntry]) -> Result<(), Error> {
        for e in entries.iter().rev() {
            match &e.previous {
                Some(v) => self.sys.set(&e.path, &e.name, v)?,
                None => self.sys.delete_value(&e.path, &e.name)?,
            }
        }
        let mut created: Vec<&RegPath> = entries.iter().filter_map(|e| e.created_key.as_ref()).collect();
        created.sort();
        created.dedup();
        for key in created {
            self.sys.delete_key(key)?;
        }
        Ok(())
    }

    fn restore(&mut self, tweak: &Tweak, b: &Backup, warnings: &mut Vec<String>) -> Result<(), Error> {
        self.restore_registry(&b.entries)?;
        for s in &b.services {
            if self.sys.start_type(&s.name)? == Some(s.previous) {
                continue;
            }
            if let Err(e) = self.sys.set_start_type(&s.name, s.previous) {
                warnings.push(e.to_string());
            }
        }
        if let Some(p) = &b.power {
            self.sys.set_active_scheme(&p.previous_active)?;
            if let Some(created) = p.created.as_deref().filter(|c| *c != p.previous_active) {
                self.sys.delete_scheme(created)?;
            }
        }
        if b.ran {
            self.undo_runs(tweak, Some(&b.skipped_runs), warnings)?;
        }
        self.reinstall(tweak, &b.apps, warnings)?;
        if let (Some(a), Some(ab)) = (tweak.action, &b.action) {
            self.sys.revert_action(a, ab.state.as_deref())?;
        }
        for t in &b.tasks {
            if self.sys.task_enabled(&t.path)? != Some(t.enabled)
                && let Err(e) = self.sys.set_task_enabled(&t.path, t.enabled)
            {
                warnings.push(e.to_string());
            }
        }
        Ok(())
    }

    /// Puts back the state from before `apply`. Without a backup it falls back
    /// to the Windows defaults written in the definition.
    pub fn revert(&mut self, tweak: &Tweak) -> Result<Outcome, Error> {
        let mut warnings = Vec::new();
        let from_backup = match self.store.load(&tweak.id)? {
            Some(b) => {
                self.restore(tweak, &b, &mut warnings)?;
                self.store.remove(&tweak.id)?;
                true
            }
            None => {
                for t in &tweak.tasks {
                    if self.sys.task_enabled(&t.path)? == Some(false)
                        && let Err(e) = self.sys.set_task_enabled(&t.path, true)
                    {
                        warnings.push(e.to_string());
                    }
                }
                for op in &self.reg_ops(tweak)? {
                    match (op.on_revert, &op.revert) {
                        (OnRevert::DeleteKey, _) => self.sys.delete_key(&op.path)?,
                        (OnRevert::DeleteValue, _) => self.sys.delete_value(&op.path, &op.name)?,
                        (OnRevert::Value, Some(v)) => self.sys.set(&op.path, &op.name, &RawValue::from(v))?,
                        (OnRevert::Value, None) => self.sys.delete_value(&op.path, &op.name)?,
                    }
                }
                if tweak.services.iter().any(|op| op.revert.is_some()) {
                    let installed = self.sys.service_names()?;
                    for op in &tweak.services {
                        let Some(rev) = op.revert else { continue };
                        for n in self.resolve(&op.name, &installed)? {
                            if self.sys.start_type(&n)? == Some(rev) {
                                continue;
                            }
                            if let Err(e) = self.sys.set_start_type(&n, rev) {
                                warnings.push(e.to_string());
                            }
                        }
                    }
                }
                if tweak.power_plan.is_some() {
                    self.sys.set_active_scheme(power::BALANCED)?;
                }
                self.undo_runs(tweak, None, &mut warnings)?;
                if !tweak.apps.is_empty() {
                    // Without a record of what was installed, reinstalling every
                    // app in the list could add ones this PC never had.
                    warnings.push(
                        "sin copia de seguridad no se reinstalan apps; búscalas en Microsoft Store".into(),
                    );
                }
                if let Some(a) = tweak.action
                    && self.sys.action_applied(a)?
                {
                    self.sys.revert_action(a, None)?;
                }
                false
            }
        };
        Ok(Outcome {
            restart_explorer: tweak.restart_explorer,
            reboot_required: tweak.reboot_required,
            from_backup,
            warnings,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup::MemStore;
    use crate::model::RegValue;
    use crate::registry::MemSystem;
    use crate::services::StartType;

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
        let reg = MemSystem::new()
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
            e.sys.value("HKCU\\Control Panel\\Mouse", "MouseSpeed"),
            Some(RegValue::String("2".into()))
        );
        assert_eq!(
            e.sys.value("HKCU\\Control Panel\\Mouse", "MouseThreshold1"),
            Some(RegValue::String("9".into()))
        );
        assert!(!e.has_backup(&t).unwrap());
    }

    #[test]
    fn applying_twice_keeps_the_original_backup() {
        let reg = MemSystem::new().with(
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
            e.sys.value("HKCU\\Control Panel\\Mouse", "MouseSpeed"),
            Some(RegValue::String("2".into()))
        );
        // It did not exist before, so revert removes it.
        assert_eq!(e.sys.value("HKCU\\Control Panel\\Mouse", "MouseThreshold1"), None);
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
        let reg = MemSystem::new().with("HKLM\\SOFTWARE\\Policies\\Microsoft", "Keep", RegValue::Dword(1));
        let mut e = Engine::new(reg, MemStore::default());
        e.apply(&t).unwrap();
        let created: RegPath = "HKLM\\SOFTWARE\\Policies\\Microsoft\\Windows".parse().unwrap();
        assert!(e.sys.key_exists(&created).unwrap());
        e.revert(&t).unwrap();
        assert!(!e.sys.key_exists(&created).unwrap());
        assert_eq!(
            e.sys.value("HKLM\\SOFTWARE\\Policies\\Microsoft", "Keep"),
            Some(RegValue::Dword(1))
        );
    }

    #[test]
    fn revert_without_backup_uses_definition_defaults() {
        let mut e = Engine::new(MemSystem::new(), MemStore::default());
        let t = tweak(MOUSE);
        e.apply(&t).unwrap();
        e.store.backups.clear();
        let out = e.revert(&t).unwrap();
        assert!(!out.from_backup);
        assert_eq!(
            e.sys.value("HKCU\\Control Panel\\Mouse", "MouseThreshold1"),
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
        let mut e = Engine::new(MemSystem::new(), MemStore::default());
        e.sys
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
        assert!(!e.sys.key_exists(&t.registry[0].path).unwrap());
    }

    /// A registry that fails on the n-th write, to test rollback.
    struct Flaky {
        inner: MemSystem,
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
        fn subkeys(&self, p: &RegPath) -> Result<Vec<String>, Error> {
            self.inner.subkeys(p)
        }
        fn values(&self, p: &RegPath) -> Result<Vec<(String, RawValue)>, Error> {
            self.inner.values(p)
        }
    }

    impl Services for Flaky {
        fn service_names(&self) -> Result<Vec<String>, Error> {
            self.inner.service_names()
        }
        fn start_type(&self, n: &str) -> Result<Option<StartType>, Error> {
            self.inner.start_type(n)
        }
        fn set_start_type(&mut self, n: &str, s: StartType) -> Result<(), Error> {
            self.inner.set_start_type(n, s)
        }
    }

    impl Power for Flaky {
        fn active_scheme(&self) -> Result<String, Error> {
            self.inner.active_scheme()
        }
        fn schemes(&self) -> Result<Vec<String>, Error> {
            self.inner.schemes()
        }
        fn duplicate_scheme(&mut self, s: &str) -> Result<String, Error> {
            self.inner.duplicate_scheme(s)
        }
        fn set_active_scheme(&mut self, g: &str) -> Result<(), Error> {
            self.inner.set_active_scheme(g)
        }
        fn delete_scheme(&mut self, g: &str) -> Result<(), Error> {
            self.inner.delete_scheme(g)
        }
    }

    impl Apps for Flaky {
        fn installed_apps(&self) -> Result<Vec<String>, Error> {
            self.inner.installed_apps()
        }
        fn remove_app(&mut self, n: &str) -> Result<(), Error> {
            self.inner.remove_app(n)
        }
        fn reinstall_app(&mut self, id: &str) -> Result<(), Error> {
            self.inner.reinstall_app(id)
        }
    }

    impl Runner for Flaky {
        fn run(&mut self, cmd: &[String]) -> Result<(), Error> {
            self.inner.run(cmd)
        }
    }

    impl Tasks for Flaky {
        fn task_enabled(&self, p: &str) -> Result<Option<bool>, Error> {
            self.inner.task_enabled(p)
        }
        fn set_task_enabled(&mut self, p: &str, e: bool) -> Result<(), Error> {
            self.inner.set_task_enabled(p, e)
        }
    }

    impl Actions for Flaky {
        fn action_applied(&self, a: crate::model::Action) -> Result<bool, Error> {
            self.inner.action_applied(a)
        }
        fn apply_action(&mut self, a: crate::model::Action) -> Result<Option<String>, Error> {
            self.inner.apply_action(a)
        }
        fn revert_action(&mut self, a: crate::model::Action, s: Option<&str>) -> Result<(), Error> {
            self.inner.revert_action(a, s)
        }
    }

    #[test]
    fn failed_apply_rolls_back_earlier_writes() {
        let inner = MemSystem::new().with(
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
            e.sys.inner.value("HKCU\\Control Panel\\Mouse", "MouseSpeed"),
            Some(RegValue::String("2".into()))
        );
    }

    const SERVICES: &str = r#"
        id = "svc"
        title = "t"
        description = "d"
        category = ["Performance"]
        risk = "caution"
        services = [
            { name = "BITS", startup = "manual", revert = "automatic-delayed" },
            { name = "CDPUserSvc_*", startup = "manual", revert = "automatic" },
            { name = "OldSvc_*", startup = "manual", revert = "automatic" },
            { name = "Locked", startup = "disabled", revert = "manual" },
            { name = "NotOnThisPc", startup = "disabled" },
            { name = "AlreadyDefault", startup = "manual", revert = "manual" },
        ]
    "#;

    fn services_pc() -> MemSystem {
        let mut sys = MemSystem::new();
        sys.services.insert("BITS".into(), StartType::AutomaticDelayed);
        // A template with a running instance, and instances without a template.
        sys.services.insert("CDPUserSvc".into(), StartType::Automatic);
        sys.services
            .insert("CDPUserSvc_ab12".into(), StartType::Automatic);
        sys.services.insert("OldSvc_ab12".into(), StartType::Automatic);
        sys.services.insert("OldSvc_cd34".into(), StartType::Disabled);
        sys.services.insert("Locked".into(), StartType::Manual);
        sys.locked_services.insert("Locked".into());
        sys.services.insert("AlreadyDefault".into(), StartType::Manual);
        sys
    }

    #[test]
    fn services_apply_best_effort_and_revert_exactly() {
        let mut e = Engine::new(services_pc(), MemStore::default());
        let t = tweak(SERVICES);
        assert_eq!(e.status(&t).unwrap(), Status::NotApplied);

        let out = e.apply(&t).unwrap();
        assert_eq!(out.warnings.len(), 1, "{:?}", out.warnings);
        assert!(out.warnings[0].contains("Locked"));
        assert_eq!(e.sys.services["BITS"], StartType::Manual);
        // Through the template; the running instance is left alone.
        assert_eq!(e.sys.services["CDPUserSvc"], StartType::Manual);
        assert_eq!(e.sys.services["CDPUserSvc_ab12"], StartType::Automatic);
        assert_eq!(e.sys.services["OldSvc_ab12"], StartType::Manual);
        assert_eq!(e.sys.services["OldSvc_cd34"], StartType::Manual);
        // Locked does not match and NotOnThisPc does not count: 3 of 4.
        assert_eq!(
            e.status(&t).unwrap(),
            Status::Partial {
                matching: 3,
                total: 4
            }
        );

        e.revert(&t).unwrap();
        // Each instance gets its own earlier value back, not the definition's default.
        assert_eq!(e.sys.services["BITS"], StartType::AutomaticDelayed);
        assert_eq!(e.sys.services["CDPUserSvc"], StartType::Automatic);
        assert_eq!(e.sys.services["OldSvc_ab12"], StartType::Automatic);
        assert_eq!(e.sys.services["OldSvc_cd34"], StartType::Disabled);
    }

    #[test]
    fn unchanged_services_are_not_written() {
        let mut sys = services_pc();
        // Already at the target: writing it would fail, so a warning means a write.
        sys.services.insert("Locked".into(), StartType::Disabled);
        let mut e = Engine::new(sys, MemStore::default());
        let out = e.apply(&tweak(SERVICES)).unwrap();
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
        let out = e.revert(&tweak(SERVICES)).unwrap();
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    }

    #[test]
    fn services_revert_without_backup_uses_defaults() {
        let mut e = Engine::new(services_pc(), MemStore::default());
        let t = tweak(SERVICES);
        e.apply(&t).unwrap();
        e.store.backups.clear();
        e.revert(&t).unwrap();
        assert_eq!(e.sys.services["OldSvc_cd34"], StartType::Automatic);
    }

    const ULTIMATE_TWEAK: &str = r#"
        id = "ultimate"
        title = "t"
        description = "d"
        category = ["Performance"]
        risk = "safe"
        power_plan = "ultimate"
    "#;

    fn power_pc() -> MemSystem {
        MemSystem::new()
            .with_plan(
                power::BALANCED,
                r"@%SystemRoot%\system32\powrprof.dll,-15,Balanced",
                false,
            )
            .with_plan(
                power::ULTIMATE,
                r"@%SystemRoot%\system32\powrprof.dll,-19,Ultimate Performance",
                false,
            )
            .with_plan(
                "9935e61f-1661-40c5-ae2f-8495027d5d5d",
                "AMD Ryzen High Performance",
                true,
            )
    }

    #[test]
    fn ultimate_plan_is_created_once_and_removed_on_revert() {
        let mut sys = power_pc();
        // The hidden template is not listed by PowerEnumerate until it is copied.
        sys.power_schemes.retain(|g| g != power::ULTIMATE);
        let mut e = Engine::new(sys, MemStore::default());
        let t = tweak(ULTIMATE_TWEAK);
        assert_eq!(e.status(&t).unwrap(), Status::NotApplied);

        e.apply(&t).unwrap();
        assert_eq!(e.status(&t).unwrap(), Status::Applied);
        let created = e.sys.active_scheme.clone();
        assert_ne!(created, power::ULTIMATE);
        assert!(e.sys.power_schemes.contains(&created));

        // Applying again reuses the plan instead of piling up copies.
        e.apply(&t).unwrap();
        assert_eq!(e.sys.power_schemes.len(), 3);

        e.revert(&t).unwrap();
        assert_eq!(e.sys.active_scheme, "9935e61f-1661-40c5-ae2f-8495027d5d5d");
        assert!(!e.sys.power_schemes.contains(&created));
    }

    #[test]
    fn existing_ultimate_plan_is_reused_and_kept() {
        let mut e = Engine::new(power_pc(), MemStore::default());
        let t = tweak(ULTIMATE_TWEAK);
        e.apply(&t).unwrap();
        assert_eq!(e.sys.active_scheme, power::ULTIMATE);
        e.revert(&t).unwrap();
        assert!(e.sys.power_schemes.iter().any(|g| g == power::ULTIMATE));
        assert_eq!(e.sys.active_scheme, "9935e61f-1661-40c5-ae2f-8495027d5d5d");
    }

    const APPS: &str = r#"
        id = "bing"
        title = "t"
        description = "d"
        category = ["Debloat"]
        risk = "caution"
        apps = [
            { package = "Microsoft.BingNews", store_id = "9WZDNCRFHVFW" },
            { package = "Microsoft.BingWeather", store_id = "9WZDNCRFJ3Q2" },
            { package = "Microsoft.BingSports" },
            { package = "Microsoft.BingFinance", store_id = "X" },
        ]
    "#;

    fn apps_pc() -> MemSystem {
        let mut sys = MemSystem::new();
        for a in [
            "Microsoft.BingNews",
            "Microsoft.BingWeather",
            "Microsoft.BingSports",
            "Keep.Me",
        ] {
            sys.apps.insert(a.into());
        }
        sys
    }

    #[test]
    fn apps_are_removed_and_only_those_installed_come_back() {
        let mut e = Engine::new(apps_pc(), MemStore::default());
        let t = tweak(APPS);
        // BingFinance is not installed and does not count.
        assert_eq!(e.status(&t).unwrap(), Status::NotApplied);
        let out = e.apply(&t).unwrap();
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
        assert_eq!(e.sys.apps.iter().collect::<Vec<_>>(), ["Keep.Me"]);
        assert_eq!(e.status(&t).unwrap(), Status::Applied);

        let out = e.revert(&t).unwrap();
        // BingFinance was never here, so it is not installed on revert.
        assert_eq!(e.sys.reinstalled, ["9WZDNCRFHVFW", "9WZDNCRFJ3Q2"]);
        assert_eq!(out.warnings.len(), 1);
        assert!(out.warnings[0].contains("Microsoft.BingSports"));
    }

    #[test]
    fn a_failed_app_removal_is_a_warning() {
        let mut sys = apps_pc();
        sys.failing_programs.insert("Microsoft.BingWeather".into());
        let mut e = Engine::new(sys, MemStore::default());
        let t = tweak(APPS);
        let out = e.apply(&t).unwrap();
        assert_eq!(out.warnings.len(), 1);
        assert_eq!(
            e.status(&t).unwrap(),
            Status::Partial {
                matching: 2,
                total: 3
            }
        );
    }

    const RUN: &str = r#"
        id = "tick"
        title = "t"
        description = "d"
        category = ["Performance"]
        risk = "danger"
        [[run]]
        apply = ["bcdedit", "/set", "disabledynamictick", "yes"]
        revert = ["bcdedit", "/deletevalue", "disabledynamictick"]
    "#;

    #[test]
    fn run_ops_are_tracked_by_the_backup_and_undone() {
        let mut e = Engine::new(MemSystem::new(), MemStore::default());
        let t = tweak(RUN);
        assert_eq!(e.status(&t).unwrap(), Status::NotApplied);
        e.apply(&t).unwrap();
        assert_eq!(e.status(&t).unwrap(), Status::Applied);
        e.revert(&t).unwrap();
        assert_eq!(e.sys.ran, [t.run[0].apply.clone(), t.run[0].revert.clone()]);
        assert_eq!(e.status(&t).unwrap(), Status::NotApplied);
    }

    #[test]
    fn a_failed_run_keeps_the_backup_so_it_can_be_reverted() {
        let mut sys = MemSystem::new();
        sys.failing_programs.insert("bcdedit".into());
        let mut e = Engine::new(sys, MemStore::default());
        let t = tweak(RUN);
        assert!(e.apply(&t).is_err());
        assert!(e.has_backup(&t).unwrap());
    }

    #[test]
    fn actions_apply_once_and_revert_with_their_state() {
        let t = tweak(
            r#"
            id = "pwsh"
            title = "t"
            description = "d"
            category = ["General"]
            risk = "safe"
            action = "pwsh-default"
        "#,
        );
        let mut e = Engine::new(MemSystem::new(), MemStore::default());
        e.apply(&t).unwrap();
        assert_eq!(e.status(&t).unwrap(), Status::Applied);
        let b = e.store.load("pwsh").unwrap().unwrap();
        assert_eq!(b.action.unwrap().state.as_deref(), Some("previous"));
        e.revert(&t).unwrap();
        assert_eq!(e.status(&t).unwrap(), Status::NotApplied);
    }

    const HIBERNATE: &str = r#"
        id = "hib"
        title = "t"
        description = "d"
        category = ["Performance"]
        risk = "caution"
        [[run]]
        apply = ["powercfg", "/hibernate", "off"]
        revert = ["powercfg", "/hibernate", "on"]
        check = { path = 'HKLM\SYSTEM\CurrentControlSet\Control\Power', name = "HibernateEnabled", value = { dword = 0 } }
    "#;

    #[test]
    fn a_change_the_pc_already_had_is_not_undone() {
        // Hibernation already off: apply runs nothing and revert must not turn it on.
        let sys = MemSystem::new().with(
            "HKLM\\SYSTEM\\CurrentControlSet\\Control\\Power",
            "HibernateEnabled",
            RegValue::Dword(0),
        );
        let mut e = Engine::new(sys, MemStore::default());
        let t = tweak(HIBERNATE);
        assert_eq!(e.status(&t).unwrap(), Status::Applied);
        e.apply(&t).unwrap();
        e.revert(&t).unwrap();
        assert!(e.sys.ran.is_empty(), "{:?}", e.sys.ran);
    }

    #[test]
    fn checked_runs_report_the_real_state() {
        let sys = MemSystem::new().with(
            "HKLM\\SYSTEM\\CurrentControlSet\\Control\\Power",
            "HibernateEnabled",
            RegValue::Dword(1),
        );
        let mut e = Engine::new(sys, MemStore::default());
        let t = tweak(HIBERNATE);
        assert_eq!(e.status(&t).unwrap(), Status::NotApplied);
        e.apply(&t).unwrap();
        assert_eq!(e.sys.ran, [t.run[0].apply.clone()]);
        e.revert(&t).unwrap();
        assert_eq!(e.sys.ran.len(), 2);
    }

    #[test]
    fn a_star_key_covers_every_subkey() {
        let t = tweak(
            r#"
            id = "nagle"
            title = "t"
            description = "d"
            category = ["Network"]
            risk = "safe"
            [[registry]]
            path = 'HKLM\SYSTEM\Tcpip\Interfaces\*'
            name = "TcpNoDelay"
            value = { dword = 1 }
            on_revert = "delete-value"
        "#,
        );
        let sys = MemSystem::new()
            .with("HKLM\\SYSTEM\\Tcpip\\Interfaces\\{a}", "X", RegValue::Dword(0))
            .with(
                "HKLM\\SYSTEM\\Tcpip\\Interfaces\\{b}",
                "TcpNoDelay",
                RegValue::Dword(0),
            );
        let mut e = Engine::new(sys, MemStore::default());
        assert_eq!(e.status(&t).unwrap(), Status::NotApplied);
        e.apply(&t).unwrap();
        assert_eq!(e.status(&t).unwrap(), Status::Applied);
        e.revert(&t).unwrap();
        assert_eq!(
            e.sys.value("HKLM\\SYSTEM\\Tcpip\\Interfaces\\{a}", "TcpNoDelay"),
            None
        );
        assert_eq!(
            e.sys.value("HKLM\\SYSTEM\\Tcpip\\Interfaces\\{b}", "TcpNoDelay"),
            Some(RegValue::Dword(0))
        );
    }

    #[test]
    fn tasks_are_disabled_and_restored_as_they_were() {
        let t = tweak(
            r#"
            id = "tasks"
            title = "t"
            description = "d"
            category = ["Privacy"]
            risk = "safe"
            tasks = [{ path = '\A\On' }, { path = '\A\Off' }, { path = '\A\Missing' }]
        "#,
        );
        let mut sys = MemSystem::new();
        sys.tasks.insert("\\a\\on".into(), true);
        sys.tasks.insert("\\a\\off".into(), false);
        let mut e = Engine::new(sys, MemStore::default());
        assert_eq!(
            e.status(&t).unwrap(),
            Status::Partial {
                matching: 1,
                total: 2
            }
        );
        e.apply(&t).unwrap();
        assert_eq!(e.status(&t).unwrap(), Status::Applied);
        e.revert(&t).unwrap();
        // The one the user had turned off stays off.
        assert!(e.sys.tasks["\\a\\on"]);
        assert!(!e.sys.tasks["\\a\\off"]);
    }

    #[test]
    fn binary_values_round_trip() {
        let t = tweak(
            r#"
            id = "fx"
            title = "t"
            description = "d"
            category = ["Appearance"]
            risk = "safe"
            [[registry]]
            path = 'HKCU\Control Panel\Desktop'
            name = "UserPreferencesMask"
            value = { binary = [144, 18, 3, 128, 16, 0, 0, 0] }
            revert = { binary = [158, 30, 7, 128, 18, 0, 0, 0] }
        "#,
        );
        let mut e = Engine::new(MemSystem::new(), MemStore::default());
        e.apply(&t).unwrap();
        assert_eq!(e.status(&t).unwrap(), Status::Applied);
    }
}
