fn main() {
    let manifest = tauri_build::AppManifest::new().commands(&["probe_status", "probe_channel"]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))
        .expect("generate the Batch 79 probe's Tauri context");
}
