#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(feature = "batch79-probe")]
mod probe;

fn main() {
    let builder = tauri::Builder::default();
    #[cfg(feature = "batch79-probe")]
    let builder = probe::register(builder);

    builder
        .run(tauri::generate_context!())
        .expect("launch the selected MIPSion Studio build");
}
