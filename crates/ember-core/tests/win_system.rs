//! Runs the engine against the real registry, inside a throwaway HKCU key.
#![cfg(windows)]

use ember_core::backup::MemStore;
use ember_core::registry::{RawValue, RegPath, Registry, WinSystem};
use ember_core::{Engine, Status, Tweak};

#[test]
fn apply_and_revert_on_the_real_registry() {
    let root = format!("HKCU\\Software\\EmberTest-{}", std::process::id());
    let src = format!(
        r#"
        id = "test"
        title = "t"
        description = "d"
        category = ["General"]
        risk = "safe"
        [[registry]]
        path = '{root}\Inner'
        name = "Number"
        value = {{ dword = 7 }}
        [[registry]]
        path = '{root}\Inner'
        name = "Text"
        value = {{ string = "ñandú" }}
        "#
    );
    let tweak: Tweak = toml::from_str(&src).unwrap();
    let root_path: RegPath = root.parse().unwrap();
    let mut e = Engine::new(WinSystem, MemStore::default());

    assert_eq!(e.status(&tweak).unwrap(), Status::NotApplied);
    e.apply(&tweak).unwrap();
    assert_eq!(e.status(&tweak).unwrap(), Status::Applied);
    let text = e.sys.get(&tweak.registry[1].path, "Text").unwrap().unwrap();
    assert_eq!(text, RawValue::from(&tweak.registry[1].value));

    e.revert(&tweak).unwrap();
    assert!(!e.sys.key_exists(&root_path).unwrap(), "created key left behind");

    // Cleanup in case an assertion above failed halfway.
    let _ = WinSystem.delete_key(&root_path);
}

/// Read-only: lists services and reads a start type through the SCM.
#[test]
fn reads_real_services() {
    use ember_core::services::Services;
    let names = WinSystem.service_names().unwrap();
    assert!(names.len() > 50, "only {} services", names.len());
    assert!(names.iter().any(|n| n.eq_ignore_ascii_case("EventLog")));
    assert!(WinSystem.start_type("EventLog").unwrap().is_some());
    assert_eq!(WinSystem.start_type("EmberNoSuchService").unwrap(), None);
}

/// Read-only: the active plan is one of the listed plans.
#[test]
fn reads_real_power_plans() {
    use ember_core::power::Power;
    let active = WinSystem.active_scheme().unwrap();
    assert_eq!(active.len(), 36, "{active}");
    let schemes = WinSystem.schemes().unwrap();
    assert!(schemes.contains(&active), "{active} not in {schemes:?}");
}

#[cfg(windows)]
#[test]
fn scheduled_tasks_are_read() {
    use ember_core::tasks::Tasks;
    let sys = ember_core::registry::WinSystem;
    // Present on every Windows 10 and 11 install.
    assert!(
        sys.task_enabled(r"\Microsoft\Windows\Windows Error Reporting\QueueReporting")
            .unwrap()
            .is_some()
    );
    assert_eq!(
        sys.task_enabled(r"\Microsoft\Windows\EmberNoSuchTask").unwrap(),
        None
    );
    assert_eq!(sys.task_enabled(r"\NoSuchFolder\X").unwrap(), None);
}

#[cfg(windows)]
#[test]
fn nvidia_settings_are_read_when_there_is_a_card() {
    use ember_core::nvidia;
    if !nvidia::available() {
        return;
    }
    // Reading never fails on a PC with the driver; the value is the user's own.
    println!("power mode: {:?}", nvidia::global(nvidia::POWER_MODE).unwrap());
    println!("low latency: {:?}", nvidia::global(nvidia::LOW_LATENCY).unwrap());
}
