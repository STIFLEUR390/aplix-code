fn main() {
    // The MCP bridge plugin only exists with the `dev-tools` feature; Tauri refuses
    // a capability that names a permission from a plugin that is not compiled.
    // Generate the dev capability only when the feature is on.
    let manifest = std::path::PathBuf::from(
        std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"),
    );
    let template = manifest.join("capabilities/mcp-dev.json.template");
    let generated = manifest.join("capabilities/mcp-dev.json");
    if std::env::var_os("CARGO_FEATURE_DEV_TOOLS").is_some() {
        std::fs::copy(&template, &generated).expect("copy mcp-dev capability");
        println!("cargo:rerun-if-changed={}", template.display());
    } else {
        let _ = std::fs::remove_file(&generated);
    }
    tauri_build::build()
}
