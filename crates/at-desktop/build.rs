fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=src/macos/native.m");
        cc::Build::new()
            .file("src/macos/native.m")
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("aigis_appkit");
        for framework in ["Cocoa", "ApplicationServices", "CoreGraphics"] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
        tauri_build::build();
        return;
    }
    println!("cargo:rerun-if-changed=icons/icon.ico");
    struct Scratch(std::path::PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(self.0.join("icon.ico"));
            let _ = std::fs::remove_dir(&self.0);
        }
    }
    let folder = std::env::temp_dir().join(format!("aigis-icon-{}", std::process::id()));
    assert!(
        folder.to_string_lossy().is_ascii(),
        "windres needs an ASCII temporary path"
    );
    std::fs::create_dir(&folder).expect("create one resource scratch directory");
    let scratch = Scratch(folder);
    let icon = scratch.0.join("icon.ico");
    std::fs::copy("icons/icon.ico", &icon).expect("stage app icon");
    let windows = tauri_build::WindowsAttributes::new().window_icon_path(icon);
    tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(windows))
        .expect("compile Tauri resources");
}
