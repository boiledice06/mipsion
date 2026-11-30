#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(feature = "batch79-probe")]
mod probe;

fn main() {
    let builder = tauri::Builder::default();
    #[cfg(feature = "batch79-probe")]
    let builder = probe::register(builder);

    #[cfg(feature = "batch79-probe")]
    builder
        .run(tauri::generate_context!())
        .expect("launch the isolated probe");
    #[cfg(not(feature = "batch79-probe"))]
    {
        use mipsion_studio_probe::ipc::native;
        let (builder, backend) =
            native::register(builder).expect("start the bounded Studio backend");
        let events = backend.clone();
        let exit_code = builder
            .build(tauri::generate_context!())
            .expect("build Studio")
            .run_return(move |app, event| native::event(&events, app, event));
        backend.join();
        drop(backend);
        std::process::exit(exit_code);
    }
}
