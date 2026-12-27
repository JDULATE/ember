//! Ember's desktop app: a native Slint window over ember-core.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::cell::RefCell;
use std::rc::Rc;
use std::thread;

use ember_core::{Risk, Status, Tweak, catalog, system};
use slint::{ModelRc, SharedString, VecModel};

slint::include_modules!();

mod extra;
mod tools;

/// Sidebar entries after "Todos" and "Recomendados", with their Spanish labels.
const CATEGORIES: &[(&str, &str)] = &[
    ("General", "General"),
    ("Appearance", "Apariencia"),
    ("Performance", "Rendimiento"),
    ("Privacy", "Privacidad"),
    ("Gaming", "Juegos"),
    ("Network", "Red"),
    ("GPU", "GPU"),
    ("AI", "IA"),
    ("Apps", "Apps"),
];

fn spanish(cat: &str) -> &str {
    CATEGORIES
        .iter()
        .find(|(en, _)| *en == cat)
        .map_or(cat, |(_, es)| es)
}

struct Entry {
    tweak: Tweak,
    status: Status,
    busy: bool,
}

/// Work waiting for the user to confirm it in the dialog.
enum Pending {
    Tweak(String),
    /// A profile's name and the ids still to apply.
    Profile(String, Vec<String>),
    /// The ids to revert, in order.
    RevertAll(Vec<String>),
}

struct State {
    entries: Vec<Entry>,
    /// Sidebar labels and the filter behind each: None = all, Some("") = recommended.
    nav: Vec<(String, Option<String>)>,
    pending: Option<Pending>,
}

impl State {
    fn matches(&self, e: &Entry, nav: usize, search: &str) -> bool {
        let in_nav = match self.nav.get(nav).and_then(|(_, f)| f.as_deref()) {
            None => true,
            Some("") => e.tweak.recommended,
            Some(cat) => e.tweak.category.iter().any(|c| c == cat),
        };
        let q = search.trim().to_lowercase();
        in_nav
            && (q.is_empty()
                || e.tweak.title.to_lowercase().contains(&q)
                || e.tweak.description.to_lowercase().contains(&q)
                || e.tweak.id.contains(&q))
    }
}

thread_local! {
    /// The UI state, reachable from work queued back onto the event loop.
    static STATE: RefCell<Option<Rc<RefCell<State>>>> = const { RefCell::new(None) };
}

fn status_text(s: Status) -> String {
    match s {
        Status::Applied => "Aplicado".into(),
        Status::NotApplied => "Sin aplicar".into(),
        Status::Partial { matching, total } => format!("Parcial {matching}/{total}"),
    }
}

fn item(e: &Entry) -> TweakItem {
    let t = &e.tweak;
    TweakItem {
        id: t.id.as_str().into(),
        title: t.title.as_str().into(),
        description: t.description.as_str().into(),
        categories: t
            .category
            .iter()
            .map(|c| spanish(c))
            .collect::<Vec<_>>()
            .join(" · ")
            .into(),
        risk: match t.risk {
            Risk::Safe => 0,
            Risk::Caution => 1,
            Risk::Danger => 2,
        },
        status: match e.status {
            Status::NotApplied => 0,
            Status::Partial { .. } => 1,
            Status::Applied => 2,
        },
        status_text: status_text(e.status).into(),
        needs_admin: t.needs_admin(),
        reboot: t.reboot_required,
        recommended: t.recommended,
        busy: e.busy,
    }
}

/// Rebuilds the visible list and the counters from the current state.
fn refresh(ui: &AppWindow, state: &State) {
    let nav = ui.get_selected_category() as usize;
    let search = ui.get_search();
    let items: Vec<TweakItem> = state
        .entries
        .iter()
        .filter(|e| state.matches(e, nav, &search))
        .map(item)
        .collect();
    ui.set_tweaks(ModelRc::new(VecModel::from(items)));

    let counts: Vec<i32> = (0..state.nav.len())
        .map(|i| state.entries.iter().filter(|e| state.matches(e, i, "")).count() as i32)
        .collect();
    ui.set_category_counts(ModelRc::new(VecModel::from(counts)));
    let applied = state
        .entries
        .iter()
        .filter(|e| e.status == Status::Applied)
        .count();
    ui.set_applied_count(applied as i32);
}

/// Applies or reverts on a worker thread, then updates the window.
fn run_toggle(ui: &AppWindow, state: &Rc<RefCell<State>>, id: &str) {
    let tweak = {
        let mut st = state.borrow_mut();
        let Some(e) = st.entries.iter_mut().find(|e| e.tweak.id == id) else {
            return;
        };
        e.busy = true;
        e.tweak.clone()
    };
    refresh(ui, &state.borrow());

    let weak = ui.as_weak();
    thread::spawn(move || {
        let mut engine = ember_core::system_engine();
        let applying = engine
            .status(&tweak)
            .map(|s| s != Status::Applied)
            .unwrap_or(true);
        // A system restore point before the first risky change of the session.
        let restore_note = if applying && tweak.risk != Risk::Safe && system::is_elevated() {
            let w = weak.clone();
            let _ = w.upgrade_in_event_loop(|ui| {
                ui.set_message("Creando un punto de restauración antes del cambio…".into());
            });
            tools::ensure_restore_point()
        } else {
            None
        };
        let result = if applying {
            engine.apply(&tweak)
        } else {
            engine.revert(&tweak)
        };
        let message = match &result {
            Ok(out) => {
                let shell_ok = !out.restart_explorer || system::restart_explorer();
                let verb = if applying { "aplicado" } else { "revertido" };
                let mut m = format!("{}: {verb}.", tweak.title);
                if !shell_ok {
                    m.push_str(
                        " Explorer no volvió a arrancar: ábrelo con Ctrl+Mayús+Esc > Ejecutar > explorer.",
                    );
                }
                if !applying && out.from_backup {
                    m.push_str(" Se restauraron tus valores anteriores.");
                }
                match out.warnings.as_slice() {
                    [] => {}
                    [only] => m.push_str(&format!(" Aviso: {only}.")),
                    [first, rest @ ..] => m.push_str(&format!(
                        " {} cosas no se pudieron cambiar (por ejemplo: {first}); el resto sí.",
                        rest.len() + 1
                    )),
                }
                if out.reboot_required {
                    m.push_str(" Reinicia el PC para que surta efecto.");
                }
                m
            }
            Err(e) => format!("Error en {}: {e}", tweak.title),
        };
        let message = match restore_note {
            Some(note) => format!("{note} {message}"),
            None => message,
        };
        let status = engine.status(&tweak).unwrap_or(Status::NotApplied);
        let id = tweak.id.clone();
        let _ = weak.upgrade_in_event_loop(move |ui| {
            STATE.with(|cell| {
                if let Some(state) = cell.borrow().as_ref() {
                    let mut st = state.borrow_mut();
                    if let Some(e) = st.entries.iter_mut().find(|e| e.tweak.id == id) {
                        e.busy = false;
                        e.status = status;
                    }
                    refresh(&ui, &st);
                }
            });
            ui.set_message(message.into());
        });
    });
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let engine = ember_core::system_engine();
    // NVIDIA settings take ~200 ms to read: they are checked after the window
    // is up, and show as busy until then.
    let slow = |t: &Tweak| t.action.and_then(|a| a.nvidia_setting()).is_some();
    let entries: Vec<Entry> = catalog::builtin()?
        .into_iter()
        .map(|tweak| Entry {
            status: if slow(&tweak) {
                Status::NotApplied
            } else {
                engine.status(&tweak).unwrap_or(Status::NotApplied)
            },
            busy: slow(&tweak),
            tweak,
        })
        .collect();
    let deferred: Vec<Tweak> = entries
        .iter()
        .filter(|e| e.busy)
        .map(|e| e.tweak.clone())
        .collect();

    let mut nav = vec![
        ("Todos".to_string(), None),
        ("Recomendados".to_string(), Some(String::new())),
    ];
    for (en, es) in CATEGORIES {
        if entries.iter().any(|e| e.tweak.category.iter().any(|c| c == en)) {
            nav.push((es.to_string(), Some(en.to_string())));
        }
    }

    let ui = AppWindow::new()?;
    ui.set_elevated(system::is_elevated());
    ui.set_total_count(entries.len() as i32);
    let labels: Vec<SharedString> = nav.iter().map(|(l, _)| l.as_str().into()).collect();
    ui.set_categories(ModelRc::new(VecModel::from(labels)));

    let state = Rc::new(RefCell::new(State {
        entries,
        nav,
        pending: None,
    }));
    STATE.with(|c| *c.borrow_mut() = Some(state.clone()));
    refresh(&ui, &state.borrow());

    ui.on_filter_changed({
        let weak = ui.as_weak();
        let state = state.clone();
        move || {
            if let Some(ui) = weak.upgrade() {
                refresh(&ui, &state.borrow());
            }
        }
    });

    ui.on_toggle({
        let weak = ui.as_weak();
        let state = state.clone();
        move |id| {
            let Some(ui) = weak.upgrade() else { return };
            // Risky tweaks need a confirmation before applying; reverting never does.
            let risky = state
                .borrow()
                .entries
                .iter()
                .find(|e| e.tweak.id == id.as_str())
                .filter(|e| e.status != Status::Applied && e.tweak.risk != Risk::Safe)
                .map(|e| e.tweak.clone());
            match risky {
                Some(t) => {
                    ui.set_confirm_title(format!("¿Aplicar «{}»?", t.title).into());
                    ui.set_confirm_text(t.description.as_str().into());
                    ui.set_confirm_button("Aplicar igualmente".into());
                    state.borrow_mut().pending = Some(Pending::Tweak(t.id));
                    ui.set_confirm_open(true);
                }
                None => run_toggle(&ui, &state, &id),
            }
        }
    });

    ui.on_confirm({
        let weak = ui.as_weak();
        let state = state.clone();
        move |accepted| {
            let Some(ui) = weak.upgrade() else { return };
            ui.set_confirm_open(false);
            let pending = state.borrow_mut().pending.take();
            let Some(pending) = pending.filter(|_| accepted) else {
                return;
            };
            if let Some(Pending::Tweak(id)) = extra::confirm(&ui, &state, pending) {
                run_toggle(&ui, &state, &id);
            }
        }
    });

    tools::install(&ui);
    extra::install(&ui, &state);

    if !deferred.is_empty() {
        let weak = ui.as_weak();
        thread::spawn(move || {
            let engine = ember_core::system_engine();
            let statuses: Vec<(String, Status)> = deferred
                .iter()
                .map(|t| (t.id.clone(), engine.status(t).unwrap_or(Status::NotApplied)))
                .collect();
            let _ = weak.upgrade_in_event_loop(move |ui| {
                STATE.with(|cell| {
                    if let Some(state) = cell.borrow().as_ref() {
                        let mut st = state.borrow_mut();
                        for (id, status) in statuses {
                            if let Some(e) = st.entries.iter_mut().find(|e| e.tweak.id == id) {
                                e.busy = false;
                                e.status = status;
                            }
                        }
                        refresh(&ui, &st);
                    }
                });
            });
        });
    }

    // Debug builds only: open on a given page, for screenshots and manual checks.
    #[cfg(debug_assertions)]
    if let Some(page) = std::env::var("EMBER_START_PAGE")
        .ok()
        .and_then(|p| p.parse().ok())
    {
        ui.set_page(page);
        ui.invoke_page_changed(page);
    }

    ui.run()?;
    Ok(())
}
