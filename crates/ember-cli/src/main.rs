//! `ember-cli list | status <id> | apply <id> | revert <id>`

use std::process::ExitCode;

use std::time::Duration;

use ember_core::cleaner::{self, human};
use ember_core::{Status, Tweak, catalog, dns, system};

const USAGE: &str = "uso: ember-cli list | status <id> | apply <id> | revert <id>
       ember-cli clean [scan | <objetivo>...]
       ember-cli dns [list | bench | set <proveedor|auto>]
       ember-cli info | restore-point";

fn find<'a>(tweaks: &'a [Tweak], id: &str) -> Result<&'a Tweak, String> {
    tweaks
        .iter()
        .find(|t| t.id == id)
        .ok_or_else(|| format!("no existe el tweak {id:?}; mira `ember-cli list`"))
}

fn label(s: Status) -> String {
    match s {
        Status::Applied => "aplicado".into(),
        Status::NotApplied => "sin aplicar".into(),
        Status::Partial { matching, total } => format!("parcial ({matching}/{total})"),
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let tweaks = catalog::builtin().map_err(|e| e.to_string())?;
    let mut engine = ember_core::system_engine();
    match args {
        [cmd] if cmd == "list" => {
            let width = tweaks.iter().map(|t| t.id.len()).max().unwrap_or(0);
            for t in &tweaks {
                let st = engine.status(t).map_err(|e| e.to_string())?;
                println!(
                    "{:<width$} {:<8} {}",
                    t.id,
                    format!("{:?}", t.risk).to_lowercase(),
                    label(st)
                );
            }
            Ok(())
        }
        [cmd, id] if cmd == "status" => {
            let t = find(&tweaks, id)?;
            let st = engine.status(t).map_err(|e| e.to_string())?;
            let backup = engine.has_backup(t).map_err(|e| e.to_string())?;
            println!(
                "{}: {}{}",
                t.title,
                label(st),
                if backup { " (con copia de seguridad)" } else { "" }
            );
            Ok(())
        }
        [cmd, id] if cmd == "apply" || cmd == "revert" => {
            let t = find(&tweaks, id)?;
            if t.needs_admin() && !system::is_elevated() {
                return Err("este tweak escribe en HKLM: abre la terminal como administrador".into());
            }
            let out = if cmd == "apply" {
                engine.apply(t)
            } else {
                engine.revert(t)
            }
            .map_err(|e| e.to_string())?;
            if out.restart_explorer && !system::restart_explorer() {
                eprintln!(
                    "aviso: Explorer no volvió a arrancar; ábrelo con Ctrl+Mayús+Esc > Ejecutar > explorer"
                );
            }
            println!(
                "{}: {}",
                t.title,
                if cmd == "apply" { "aplicado" } else { "revertido" }
            );
            for w in out.warnings.iter().take(5) {
                eprintln!("aviso: {w}");
            }
            if out.warnings.len() > 5 {
                eprintln!("aviso: y {} más", out.warnings.len() - 5);
            }
            if out.reboot_required {
                println!("Reinicia el PC para que el cambio surta efecto.");
            }
            Ok(())
        }
        [cmd, rest @ ..] if cmd == "clean" => run_clean(rest),
        [cmd, rest @ ..] if cmd == "dns" => run_dns(rest),
        [cmd] if cmd == "info" => {
            let i = ember_core::sysinfo::system_info();
            println!("Sistema   {}", i.os);
            println!("CPU       {} ({} hilos)", i.cpu, i.threads);
            println!("RAM       {} libres de {}", human(i.ram_free), human(i.ram_total));
            for g in &i.gpus {
                println!("GPU       {} ({})", g.name, human(g.vram));
            }
            println!(
                "Disco {}  {} libres de {}",
                i.drive,
                human(i.disk_free),
                human(i.disk_total)
            );
            println!("Encendido {}", ember_core::sysinfo::uptime(i.uptime_secs));
            Ok(())
        }
        [cmd] if cmd == "restore-point" => {
            if !system::is_elevated() {
                return Err("crear un punto de restauración requiere permisos de administrador".into());
            }
            println!("Creando el punto de restauración (puede tardar un minuto)…");
            ember_core::sysinfo::create_restore_point("Ember").map_err(|e| e.to_string())?;
            println!("Punto de restauración creado.");
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

fn run_clean(args: &[String]) -> Result<(), String> {
    let targets = cleaner::targets();
    if args.is_empty() || args[0] == "scan" {
        let mut total = 0;
        for t in &targets {
            let r = cleaner::measure(t);
            total += r.bytes;
            println!(
                "{:<16} {:>10}  {} archivos  {}",
                t.id,
                human(r.bytes),
                r.files,
                t.title
            );
        }
        println!("{:<16} {:>10}", "total", human(total));
        return Ok(());
    }
    for id in args {
        let t = targets
            .iter()
            .find(|t| t.id == id.as_str())
            .ok_or_else(|| format!("no existe el objetivo {id:?}"))?;
        if t.needs_admin && !system::is_elevated() {
            eprintln!("{id}: requiere administrador, se limpiará solo lo accesible");
        }
        let r = cleaner::clean(t);
        println!(
            "{id}: liberados {} ({} archivos, {} omitidos)",
            human(r.bytes),
            r.files,
            r.skipped
        );
    }
    Ok(())
}

fn run_dns(args: &[String]) -> Result<(), String> {
    match args {
        [] => run_dns(&["list".to_string()]),
        [c] if c == "list" => {
            for a in dns::adapters().map_err(|e| e.to_string())? {
                let who = dns::identify(&a.servers).map_or("otro", |p| p.name);
                let mode = if a.manual { "manual" } else { "automático" };
                let servers: Vec<String> = a.servers.iter().map(|s| s.to_string()).collect();
                println!("{} [{mode}, {who}]: {}", a.name, servers.join(", "));
            }
            Ok(())
        }
        [c] if c == "bench" => {
            let mut results = dns::benchmark(Duration::from_millis(1500));
            results.sort_by_key(|(_, t)| t.unwrap_or(Duration::MAX));
            for (id, t) in results {
                let name = dns::provider(id).map_or(id, |p| p.name);
                match t {
                    Some(t) => println!("{:>6.1} ms  {name}", t.as_secs_f64() * 1000.0),
                    None => println!("   sin respuesta  {name}"),
                }
            }
            Ok(())
        }
        [c, id] if c == "set" => {
            if !system::is_elevated() {
                return Err("cambiar el DNS requiere una terminal de administrador".into());
            }
            let provider = match id.as_str() {
                "auto" => None,
                other => {
                    Some(dns::provider(other).ok_or_else(|| format!("no existe el proveedor {other:?}"))?)
                }
            };
            for a in dns::adapters().map_err(|e| e.to_string())? {
                dns::set_servers(&a.guid, provider).map_err(|e| format!("{}: {e}", a.name))?;
                println!("{}: {}", a.name, provider.map_or("automático (DHCP)", |p| p.name));
            }
            dns::flush_cache();
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
