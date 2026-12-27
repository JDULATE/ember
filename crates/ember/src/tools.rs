//! The Cleaner, DNS and System pages.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use ember_core::backup::default_dir;
use ember_core::cleaner::{self, Report, Target, human};
use ember_core::{dns, sysinfo};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::{AppWindow, CleanItem, DnsItem, InfoItem};

struct Tools {
    targets: Vec<Target>,
    reports: Vec<Option<Report>>,
    clean: Rc<VecModel<CleanItem>>,
    dns: Rc<VecModel<DnsItem>>,
    scanned_once: bool,
}

thread_local! {
    static TOOLS: RefCell<Option<Tools>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Tools) -> R) -> Option<R> {
    TOOLS.with(|t| t.borrow_mut().as_mut().map(f))
}

fn update_total(ui: &AppWindow, tools: &Tools) {
    let total: u64 = tools
        .reports
        .iter()
        .zip(tools.clean.iter())
        .filter(|(_, item)| item.selected)
        .filter_map(|(r, _)| r.map(|r| r.bytes))
        .sum();
    let pending = tools.reports.iter().any(Option::is_none);
    ui.set_clean_total(if pending {
        "analizando…".into()
    } else {
        human(total).into()
    });
}

/// Measures every target in parallel; each row updates as soon as it is done.
fn scan(ui: &AppWindow) {
    let Some(targets) = with(|t| {
        t.scanned_once = true;
        for i in 0..t.targets.len() {
            t.reports[i] = None;
            let mut row = t.clean.row_data(i).unwrap();
            row.scanning = true;
            t.clean.set_row_data(i, row);
        }
        t.targets.clone()
    }) else {
        return;
    };
    ui.set_clean_total("analizando…".into());
    for (i, target) in targets.into_iter().enumerate() {
        let weak = ui.as_weak();
        thread::spawn(move || {
            let r = cleaner::measure(&target);
            let _ = weak.upgrade_in_event_loop(move |ui| {
                with(|t| {
                    t.reports[i] = Some(r);
                    let mut row = t.clean.row_data(i).unwrap();
                    row.scanning = false;
                    row.size_text = human(r.bytes).into();
                    row.files = r.files as i32;
                    t.clean.set_row_data(i, row);
                    update_total(&ui, t);
                });
            });
        });
    }
}

fn run_clean(ui: &AppWindow) {
    let Some(selected) = with(|t| {
        t.targets
            .iter()
            .zip(t.clean.iter())
            .filter(|(_, item)| item.selected)
            .map(|(target, _)| target.clone())
            .collect::<Vec<_>>()
    }) else {
        return;
    };
    if selected.is_empty() {
        ui.set_message("Marca al menos una categoría para limpiar.".into());
        return;
    }
    ui.set_clean_busy(true);
    let weak = ui.as_weak();
    thread::spawn(move || {
        let mut total = Report::default();
        for t in &selected {
            let r = cleaner::clean(t);
            total.bytes += r.bytes;
            total.files += r.files;
            total.skipped += r.skipped;
        }
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_clean_busy(false);
            let mut m = format!("Liberados {} ({} archivos).", human(total.bytes), total.files);
            if total.skipped > 0 {
                m.push_str(&format!(
                    " {} se dejaron porque estaban en uso, protegidos o eran recientes.",
                    total.skipped
                ));
            }
            ui.set_message(m.into());
            scan(&ui);
        });
    });
}

fn dns_rows(adapters: &[dns::Adapter]) -> Vec<DnsItem> {
    let current = adapters
        .iter()
        .find_map(|a| dns::identify(&a.servers))
        .map(|p| p.id);
    dns::PROVIDERS
        .iter()
        .map(|p| DnsItem {
            id: p.id.into(),
            name: p.name.into(),
            note: p.note.into(),
            servers: format!("{} · {}", p.v4.join(", "), p.v6[0]).into(),
            latency_text: "—".into(),
            fastest: false,
            current: current == Some(p.id),
        })
        .collect()
}

fn adapters_text(adapters: &[dns::Adapter]) -> String {
    if adapters.is_empty() {
        return "No hay adaptadores de red conectados.".into();
    }
    adapters
        .iter()
        .map(|a| {
            let servers: Vec<String> = a.servers.iter().take(2).map(|s| s.to_string()).collect();
            let mode = if a.manual { "manual" } else { "automático" };
            format!("{}: {} ({mode})", a.name, servers.join(", "))
        })
        .collect::<Vec<_>>()
        .join("   ·   ")
}

fn refresh_dns(ui: &AppWindow) {
    match dns::adapters() {
        Ok(adapters) => {
            ui.set_dns_adapters(adapters_text(&adapters).into());
            ui.set_dns_auto_current(adapters.iter().all(|a| !a.manual));
            ui.set_dns_has_backup(dns::load_backup(&default_dir()).is_some());
            with(|t| {
                let latencies: Vec<_> = t.dns.iter().map(|d| (d.latency_text, d.fastest)).collect();
                let rows = dns_rows(&adapters);
                t.dns.set_vec(rows);
                // Keep measured latencies across refreshes.
                for (i, (lat, fastest)) in latencies.into_iter().enumerate() {
                    if let Some(mut row) = t.dns.row_data(i) {
                        row.latency_text = lat;
                        row.fastest = fastest;
                        t.dns.set_row_data(i, row);
                    }
                }
            });
        }
        Err(e) => ui.set_dns_adapters(format!("No se pudieron leer los adaptadores: {e}").into()),
    }
}

fn bench(ui: &AppWindow) {
    ui.set_dns_busy(true);
    let weak = ui.as_weak();
    thread::spawn(move || {
        let results = dns::benchmark(Duration::from_millis(1500));
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_dns_busy(false);
            let best = results.iter().filter_map(|(_, t)| *t).min();
            with(|t| {
                for i in 0..t.dns.row_count() {
                    let mut row = t.dns.row_data(i).unwrap();
                    let r = results
                        .iter()
                        .find(|(id, _)| *id == row.id.as_str())
                        .and_then(|(_, t)| *t);
                    row.latency_text = match r {
                        Some(d) => format!("{:.0} ms", d.as_secs_f64() * 1000.0).into(),
                        None => "sin respuesta".into(),
                    };
                    row.fastest = r.is_some() && r == best;
                    t.dns.set_row_data(i, row);
                }
            });
            if let Some(p) = results
                .iter()
                .filter(|(_, t)| t.is_some() && *t == best)
                .find_map(|(id, _)| dns::provider(id))
            {
                ui.set_message(format!("{} es el que responde más rápido desde tu conexión.", p.name).into());
            }
        });
    });
}

/// `id` is a provider, "auto" for DHCP, or "restore" for the setup before Ember.
fn use_dns(ui: &AppWindow, id: String) {
    ui.set_dns_busy(true);
    let weak = ui.as_weak();
    thread::spawn(move || {
        let result = (|| -> Result<String, String> {
            let adapters = dns::adapters().map_err(|e| e.to_string())?;
            let dir = default_dir();
            if id == "restore" {
                let b = dns::load_backup(&dir).ok_or("No hay una configuración anterior guardada.")?;
                for a in &b.adapters {
                    dns::restore(a).map_err(|e| format!("{}: {e}", a.name))?;
                }
                dns::remove_backup(&dir).map_err(|e| e.to_string())?;
                dns::flush_cache();
                return Ok("Se restauró el DNS que tenías antes.".into());
            }
            dns::save_backup_once(&dir, &adapters).map_err(|e| e.to_string())?;
            let provider = if id == "auto" { None } else { dns::provider(&id) };
            for a in &adapters {
                dns::set_servers(&a.guid, provider).map_err(|e| format!("{}: {e}", a.name))?;
            }
            dns::flush_cache();
            Ok(match provider {
                Some(p) => format!("DNS cambiado a {} y caché vaciada.", p.name),
                None => "DNS en automático (DHCP).".into(),
            })
        })();
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_dns_busy(false);
            ui.set_message(
                result
                    .unwrap_or_else(|e| format!("Error al cambiar el DNS: {e}"))
                    .into(),
            );
            refresh_dns(&ui);
        });
    });
}

fn refresh_sys(ui: &AppWindow) {
    let weak = ui.as_weak();
    thread::spawn(move || {
        let i = sysinfo::system_info();
        let mut rows = vec![
            ("Sistema", i.os.clone()),
            ("Procesador", format!("{} · {} hilos", i.cpu, i.threads)),
            (
                "Memoria",
                format!("{} libres de {}", human(i.ram_free), human(i.ram_total)),
            ),
        ];
        for g in &i.gpus {
            rows.push(("Gráfica", format!("{} · {}", g.name, human(g.vram))));
        }
        rows.push((
            "Disco",
            format!(
                "{} {} libres de {}",
                i.drive,
                human(i.disk_free),
                human(i.disk_total)
            ),
        ));
        rows.push(("Encendido", sysinfo::uptime(i.uptime_secs)));
        let rows: Vec<(String, String)> = rows.into_iter().map(|(l, v)| (l.to_string(), v)).collect();
        let _ = weak.upgrade_in_event_loop(move |ui| {
            let items: Vec<InfoItem> = rows
                .into_iter()
                .map(|(label, value)| InfoItem {
                    label: label.into(),
                    value: value.into(),
                })
                .collect();
            ui.set_sys_items(ModelRc::new(VecModel::from(items)));
        });
    });
}

/// Set once a restore point was made in this session.
static RESTORE_POINT_DONE: AtomicBool = AtomicBool::new(false);

/// Creates a restore point unless this session already made one. Called from
/// worker threads; returns a note for the message line when it failed.
pub fn ensure_restore_point() -> Option<String> {
    if RESTORE_POINT_DONE.swap(true, Ordering::SeqCst) {
        return None;
    }
    match sysinfo::create_restore_point("Ember: antes de aplicar tweaks") {
        Ok(()) => None,
        Err(e) => Some(format!("No se creó el punto de restauración ({e}).")),
    }
}

fn restore_point(ui: &AppWindow) {
    ui.set_sys_busy(true);
    ui.set_message("Creando el punto de restauración; puede tardar un minuto…".into());
    let weak = ui.as_weak();
    thread::spawn(move || {
        let result = sysinfo::create_restore_point("Ember");
        if result.is_ok() {
            RESTORE_POINT_DONE.store(true, Ordering::SeqCst);
        }
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_sys_busy(false);
            ui.set_message(
                match result {
                    Ok(()) => "Punto de restauración creado.".to_string(),
                    Err(e) => format!("No se pudo crear: {e}"),
                }
                .into(),
            );
        });
    });
}

pub fn install(ui: &AppWindow) {
    let targets = cleaner::targets();
    let clean = Rc::new(VecModel::from(
        targets
            .iter()
            .map(|t| CleanItem {
                id: t.id.into(),
                title: t.title.into(),
                description: t.description.into(),
                size_text: "—".into(),
                files: 0,
                selected: t.default_on,
                needs_admin: t.needs_admin,
                scanning: false,
            })
            .collect::<Vec<_>>(),
    ));
    let dns_model = Rc::new(VecModel::from(dns_rows(&[])));
    ui.set_clean_items(ModelRc::from(clean.clone()));
    ui.set_dns_items(ModelRc::from(dns_model.clone()));
    ui.set_clean_total("—".into());
    TOOLS.with(|t| {
        *t.borrow_mut() = Some(Tools {
            reports: vec![None; targets.len()],
            targets,
            clean,
            dns: dns_model,
            scanned_once: false,
        })
    });

    let weak = ui.as_weak();
    ui.on_page_changed(move |page| {
        let Some(ui) = weak.upgrade() else { return };
        match page {
            1 if !with(|t| t.scanned_once).unwrap_or(true) => scan(&ui),
            2 => refresh_dns(&ui),
            3 => refresh_sys(&ui),
            other => crate::extra::page_changed(&ui, other),
        }
    });

    let weak = ui.as_weak();
    ui.on_clean_scan(move || {
        if let Some(ui) = weak.upgrade() {
            scan(&ui);
        }
    });

    let weak = ui.as_weak();
    ui.on_clean_run(move || {
        if let Some(ui) = weak.upgrade() {
            run_clean(&ui);
        }
    });

    let weak = ui.as_weak();
    ui.on_clean_toggle(move |id| {
        let Some(ui) = weak.upgrade() else { return };
        with(|t| {
            if let Some(i) = t.clean.iter().position(|c| c.id == id) {
                let mut row = t.clean.row_data(i).unwrap();
                row.selected = !row.selected;
                t.clean.set_row_data(i, row);
            }
            update_total(&ui, t);
        });
    });

    let weak = ui.as_weak();
    ui.on_dns_bench(move || {
        if let Some(ui) = weak.upgrade() {
            bench(&ui);
        }
    });

    let weak = ui.as_weak();
    ui.on_dns_use(move |id| {
        if let Some(ui) = weak.upgrade() {
            use_dns(&ui, id.to_string());
        }
    });

    let weak = ui.as_weak();
    ui.on_restore_point(move || {
        if let Some(ui) = weak.upgrade() {
            restore_point(&ui);
        }
    });

    ui.on_open_restore(|| {
        // System Restore's own wizard lists the points and restores one.
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        let _ = std::process::Command::new(format!(r"{root}\System32\rstrui.exe")).spawn();
    });
}
