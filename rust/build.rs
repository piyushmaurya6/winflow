use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=winflow.rc");
    println!("cargo:rerun-if-changed=winflow.manifest");
    println!("cargo:rerun-if-changed=../assets/winflow.ico");

    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());

    // GNU windres pads RT_MANIFEST resources to 4-byte boundaries with NUL bytes,
    // which Windows SxS rejects (os error 14001) unless the XML itself is 4-byte aligned.
    let mut manifest_bytes = fs::read(manifest_dir.join("winflow.manifest"))
        .expect("Failed to read rust/winflow.manifest");
    while manifest_bytes.len() % 4 != 0 {
        manifest_bytes.push(b' ');
    }
    let aligned_manifest = out_dir.join("winflow_aligned.manifest");
    fs::write(&aligned_manifest, &manifest_bytes).expect("Failed to write aligned manifest");

    let ico_path = manifest_dir
        .join("../assets/winflow.ico")
        .to_string_lossy()
        .replace('\\', "/");
    let manifest_path = aligned_manifest.to_string_lossy().replace('\\', "/");

    let rc_template = fs::read_to_string(manifest_dir.join("winflow.rc"))
        .expect("Failed to read rust/winflow.rc");
    let generated_rc_text = rc_template
        .replace("../assets/winflow.ico", &ico_path)
        .replace("winflow.manifest", &manifest_path);
    let generated_rc = out_dir.join("winflow_gen.rc");
    fs::write(&generated_rc, generated_rc_text).expect("Failed to write generated .rc");

    if target_env == "gnu" {
        let obj_out = out_dir.join("winflow_res.o");
        let status = Command::new("windres")
            .current_dir(&out_dir)
            .args([
                generated_rc.to_str().unwrap(),
                "-O",
                "coff",
                "-o",
                obj_out.to_str().unwrap(),
            ])
            .status();
        if let Ok(st) = status {
            if st.success() {
                println!("cargo:rustc-link-arg-bins={}", obj_out.display());
            }
        }
    } else if target_env == "msvc" {
        let res_out = out_dir.join("winflow.res");
        let status = Command::new("rc.exe")
            .current_dir(&out_dir)
            .args([
                "/nologo",
                "/fo",
                res_out.to_str().unwrap(),
                generated_rc.to_str().unwrap(),
            ])
            .status();
        if let Ok(st) = status {
            if st.success() {
                println!("cargo:rustc-link-arg-bins=/MANIFEST:NO");
                println!("cargo:rustc-link-arg-bins={}", res_out.display());
            }
        }
    }
}
