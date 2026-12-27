//! Puts GStreamer's files where the built executables can find them.
use std::{env, fs, path::Path};

include!("assets/icon.rs");

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=GSTREAMER_DIR");
    let gstreamer = env::var("GSTREAMER_DIR").expect("GSTREAMER_DIR");
    let gstreamer = Path::new(&gstreamer);
    println!("cargo:rerun-if-changed={}", gstreamer.join("bin").display());
    let out = env::var("OUT_DIR").unwrap();
    let out = Path::new(&out);
    // target/<profile>/, for running beam.exe directly.
    let profile = out.ancestors().find(|p| p.file_name().is_some_and(|n| n == "build")).unwrap().parent().unwrap();
    let mut names = Vec::new();
    for entry in fs::read_dir(gstreamer.join("bin")).expect("GStreamer is missing. Run get-gstreamer.ps1") {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        for dir in [out, profile] {
            fs::copy(&path, dir.join(&name)).expect("copy a file of GStreamer");
        }
        names.push(name);
    }
    names.sort();
    println!("cargo:rustc-env=BEAM_LIBRARIES={}", names.join(";"));
    give_icon("assets/night.ico");
    // Cargo adds link-search folders to PATH for `cargo run` and `cargo test`.
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-search=native={}", gstreamer.join("lib").display());
}
