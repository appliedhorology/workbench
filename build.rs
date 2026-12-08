use std::{env, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=assets/workbench.rc");
    println!("cargo:rerun-if-changed=assets/workbench.ico");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let object = format!("{}/icon.o", env::var("OUT_DIR").unwrap());
        let status = Command::new("windres")
            .args(["assets/workbench.rc", "-O", "coff", "-o", &object])
            .status()
            .expect("windres is needed to add the app icon");
        assert!(status.success());
        println!("cargo:rustc-link-arg-bins={object}");
    }
}
