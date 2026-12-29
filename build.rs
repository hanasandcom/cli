use std::{env, process::Command};
fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let arch = if env::var("CARGO_CFG_TARGET_ARCH").unwrap() == "aarch64" {
        "arm64"
    } else {
        "x86_64"
    };
    let out = env::var("OUT_DIR").unwrap();
    let target = format!("{arch}-apple-macosx11.0");
    println!("cargo:rerun-if-changed=src/enclave.swift");
    assert!(Command::new("xcrun")
        .args([
            "swiftc",
            "-target",
            &target,
            "-O",
            "-parse-as-library",
            "-emit-library",
            "-static",
            "src/enclave.swift",
            "-o",
            &format!("{out}/libenclave.a")
        ])
        .status()
        .unwrap()
        .success());
    let info = Command::new("xcrun")
        .args(["swiftc", "-target", &target, "-print-target-info"])
        .output()
        .unwrap();
    let info: serde_json::Value = serde_json::from_slice(&info.stdout).unwrap();
    for path in info["paths"]["runtimeLibraryPaths"].as_array().unwrap() {
        println!("cargo:rustc-link-search=native={}", path.as_str().unwrap());
    }
    println!("cargo:rustc-link-search=native={out}");
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    println!("cargo:rustc-link-lib=static=enclave");
}
