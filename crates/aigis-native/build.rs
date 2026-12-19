use std::{env, path::PathBuf};

fn main() {
    if env::var_os("CARGO_FEATURE_NATIVE").is_none() {
        return;
    }
    let target = env::var("TARGET").unwrap();
    assert!(
        matches!(
            target.as_str(),
            "x86_64-pc-windows-gnu" | "aarch64-apple-darwin" | "x86_64-apple-darwin"
        ),
        "unsupported native target {target}"
    );
    println!("cargo:rerun-if-env-changed=AT_PQMAGIC_LIB_DIR");
    let directory = PathBuf::from(
        env::var_os("AT_PQMAGIC_LIB_DIR")
            .expect("stage the verified native libraries before building"),
    );
    if target.ends_with("-apple-darwin") {
        let sodium = directory.join("libsodium.a");
        assert!(sodium.is_file(), "missing {}", sodium.display());
        println!("cargo:rerun-if-changed={}", sodium.display());
    }
    let library = directory.join("libpqmagic_std.a");
    assert!(library.is_file(), "missing {}", library.display());
    println!("cargo:rerun-if-changed={}", library.display());
    println!("cargo:rustc-link-search=native={}", directory.display());
}
