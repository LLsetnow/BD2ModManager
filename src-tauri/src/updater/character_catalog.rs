fn character_catalog_version(value: &serde_json::Value) -> Option<semver::Version> {
    value.get("characters")?.as_array()?;
    value.get("dating")?.as_object()?;
    semver::Version::parse(value.get("version")?.as_str()?).ok()
}

// Prefer a newer valid catalog over an older installed/legacy cache. On equal
// versions preserve the original priority: verified installed > legacy > bundled.
pub(super) fn select_character_catalog<'a>(sources: impl IntoIterator<Item = &'a [u8]>) -> Option<serde_json::Value> {
    let mut best: Option<(semver::Version, serde_json::Value)> = None;
    for bytes in sources {
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes) else { continue; };
        let Some(version) = character_catalog_version(&value) else { continue; };
        if best.as_ref().map_or(true, |(current, _)| version > *current) {
            best = Some((version, value));
        }
    }
    best.map(|(_, value)| value)
}

#[cfg(test)]
mod tests {
    use super::select_character_catalog;
    const BUNDLED_CHARACTERS: &str = include_str!("../../data/characters.json");

    fn fixture(version: &str, name: &str) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "version": version, "characters": [{"id": name}], "dating": {}
        })).unwrap()
    }

    #[test]
    fn stale_cache_cannot_hide_bundled_costumes() {
        let installed = fixture("0.0.36", "installed");
        let legacy = fixture("0.0.35", "legacy");
        let value = select_character_catalog([
            installed.as_slice(), legacy.as_slice(), BUNDLED_CHARACTERS.as_bytes()
        ]).unwrap();
        assert_eq!(value["version"], "0.0.37");
        for id in ["003393", "060707"] {
            assert!(value["characters"].as_array().unwrap().iter().any(|row| row["costume_id"] == id));
        }
    }

    #[test]
    fn latest_catalog_wins_and_verified_source_wins_ties() {
        let installed = fixture("0.0.100", "installed");
        let legacy = fixture("0.0.100", "legacy");
        let bundled = fixture("0.0.99", "bundle");
        let value = select_character_catalog([
            installed.as_slice(), legacy.as_slice(), bundled.as_slice()
        ]).unwrap();
        assert_eq!(value["characters"][0]["id"], "installed");
        let newer = fixture("0.1.0", "legacy-newer");
        let value = select_character_catalog([
            installed.as_slice(), newer.as_slice(), bundled.as_slice()
        ]).unwrap();
        assert_eq!(value["characters"][0]["id"], "legacy-newer");
    }

    #[test]
    fn malformed_catalogs_do_not_replace_valid_fallback() {
        let invalid_version = fixture("not-a-version", "bad");
        let fallback = fixture("0.0.37", "bundle");
        let missing_dating = br#"{"version":"9.0.0","characters":[]}"#;
        let value = select_character_catalog([
            b"broken".as_slice(), invalid_version.as_slice(), missing_dating.as_slice(), fallback.as_slice()
        ]).unwrap();
        assert_eq!(value["version"], "0.0.37");
    }
}
