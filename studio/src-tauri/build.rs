fn main() {
    // Generate deterministic permission definitions on a fresh checkout.
    // Runtime handlers and selected capabilities remain strictly separate;
    // dormant definitions do not grant access or register a command.
    let commands: &[&str] = &[
        "studio_connect",
        "studio_call",
        "studio_priority",
        "studio_ack",
        "probe_status",
        "probe_channel",
    ];
    let manifest = tauri_build::AppManifest::new().commands(commands);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))
        .expect("generate the MIPSion Studio Tauri context");
}
