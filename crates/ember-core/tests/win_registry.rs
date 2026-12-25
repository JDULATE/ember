//! Runs the engine against the real registry, inside a throwaway HKCU key.
#![cfg(windows)]

use ember_core::backup::MemStore;
use ember_core::registry::{RawValue, RegPath, Registry, WinRegistry};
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
    let mut e = Engine::new(WinRegistry, MemStore::default());

    assert_eq!(e.status(&tweak).unwrap(), Status::NotApplied);
    e.apply(&tweak).unwrap();
    assert_eq!(e.status(&tweak).unwrap(), Status::Applied);
    let text = e.registry.get(&tweak.registry[1].path, "Text").unwrap().unwrap();
    assert_eq!(text, RawValue::from(&tweak.registry[1].value));

    e.revert(&tweak).unwrap();
    assert!(
        !e.registry.key_exists(&root_path).unwrap(),
        "created key left behind"
    );

    // Cleanup in case an assertion above failed halfway.
    let _ = WinRegistry.delete_key(&root_path);
}
