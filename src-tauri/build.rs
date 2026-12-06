fn main() {
    link_clang_runtime();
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

/// whisper.cpp's Metal code uses `@available` checks, which call
/// `__isPlatformVersionAtLeast` from Clang's runtime. Rust links with
/// -nodefaultlibs, so add that runtime explicitly on macOS.
fn link_clang_runtime() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let Ok(out) = std::process::Command::new("clang")
        .arg("--print-runtime-dir")
        .output()
    else {
        return;
    };
    let dir = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if std::path::Path::new(&dir)
        .join("libclang_rt.osx.a")
        .exists()
    {
        println!("cargo:rustc-link-search=native={dir}");
        println!("cargo:rustc-link-lib=static=clang_rt.osx");
    }
}
