//! Startup programs, profiles, "revert everything" and the program installer.

use std::cell::RefCell;
use std::rc::Rc;
use std::thread;

use ember_core::installer::PROGRAMS;
use ember_core::profiles::{self, Profile};
use ember_core::registry::WinSystem;
use ember_core::{Risk, Status, startup, system};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::{AppWindow, Pending, ProfileItem, ProgramItem, STATE, StartupItem, State, refresh, tools};

#[derive(Default)]
struct Extra {
    startup: Vec<startup::Entry>,
    selected: Vec<bool>,
    /// Per program: 0 idle, 1 installing, 2 installed, 3 failed.
    install_state: Vec<i32>,
}

thread_local! {
    static EXTRA: RefCell<Extra> = RefCell::new(Extra {
        selected: vec![false; PROGRAMS.len()],
        install_state: vec![0; PROGRAMS.len()],
        ..Default::default()
    });
}

fn with_state(f: impl FnOnce(&Rc<RefCell<State>>)) {
    STATE.with(|cell| {
        if let Some(state) = cell.borrow().as_ref() {
            f(state);
        }
    });
}

// ---- Startup ----------------------------------------------------------------

pub fn refresh_startup(ui: &AppWindow) {
    let list = startup::list(&WinSystem, &startup::folders()).unwrap_or_default();
    let on = list.iter().filter(|e| e.enabled).count();
    ui.set_startup_summary(
        format!(
            "{on} de {} arrancan con Windows. Apagar uno no lo borra: puedes volver a encenderlo cuando quieras, como en el Administrador de tareas.",
            list.len()
        )
        .into(),
    );
    let rows: Vec<StartupItem> = list
        .iter()
        .enumerate()
        .map(|(i, e)| StartupItem {
            index: i as i32,
            name: e.display_name().into(),
            command: e.command.as_str().into(),
            source: e.source.label().into(),
            all_users: e.all_users(),
            enabled: e.enabled,
        })
        .collect();
    ui.set_startup_items(ModelRc::new(VecModel::from(rows)));
    EXTRA.with(|x| x.borrow_mut().startup = list);
}

fn toggle_startup(ui: &AppWindow, index: usize) {
    let Some(entry) = EXTRA.with(|x| x.borrow().startup.get(index).cloned()) else {
        return;
    };
    let turn_on = !entry.enabled;
    match startup::set_enabled(&mut WinSystem, &entry, turn_on) {
        Ok(()) => ui.set_message(
            format!(
                "{}: {} con Windows.",
                entry.display_name(),
                if turn_on { "arrancará" } else { "ya no arrancará" }
            )
            .into(),
        ),
        Err(e) => ui.set_message(format!("No se pudo cambiar {}: {e}", entry.display_name()).into()),
    }
    refresh_startup(ui);
}

// ---- Profiles and revert all --------------------------------------------------

pub fn refresh_profiles(ui: &AppWindow) {
    with_state(|state| {
        let st = state.borrow();
        let rows: Vec<ProfileItem> = profiles::builtin()
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let in_profile: Vec<_> = st
                    .entries
                    .iter()
                    .filter(|e| p.tweaks.contains(&e.tweak.id))
                    .collect();
                ProfileItem {
                    index: i as i32,
                    name: p.name.as_str().into(),
                    description: p.description.as_str().into(),
                    applied: in_profile.iter().filter(|e| e.status == Status::Applied).count() as i32,
                    total: in_profile.len() as i32,
                }
            })
            .collect();
        ui.set_profile_items(ModelRc::new(VecModel::from(rows)));
        let engine = ember_core::system_engine();
        let backups = st
            .entries
            .iter()
            .filter(|e| engine.has_backup(&e.tweak).unwrap_or(false))
            .count();
        ui.set_backup_count(backups as i32);
    });
}

/// The ids of a profile's tweaks that still need applying, and how many of
/// them were left out because they need administrator rights.
fn pending_of(state: &State, profile: &Profile) -> (Vec<String>, usize) {
    let elevated = system::is_elevated();
    let mut ids = Vec::new();
    let mut skipped = 0;
    for e in &state.entries {
        if profile.tweaks.contains(&e.tweak.id)
            && e.status != Status::Applied
            && profiles::applies_here(&e.tweak)
        {
            if e.tweak.needs_admin() && !elevated {
                skipped += 1;
            } else {
                ids.push(e.tweak.id.clone());
            }
        }
    }
    (ids, skipped)
}

/// Asks before applying a profile, listing what it will change.
fn ask_profile(ui: &AppWindow, state: &Rc<RefCell<State>>, profile: Profile) {
    let (ids, skipped) = pending_of(&state.borrow(), &profile);
    let catalog: Vec<_> = state.borrow().entries.iter().map(|e| e.tweak.clone()).collect();
    let (_, missing) = profiles::resolve(&profile, &catalog);
    if ids.is_empty() {
        let mut m = format!("Perfil {}: no queda nada por aplicar.", profile.name);
        if skipped > 0 {
            m.push_str(&format!(
                " {skipped} tweaks necesitan abrir Ember como administrador."
            ));
        }
        ui.set_message(m.into());
        return;
    }
    let titles: Vec<String> = {
        let st = state.borrow();
        ids.iter()
            .filter_map(|id| st.entries.iter().find(|e| e.tweak.id == *id))
            .map(|e| {
                let mark = match e.tweak.risk {
                    Risk::Safe => "",
                    Risk::Caution => " (precaución)",
                    Risk::Danger => " (peligroso)",
                };
                format!("• {}{mark}", e.tweak.title)
            })
            .collect()
    };
    let mut text = titles.join("\n");
    if skipped > 0 {
        text.push_str(&format!(
            "\n\n{skipped} más necesitan abrir Ember como administrador."
        ));
    }
    if !missing.is_empty() {
        text.push_str(&format!(
            "\n\nEsta versión de Ember no tiene {}: {}.",
            if missing.len() == 1 {
                "este tweak"
            } else {
                "estos tweaks"
            },
            missing.join(", ")
        ));
    }
    ui.set_confirm_title(format!("¿Aplicar el perfil «{}»?", profile.name).into());
    ui.set_confirm_text(text.into());
    ui.set_confirm_button("Aplicar perfil".into());
    state.borrow_mut().pending = Some(Pending::Profile(profile.name, ids));
    ui.set_confirm_open(true);
}

fn ask_revert_all(ui: &AppWindow, state: &Rc<RefCell<State>>) {
    let engine = ember_core::system_engine();
    let ids: Vec<String> = state
        .borrow()
        .entries
        .iter()
        .rev()
        .filter(|e| engine.has_backup(&e.tweak).unwrap_or(false))
        .map(|e| e.tweak.id.clone())
        .collect();
    if ids.is_empty() {
        ui.set_message("No hay nada que revertir.".into());
        return;
    }
    ui.set_confirm_title("¿Revertir todo?".into());
    ui.set_confirm_text(
        format!(
            "Ember deshará los {} tweaks que aplicó y dejará tus valores de antes. Las apps que quitó se reinstalan desde la Store, lo que puede tardar unos minutos.",
            ids.len()
        )
        .into(),
    );
    ui.set_confirm_button("Revertir todo".into());
    state.borrow_mut().pending = Some(Pending::RevertAll(ids));
    ui.set_confirm_open(true);
}

/// Applies or reverts several tweaks on a worker thread, one after another.
pub fn run_batch(ui: &AppWindow, state: &Rc<RefCell<State>>, what: String, ids: Vec<String>, apply: bool) {
    let tweaks: Vec<_> = {
        let mut st = state.borrow_mut();
        st.entries
            .iter_mut()
            .filter(|e| ids.contains(&e.tweak.id))
            .map(|e| {
                e.busy = true;
                e.tweak.clone()
            })
            .collect()
    };
    refresh(ui, &state.borrow());
    ui.set_profiles_busy(true);
    ui.set_message(format!("{what}: 0 de {}…", tweaks.len()).into());

    let weak = ui.as_weak();
    thread::spawn(move || {
        let mut engine = ember_core::system_engine();
        let mut note = None;
        if apply && tweaks.iter().any(|t| t.risk != Risk::Safe) && system::is_elevated() {
            let _ = weak.upgrade_in_event_loop(|ui| {
                ui.set_message("Creando un punto de restauración antes de los cambios…".into());
            });
            note = tools::ensure_restore_point();
        }
        let (mut done, mut errors, mut warnings) = (0, Vec::new(), 0);
        let (mut explorer, mut reboot) = (false, false);
        for (i, t) in tweaks.iter().enumerate() {
            let result = if apply { engine.apply(t) } else { engine.revert(t) };
            match result {
                Ok(out) => {
                    done += 1;
                    warnings += out.warnings.len();
                    explorer |= out.restart_explorer;
                    reboot |= out.reboot_required;
                }
                Err(e) => errors.push(format!("{}: {e}", t.title)),
            }
            let msg = format!("{what}: {} de {}…", i + 1, tweaks.len());
            let _ = weak.upgrade_in_event_loop(move |ui| ui.set_message(msg.into()));
        }
        let shell_ok = !explorer || system::restart_explorer();
        let verb = if apply { "aplicados" } else { "revertidos" };
        let mut m = format!("{what}: {done} de {} {verb}.", tweaks.len());
        if let Some(first) = errors.first() {
            m.push_str(&format!(" Fallaron {} (por ejemplo, {first}).", errors.len()));
        }
        if warnings > 0 {
            m.push_str(&format!(" {warnings} cosas sueltas no se pudieron cambiar."));
        }
        if !shell_ok {
            m.push_str(" Explorer no volvió a arrancar: ábrelo con Ctrl+Mayús+Esc > Ejecutar > explorer.");
        }
        if reboot {
            m.push_str(" Reinicia el PC para que todo surta efecto.");
        }
        if let Some(n) = note {
            m = format!("{n} {m}");
        }
        let statuses: Vec<(String, Status)> = tweaks
            .iter()
            .map(|t| (t.id.clone(), engine.status(t).unwrap_or(Status::NotApplied)))
            .collect();
        let _ = weak.upgrade_in_event_loop(move |ui| {
            with_state(|state| {
                let mut st = state.borrow_mut();
                for (id, status) in statuses {
                    if let Some(e) = st.entries.iter_mut().find(|e| e.tweak.id == id) {
                        e.busy = false;
                        e.status = status;
                    }
                }
                refresh(&ui, &st);
            });
            ui.set_profiles_busy(false);
            refresh_profiles(&ui);
            ui.set_message(m.into());
        });
    });
}

fn export(ui: &AppWindow, state: &Rc<RefCell<State>>) {
    let engine = ember_core::system_engine();
    let ids: Vec<String> = state
        .borrow()
        .entries
        .iter()
        .filter(|e| e.status == Status::Applied && engine.has_backup(&e.tweak).unwrap_or(false))
        .map(|e| e.tweak.id.clone())
        .collect();
    if ids.is_empty() {
        ui.set_message("No hay tweaks aplicados con Ember que exportar.".into());
        return;
    }
    let Some(path) = rfd::FileDialog::new()
        .set_title("Exportar perfil de Ember")
        .set_file_name("mi-perfil.ember.json")
        .add_filter("Perfil de Ember", &["json"])
        .save_file()
    else {
        return;
    };
    let profile = Profile {
        name: path
            .file_stem()
            .map(|s| s.to_string_lossy().trim_end_matches(".ember").to_string())
            .unwrap_or_else(|| "Mi perfil".into()),
        description: String::new(),
        tweaks: ids,
    };
    let n = profile.tweaks.len();
    match std::fs::write(&path, profiles::to_json(&profile)) {
        Ok(()) => ui.set_message(format!("Perfil exportado con {n} tweaks.").into()),
        Err(e) => ui.set_message(format!("No se pudo guardar el perfil: {e}").into()),
    }
}

fn import(ui: &AppWindow, state: &Rc<RefCell<State>>) {
    let Some(path) = rfd::FileDialog::new()
        .set_title("Importar perfil de Ember")
        .add_filter("Perfil de Ember", &["json"])
        .pick_file()
    else {
        return;
    };
    let loaded = std::fs::read_to_string(&path)
        .map_err(|e| e.to_string())
        .and_then(|s| profiles::from_json(&s).map_err(|e| e.to_string()));
    match loaded {
        Ok(p) => ask_profile(ui, state, p),
        Err(e) => ui.set_message(format!("Ese archivo no es un perfil de Ember: {e}").into()),
    }
}

// ---- Installer ----------------------------------------------------------------

fn refresh_programs(ui: &AppWindow) {
    EXTRA.with(|x| {
        let x = x.borrow();
        let rows: Vec<ProgramItem> = PROGRAMS
            .iter()
            .enumerate()
            .map(|(i, p)| ProgramItem {
                index: i as i32,
                name: p.name.into(),
                group: p.group.into(),
                first_in_group: i == 0 || PROGRAMS[i - 1].group != p.group,
                selected: x.selected[i],
                state: x.install_state[i],
            })
            .collect();
        ui.set_program_items(ModelRc::new(VecModel::from(rows)));
        ui.set_install_selected(x.selected.iter().filter(|s| **s).count() as i32);
    });
}

fn set_program_state(ui: &AppWindow, i: usize, state: i32) {
    EXTRA.with(|x| {
        let mut x = x.borrow_mut();
        x.install_state[i] = state;
        if state == 2 {
            x.selected[i] = false;
        }
    });
    refresh_programs(ui);
}

fn install_selected(ui: &AppWindow) {
    let chosen: Vec<usize> = EXTRA.with(|x| {
        x.borrow()
            .selected
            .iter()
            .enumerate()
            .filter(|(_, s)| **s)
            .map(|(i, _)| i)
            .collect()
    });
    if chosen.is_empty() {
        return;
    }
    ui.set_install_busy(true);
    let weak = ui.as_weak();
    thread::spawn(move || {
        let mut failed = Vec::new();
        for (n, &i) in chosen.iter().enumerate() {
            let p = PROGRAMS[i];
            let msg = format!("Instalando {} ({} de {})…", p.name, n + 1, chosen.len());
            let _ = weak.upgrade_in_event_loop(move |ui| {
                ui.set_message(msg.into());
                set_program_state(&ui, i, 1);
            });
            let ok = ember_core::installer::install(&p).is_ok();
            if !ok {
                failed.push(p.name);
            }
            let _ = weak.upgrade_in_event_loop(move |ui| set_program_state(&ui, i, if ok { 2 } else { 3 }));
        }
        let m = if failed.is_empty() {
            format!("Instalados {} programas.", chosen.len())
        } else {
            format!(
                "Instalados {} de {}. No se pudo instalar: {}.",
                chosen.len() - failed.len(),
                chosen.len(),
                failed.join(", ")
            )
        };
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_install_busy(false);
            ui.set_message(m.into());
        });
    });
}

// ---- Wiring ---------------------------------------------------------------------

/// Handles a confirmed profile or revert-all dialog, and gives back any other
/// pending work for the caller.
pub fn confirm(ui: &AppWindow, state: &Rc<RefCell<State>>, pending: Pending) -> Option<Pending> {
    match pending {
        Pending::Profile(name, ids) => {
            run_batch(ui, state, format!("Perfil {name}"), ids, true);
            None
        }
        Pending::RevertAll(ids) => {
            run_batch(ui, state, "Revertir todo".into(), ids, false);
            None
        }
        other => Some(other),
    }
}

pub fn page_changed(ui: &AppWindow, page: i32) {
    match page {
        4 => refresh_startup(ui),
        5 => refresh_profiles(ui),
        6 => refresh_programs(ui),
        _ => {}
    }
}

pub fn install(ui: &AppWindow, state: &Rc<RefCell<State>>) {
    let weak = ui.as_weak();
    ui.on_startup_toggle(move |i| {
        if let Some(ui) = weak.upgrade() {
            toggle_startup(&ui, i as usize);
        }
    });

    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_profile_apply(move |i| {
        let Some(ui) = weak.upgrade() else { return };
        if let Some(p) = profiles::builtin().into_iter().nth(i as usize) {
            ask_profile(&ui, &st, p);
        }
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_profile_export(move || {
        if let Some(ui) = weak.upgrade() {
            export(&ui, &st);
        }
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_profile_import(move || {
        if let Some(ui) = weak.upgrade() {
            import(&ui, &st);
        }
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_revert_all(move || {
        if let Some(ui) = weak.upgrade() {
            ask_revert_all(&ui, &st);
        }
    });

    let weak = ui.as_weak();
    ui.on_program_toggle(move |i| {
        let Some(ui) = weak.upgrade() else { return };
        EXTRA.with(|x| {
            if let Some(s) = x.borrow_mut().selected.get_mut(i as usize) {
                *s = !*s;
            }
        });
        refresh_programs(&ui);
    });
    let weak = ui.as_weak();
    ui.on_install_run(move || {
        if let Some(ui) = weak.upgrade() {
            install_selected(&ui);
        }
    });
}
