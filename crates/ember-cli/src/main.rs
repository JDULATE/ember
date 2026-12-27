//! `ember-cli list | status <id> | apply <id> | revert <id>`

use std::process::ExitCode;

use std::time::Duration;

use ember_core::cleaner::{self, human};
use ember_core::{Status, Tweak, catalog, dns, system};

const USAGE: &str = "uso: ember-cli list | status <id> | apply <id> | revert <id>
       ember-cli clean [scan | <objetivo>...]
       ember-cli dns [list | bench | set <proveedor|auto>]
       ember-cli revert-all
       ember-cli profile [list | apply <nombre|archivo> | export <archivo>]
       ember-cli startup [list | enable <n> | disable <n>]
       ember-cli install [list | <id>...]
       ember-cli info | restore-point";

type SysEngine = ember_core::Engine<ember_core::registry::WinSystem, ember_core::FileStore>;

/// Applies or reverts one tweak and prints the result. Returns whether it
/// asked for a reboot.
fn change(engine: &mut SysEngine, t: &Tweak, apply: bool) -> Result<bool, String> {
    if t.needs_admin() && !system::is_elevated() {
        return Err(format!(
            "{}: necesita permisos de administrador; abre la terminal como administrador",
            t.id
        ));
    }
    let out = if apply { engine.apply(t) } else { engine.revert(t) }.map_err(|e| format!("{}: {e}", t.id))?;
    if out.restart_explorer && !system::restart_explorer() {
        eprintln!("aviso: Explorer no volvió a arrancar; ábrelo con Ctrl+Mayús+Esc > Ejecutar > explorer");
    }
    println!("{}: {}", t.title, if apply { "aplicado" } else { "revertido" });
    for w in out.warnings.iter().take(5) {
        eprintln!("aviso: {w}");
    }
    if out.warnings.len() > 5 {
        eprintln!("aviso: y {} más", out.warnings.len() - 5);
    }
    Ok(out.reboot_required)
}

/// Runs `change` over several tweaks, going on after a failure.
fn change_all(engine: &mut SysEngine, list: &[&Tweak], apply: bool) -> Result<(), String> {
    let mut reboot = false;
    let mut failed = 0;
    for t in list {
        match change(engine, t, apply) {
            Ok(r) => reboot |= r,
            Err(e) => {
                eprintln!("error: {e}");
                failed += 1;
            }
        }
    }
    if reboot {
        println!("Reinicia el PC para que los cambios surtan efecto.");
    }
    if failed > 0 {
        return Err(format!("{failed} de {} no se pudieron cambiar", list.len()));
    }
    Ok(())
}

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
            if change(&mut engine, t, cmd == "apply")? {
                println!("Reinicia el PC para que el cambio surta efecto.");
            }
            Ok(())
        }
        [cmd] if cmd == "revert-all" => {
            let mut with_backup = Vec::new();
            for t in &tweaks {
                if engine.has_backup(t).map_err(|e| e.to_string())? {
                    with_backup.push(t);
                }
            }
            if with_backup.is_empty() {
                println!("No hay nada que revertir: Ember no tiene cambios guardados.");
                return Ok(());
            }
            // Newest first would be ideal; reverse catalog order is close enough
            // and undoes app removals after the settings that depend on them.
            with_backup.reverse();
            change_all(&mut engine, &with_backup, false)
        }
        [cmd, rest @ ..] if cmd == "profile" => run_profile(&mut engine, &tweaks, rest),
        [cmd, rest @ ..] if cmd == "startup" => run_startup(rest),
        [cmd, rest @ ..] if cmd == "install" => run_install(rest),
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

fn run_profile(engine: &mut SysEngine, tweaks: &[Tweak], args: &[String]) -> Result<(), String> {
    use ember_core::profiles;
    match args {
        [] => run_profile(engine, tweaks, &["list".to_string()]),
        [c] if c == "list" => {
            for p in profiles::builtin() {
                println!("{:<11} {}", p.name, p.description);
            }
            Ok(())
        }
        [c, which] if c == "apply" => {
            // "minimo" finds "Mínimo".
            let fold = |s: &str| {
                s.to_lowercase()
                    .replace('á', "a")
                    .replace('é', "e")
                    .replace('í', "i")
                    .replace('ó', "o")
                    .replace('ú', "u")
            };
            let profile = match profiles::builtin()
                .into_iter()
                .find(|p| fold(&p.name) == fold(which))
            {
                Some(p) => p,
                None => {
                    let src = std::fs::read_to_string(which)
                        .map_err(|e| format!("{which}: no es un perfil de Ember ni un archivo ({e})"))?;
                    profiles::from_json(&src).map_err(|e| e.to_string())?
                }
            };
            let (list, missing) = profiles::resolve(&profile, tweaks);
            for id in &missing {
                eprintln!("aviso: esta versión de Ember no tiene el tweak {id}");
            }
            let mut pending = Vec::new();
            for t in list {
                if profiles::applies_here(t)
                    && engine.status(t).map_err(|e| e.to_string())? != Status::Applied
                {
                    pending.push(t);
                }
            }
            println!("Perfil {}: {} tweaks por aplicar", profile.name, pending.len());
            change_all(engine, &pending, true)
        }
        [c, path] if c == "export" => {
            let mut ids = Vec::new();
            for t in tweaks {
                if engine.status(t).map_err(|e| e.to_string())? == Status::Applied
                    && engine.has_backup(t).map_err(|e| e.to_string())?
                {
                    ids.push(t.id.clone());
                }
            }
            let p = profiles::Profile {
                name: "Mi perfil".into(),
                description: String::new(),
                tweaks: ids,
            };
            std::fs::write(path, profiles::to_json(&p)).map_err(|e| format!("{path}: {e}"))?;
            println!("Guardados {} tweaks en {path}", p.tweaks.len());
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

fn run_startup(args: &[String]) -> Result<(), String> {
    use ember_core::startup;
    let mut reg = ember_core::registry::WinSystem;
    let entries = startup::list(&reg, &startup::folders()).map_err(|e| e.to_string())?;
    match args {
        [] => run_startup(&["list".to_string()]),
        [c] if c == "list" => {
            let width = entries.iter().map(|e| e.display_name().len()).max().unwrap_or(0);
            for e in &entries {
                println!(
                    "{:<width$}  {:<11} {:<15} {}",
                    e.display_name(),
                    if e.enabled { "activado" } else { "desactivado" },
                    format!(
                        "{}{}",
                        e.source.label(),
                        if e.all_users() { " (todos)" } else { "" }
                    ),
                    e.command
                );
            }
            Ok(())
        }
        [c, name] if c == "enable" || c == "disable" => {
            let e = entries
                .iter()
                .find(|e| e.display_name().eq_ignore_ascii_case(name) || e.name.eq_ignore_ascii_case(name))
                .ok_or_else(|| format!("no hay ningún programa de inicio llamado {name:?}"))?;
            if e.all_users() && !system::is_elevated() {
                return Err("es de todos los usuarios: abre la terminal como administrador".into());
            }
            startup::set_enabled(&mut reg, e, c == "enable").map_err(|e| e.to_string())?;
            println!(
                "{}: {}",
                e.display_name(),
                if c == "enable" { "activado" } else { "desactivado" }
            );
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

fn run_install(args: &[String]) -> Result<(), String> {
    use ember_core::installer::{self, PROGRAMS};
    if args.is_empty() || args == ["list"] {
        let mut group = "";
        for p in PROGRAMS {
            if p.group != group {
                group = p.group;
                println!("{group}");
            }
            println!("  {:<20} {}", p.name, p.id);
        }
        return Ok(());
    }
    let mut failed = 0;
    for id in args {
        let Some(p) = PROGRAMS
            .iter()
            .find(|p| p.id.eq_ignore_ascii_case(id) || p.name.eq_ignore_ascii_case(id))
        else {
            eprintln!("error: {id} no está en la lista; mira `ember-cli install list`");
            failed += 1;
            continue;
        };
        println!("Instalando {}…", p.name);
        match installer::install(p) {
            Ok(()) => println!("{}: instalado", p.name),
            Err(e) => {
                eprintln!("error: {e}");
                failed += 1;
            }
        }
    }
    if failed > 0 {
        return Err(format!("{failed} no se pudieron instalar"));
    }
    Ok(())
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
