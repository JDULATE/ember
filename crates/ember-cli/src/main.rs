//! `ember-cli list | status <id> | apply <id> | revert <id>`

use std::process::ExitCode;

use ember_core::{Status, Tweak, catalog, system};

const USAGE: &str = "uso: ember-cli list | status <id> | apply <id> | revert <id>";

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
            for t in &tweaks {
                let st = engine.status(t).map_err(|e| e.to_string())?;
                println!(
                    "{:<36} {:<8} {}",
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
            if out.restart_explorer {
                system::restart_explorer();
            }
            println!(
                "{}: {}",
                t.title,
                if cmd == "apply" { "aplicado" } else { "revertido" }
            );
            for w in &out.warnings {
                eprintln!("aviso: {w}");
            }
            if out.reboot_required {
                println!("Reinicia el PC para que el cambio surta efecto.");
            }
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
