use std::{env, path::PathBuf};

fn main() {
    if env::var_os("CARGO_FEATURE_NATIVE").is_none() {
        return;
    }
    assert_eq!(env::var("TARGET").as_deref(), Ok("x86_64-pc-windows-gnu"));
    println!("cargo:rerun-if-env-changed=AT_PQMAGIC_LIB_DIR");
    let directory = PathBuf::from(
        env::var_os("AT_PQMAGIC_LIB_DIR").expect("use scripts/verify_p1.py to stage PQMagic"),
    );
    let library = directory.join("libpqmagic_std.a");
    assert!(library.is_file(), "missing {}", library.display());
    println!("cargo:rerun-if-changed={}", library.display());
    println!("cargo:rustc-link-search=native={}", directory.display());
}
