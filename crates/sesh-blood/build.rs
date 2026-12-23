use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=SESH_BLOOD_LIB_DIR");
    println!("cargo:rerun-if-env-changed=SESH_BLOOD_BIN");

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let blood_dir = manifest_dir.join("../../blood");

    for rel in [
        "sesh_ffi/ffi.blood",
        "sesh_themes/themes.blood",
        "sesh_themes/bundled.blood",
        "sesh_sso/credentials.blood",
        "sesh_sso/sso.blood",
        "sesh_updater/updater.blood",
        "sesh_storage/types_and_io.blood",
        "sesh_storage/store.blood",
        "sesh_storage/appearance.blood",
        "sesh_core/live_https.blood",
        "sesh_core/workflow.blood",
    ] {
        println!("cargo:rerun-if-changed={}", blood_dir.join(rel).display());
    }

    if let Ok(dir) = env::var("SESH_BLOOD_LIB_DIR") {
        let path = PathBuf::from(&dir).join("libsesh_blood.a");
        if path.is_file() {
            println!("cargo:rustc-link-search=native={dir}");
            println!("cargo:rustc-link-lib=static=sesh_blood");
            return;
        }
    }

    let prebuilt_dir = blood_dir.join("target");
    if prebuilt_dir.join("libsesh_blood.a").is_file() {
        println!("cargo:rustc-link-search=native={}", prebuilt_dir.display());
        println!("cargo:rustc-link-lib=static=sesh_blood");
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let out_lib = out_dir.join("libsesh_blood.a");
    let blood_bin = env::var("SESH_BLOOD_BIN").unwrap_or_else(|_| "blood".to_owned());
    let status = Command::new(&blood_bin)
        .current_dir(&blood_dir)
        .args([
            "build",
            "sesh_ffi",
            "--release",
            "--opt",
            "3",
            "--lto",
            "thin",
            "--emit",
            "staticlib",
            "-o",
        ])
        .arg(&out_lib)
        .status()
        .unwrap_or_else(|err| {
            panic!(
                "Failed to build libsesh_blood.a via `{blood_bin}` (set SESH_BLOOD_LIB_DIR or SESH_BLOOD_BIN): {err}"
            )
        });
    assert!(status.success(), "blood build sesh_ffi failed");

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=sesh_blood");
}
