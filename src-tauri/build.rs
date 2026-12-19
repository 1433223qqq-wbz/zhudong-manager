fn main() {
    tauri_build::build();

    // Windows: Embed Common Controls v6 manifest for test binaries
    //
    // When running `cargo test`, the generated test executables don't include
    // the standard Tauri application manifest. Without Common Controls v6,
    // `tauri::test` calls fail with STATUS_ENTRYPOINT_NOT_FOUND.
    //
    // This workaround:
    // 1. Embeds the manifest into test binaries via /MANIFEST:EMBED
    // 2. Uses /MANIFEST:NO for the main binary to avoid duplicate resources
    //    (Tauri already handles manifest embedding for the app binary)
    #[cfg(target_os = "windows")]
    {
        let manifest_path = std::path::PathBuf::from(
            std::env::var("CARGO_MANIFEST_DIR").expect("missing CARGO_MANIFEST_DIR"),
        )
        .join("common-controls.manifest");
        println!("cargo:rerun-if-changed={}", manifest_path.display());

        let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
        if target_env == "msvc" {
            let manifest_arg = format!("/MANIFESTINPUT:{}", manifest_path.display());
            println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
            println!("cargo:rustc-link-arg={}", manifest_arg);
            // Avoid duplicate manifest resources in binary builds.
            println!("cargo:rustc-link-arg-bins=/MANIFEST:NO");
        } else if target_env == "gnu" {
            let out_dir =
                std::path::PathBuf::from(std::env::var("OUT_DIR").expect("missing OUT_DIR"));
            let rc_path = out_dir.join("common-controls-manifest.rc");
            let obj_path = out_dir.join("common-controls-manifest.o");
            let escaped = manifest_path.to_string_lossy().replace('\\', "/");
            if std::fs::write(&rc_path, format!("1 24 \"{escaped}\"\n")).is_ok() {
                if let Ok(status) = std::process::Command::new("windres")
                    .args([
                        "-i",
                        &rc_path.to_string_lossy(),
                        "-o",
                        &obj_path.to_string_lossy(),
                        "-O",
                        "coff",
                    ])
                    .status()
                {
                    if status.success() {
                        println!("cargo:rustc-link-arg={}", obj_path.display());
                    }
                }
            }
        }
    }
}
