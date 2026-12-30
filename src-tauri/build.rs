fn main() {
    println!("cargo:rerun-if-env-changed=BD2_PLUGIN_ROOT");
    // Resolve relative overrides from the same Manager root as the Vite page generator.
    let manager = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let root = manager.join(std::env::var_os("BD2_PLUGIN_ROOT")
        .filter(|path| !path.is_empty())
        .unwrap_or_else(|| "../BrownDustPlugin/plugins".into()));
    let skins = root.join("BD2CostumeSkins/data/costume-skins-default.json")
        .canonicalize().expect("Missing BrownDustPlugin checkout");
    println!("cargo:rerun-if-changed={}", skins.display());
    println!("cargo:rustc-env=SKIN_DEFAULTS={}", skins.display());
    tauri_build::build()
}
