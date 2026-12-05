fn main() {
    // Declare app commands so each window must be granted them explicitly
    // in capabilities/*.json (deny by default).
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "native_glass",
            "set_ring_open",
            "convert_batch",
        ]),
    ))
    .expect("failed to run tauri-build");
}
