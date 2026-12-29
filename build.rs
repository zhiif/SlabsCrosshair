use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=assets/logo.ico");

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let res_path = out_dir.join("app.res");

    let status = Command::new("rc.exe")
        .args(["/nologo", "/fo"])
        .arg(&res_path)
        .arg("app.rc")
        .status()
        .expect("Failed to run rc.exe");

    if !status.success() {
        panic!("rc.exe failed with status: {}", status);
    }

    println!("cargo:rustc-link-arg-bins={}", res_path.display());
}
