fn main() {
    // Lets the media module find the dev copy of the ffmpeg sidecar.
    println!(
        "cargo:rustc-env=TARGET_TRIPLE={}",
        std::env::var("TARGET").expect("cargo sets TARGET")
    );
    // Declare app commands so each window must be granted them explicitly
    // in capabilities/*.json (deny by default).
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "native_glass",
            "set_ring_open",
            "convert_batch",
            "compress_estimate",
            "option_key_down",
            "missing_models",
            "download_models",
            "workshop_get",
            "workshop_set",
            "open_workshop",
            "show_toast",
            "hide_toast",
            "paste_clipboard",
        ]),
    ))
    .expect("failed to run tauri-build");
}
