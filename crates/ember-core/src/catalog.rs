//! The tweaks shipped inside the binary.

use crate::Error;
use crate::model::Tweak;
use crate::services::StartType;

include!(concat!(env!("OUT_DIR"), "/embedded.rs"));

/// Parses one definition and checks it is usable.
pub fn parse(file_stem: &str, src: &str) -> Result<Tweak, Error> {
    let bad = |msg: String| Error::BadTweak {
        file: file_stem.to_string(),
        msg,
    };
    let t: Tweak = toml::from_str(src).map_err(|e| bad(e.to_string()))?;
    if t.id != file_stem {
        return Err(bad(format!("id {:?} does not match the file name", t.id)));
    }
    if t.is_empty() {
        return Err(bad("no operations".into()));
    }
    if let Some(op) = t
        .services
        .iter()
        .find(|op| matches!(op.startup, StartType::Boot | StartType::System))
    {
        return Err(bad(format!(
            "{}: boot and system start types are for drivers",
            op.name
        )));
    }
    if t.category.is_empty() {
        return Err(bad("no category".into()));
    }
    for op in &t.run {
        for cmd in [&op.apply, &op.revert] {
            let Some(program) = cmd.first() else {
                return Err(bad("empty run command".into()));
            };
            if !crate::run::ALLOWED
                .iter()
                .any(|a| a.eq_ignore_ascii_case(program))
            {
                return Err(bad(format!("{program}: not an allowed program")));
            }
        }
    }
    Ok(t)
}

/// Every embedded tweak, sorted by title.
pub fn builtin() -> Result<Vec<Tweak>, Error> {
    let mut tweaks = EMBEDDED
        .iter()
        .map(|(stem, src)| parse(stem, src))
        .collect::<Result<Vec<_>, _>>()?;
    tweaks.sort_by_key(|t| t.title.to_lowercase());
    Ok(tweaks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Risk;

    #[test]
    fn all_builtin_tweaks_parse() {
        let tweaks = builtin().unwrap();
        assert!(tweaks.len() >= 15, "only {} tweaks", tweaks.len());
        let mut ids: Vec<_> = tweaks.iter().map(|t| &t.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), tweaks.len(), "duplicate ids");
    }

    #[test]
    fn every_op_can_be_reverted_somehow() {
        // Without a backup, an op with neither `revert` nor `delete-key` deletes the
        // value. That is only right for values Windows does not ship with, which is
        // why we flag it here: each such case must be a deliberate policy value.
        for t in builtin().unwrap() {
            for op in &t.registry {
                let policy = op.path.subkey.to_ascii_lowercase().contains("\\policies\\");
                let ok = op.revert.is_some() || op.on_revert != crate::model::OnRevert::Value || policy;
                assert!(ok, "{}: {}\\{} has no revert value", t.id, op.path, op.name);
            }
        }
    }

    #[test]
    fn mismatched_id_is_rejected() {
        let src = r#"
            id = "a"
            title = "t"
            description = "d"
            category = ["General"]
            risk = "safe"
            [[registry]]
            path = 'HKCU\X'
            name = "Y"
            value = { dword = 1 }
        "#;
        assert!(parse("b", src).is_err());
        assert_eq!(parse("a", src).unwrap().risk, Risk::Safe);
    }
}
