//! Profiles: named sets of tweaks applied in one go, and saved to or loaded
//! from a file to carry them to another PC.

use serde::{Deserialize, Serialize};

use crate::Error;
use crate::model::Tweak;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub tweaks: Vec<String>,
}

/// File format version, so later versions can still read old files.
const FORMAT: u32 = 1;

#[derive(Serialize, Deserialize)]
struct File {
    ember_profile: u32,
    #[serde(flatten)]
    profile: Profile,
}

fn profile(name: &str, description: &str, tweaks: &[&str]) -> Profile {
    Profile {
        name: name.into(),
        description: description.into(),
        tweaks: tweaks.iter().map(|s| s.to_string()).collect(),
    }
}

/// The profiles that come with Ember. None of them has a dangerous tweak.
pub fn builtin() -> Vec<Profile> {
    vec![
        profile(
            "Mínimo",
            "Lo que conviene a casi todos: menos telemetría y anuncios, y menús más rápidos. Nada que quite apps ni cambie cómo funciona Windows.",
            &[
                "disable-telemetry",
                "disable-start-ads",
                "disable-consumer-features",
                "disable-lockscreen-tips",
                "disable-delivery-optimization",
                "enable-end-task-right-click",
                "menu-show-delay-zero",
                "detailed-bsod",
            ],
        ),
        profile(
            "Juegos",
            "Prioridad para el juego en primer plano, menos latencia de red y de ratón y el plan de máximo rendimiento.",
            &[
                "enable-game-mode",
                "enable-hags",
                "enable-optimization-for-windowed-games",
                "gaming-multimedia-priority",
                "nvidia-max-performance",
                "nvidia-low-latency",
                "disable-mouse-acceleration",
                "disable-nagle",
                "disable-usb-selective-suspend",
                "disable-background-ms-store-apps",
                "ultimate-performance-plan",
                "disable-power-throttling",
            ],
        ),
        profile(
            "Privacidad",
            "Corta la telemetría, la ubicación, Recall, Copilot, Bing en la búsqueda y los anuncios.",
            &[
                "disable-telemetry",
                "disable-telemetry-tasks",
                "disable-location-tracking",
                "disable-consumer-features",
                "disable-start-ads",
                "disable-lockscreen-tips",
                "disable-recall",
                "disable-copilot",
                "remove-ms-bing-integration",
                "disable-wifi-sense",
                "disable-delivery-optimization",
                "disable-background-ms-store-apps",
            ],
        ),
    ]
}

/// The profile's tweaks found in `catalog`, in catalog order, and the ids it
/// names that this version of Ember does not have.
pub fn resolve<'a>(profile: &Profile, catalog: &'a [Tweak]) -> (Vec<&'a Tweak>, Vec<String>) {
    let found = catalog
        .iter()
        .filter(|t| profile.tweaks.contains(&t.id))
        .collect();
    let missing = profile
        .tweaks
        .iter()
        .filter(|id| !catalog.iter().any(|t| t.id == **id))
        .cloned()
        .collect();
    (found, missing)
}

/// False for tweaks that cannot do anything on this PC, such as the NVIDIA
/// settings without an NVIDIA card. Profiles leave them out.
pub fn applies_here(t: &Tweak) -> bool {
    t.action.and_then(|a| a.nvidia_setting()).is_none() || crate::nvidia::available()
}

pub fn to_json(profile: &Profile) -> String {
    serde_json::to_string_pretty(&File {
        ember_profile: FORMAT,
        profile: profile.clone(),
    })
    .expect("a profile always serializes")
}

pub fn from_json(src: &str) -> Result<Profile, Error> {
    let bad = |msg: String| Error::Profile(msg);
    let file: File = serde_json::from_str(src).map_err(|e| bad(e.to_string()))?;
    if file.ember_profile > FORMAT {
        return Err(bad(format!(
            "es de una versión de Ember más nueva (formato {})",
            file.ember_profile
        )));
    }
    Ok(file.profile)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_profiles_name_real_safe_tweaks() {
        let catalog = crate::catalog::builtin().unwrap();
        for p in builtin() {
            let (found, missing) = resolve(&p, &catalog);
            assert!(missing.is_empty(), "{}: {missing:?}", p.name);
            assert_eq!(found.len(), p.tweaks.len());
            assert!(
                found.iter().all(|t| t.risk != crate::model::Risk::Danger),
                "{} has a dangerous tweak",
                p.name
            );
        }
    }

    #[test]
    fn files_round_trip_and_report_unknown_ids() {
        let p = profile("Mío", "", &["disable-telemetry", "from-the-future"]);
        let back = from_json(&to_json(&p)).unwrap();
        assert_eq!(back, p);
        let catalog = crate::catalog::builtin().unwrap();
        let (found, missing) = resolve(&back, &catalog);
        assert_eq!(found.len(), 1);
        assert_eq!(missing, ["from-the-future"]);
        assert!(from_json(r#"{"ember_profile": 99, "name": "x", "tweaks": []}"#).is_err());
        assert!(from_json("not json").is_err());
    }
}
