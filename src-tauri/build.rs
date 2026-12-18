fn main() {
    println!("cargo:rerun-if-env-changed=BD2_PLUGIN_ROOT");
    let root = std::env::var_os("BD2_PLUGIN_ROOT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "../../BrownDustPlugin/plugins".into());
    let skins = root.join("BD2CostumeSkins/data/costume-skins-default.json")
        .canonicalize().expect("Missing BrownDustPlugin checkout");
    println!("cargo:rerun-if-changed={}", skins.display());
    println!("cargo:rustc-env=SKIN_DEFAULTS={}", skins.display());
    tauri_build::build()
}
