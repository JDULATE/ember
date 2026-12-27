use embed_manifest::manifest::{DpiAwareness, ExecutionLevel};
use embed_manifest::{embed_manifest, new_manifest};

fn main() {
    slint_build::compile_with_config(
        "ui/app.slint",
        slint_build::CompilerConfiguration::new().with_style("fluent-dark".into()),
    )
    .expect("compile ui/app.slint");

    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        // Release builds ask for elevation on start, since many tweaks write to HKLM.
        // Debug builds run as the invoking user so `cargo run` works from any terminal.
        let level = if std::env::var("PROFILE").as_deref() == Ok("release") {
            ExecutionLevel::RequireAdministrator
        } else {
            ExecutionLevel::AsInvoker
        };
        // Icon and version info, with the crate version passed in as macros.
        let v = std::env::var("CARGO_PKG_VERSION").unwrap();
        let parts: Vec<&str> = v.split(['.', '-']).take(3).collect();
        let comma = format!("{},{},{},0", parts[0], parts[1], parts[2]);
        embed_resource::compile(
            "ember.rc",
            [
                format!("EMBER_VERSION=\"{v}\""),
                format!("EMBER_VERSION_COMMA={comma}"),
            ],
        )
        .manifest_required()
        .expect("compile ember.rc");
        println!("cargo:rerun-if-changed=ember.rc");
        println!("cargo:rerun-if-changed=ui/icon.ico");

        embed_manifest(
            new_manifest("Ember")
                .requested_execution_level(level)
                .dpi_awareness(DpiAwareness::PerMonitorV2),
        )
        .expect("embed manifest");
    }
    println!("cargo:rerun-if-changed=build.rs");
}
