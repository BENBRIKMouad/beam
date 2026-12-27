//! Puts the files of FFmpeg and GStreamer where the built executables can find them.
use std::{env, fs, path::Path};

include!("assets/icon.rs");

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let out = env::var("OUT_DIR").unwrap();
    let out = Path::new(&out);
    // target/<profile>/, for running beam.exe directly.
    let profile = out.ancestors().find(|p| p.file_name().is_some_and(|n| n == "build")).unwrap().parent().unwrap();
    let mut names = Vec::new();
    // How the files begin that beam needs. FFmpeg's folder has more in it.
    for (variable, starts) in [("FFMPEG_DIR", &["avcodec-", "avutil-", "swresample-"][..]), ("GSTREAMER_DIR", &[""])] {
        println!("cargo:rerun-if-env-changed={variable}");
        let bin = Path::new(&env::var(variable).expect(variable)).join("bin");
        println!("cargo:rerun-if-changed={}", bin.display());
        for entry in fs::read_dir(&bin).expect("FFmpeg or GStreamer is missing. Run get-ffmpeg.ps1 and get-gstreamer.ps1") {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            if starts.iter().any(|start| name.starts_with(start)) {
                for dir in [out, profile] {
                    fs::copy(&path, dir.join(&name)).expect("copy a library");
                }
                names.push(name);
            }
        }
    }
    names.sort();
    println!("cargo:rustc-env=BEAM_LIBRARIES={}", names.join(";"));
    give_icon("assets/night.ico");
    // Cargo adds link-search folders to PATH for `cargo run` and `cargo test`.
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-search=native={}", Path::new(&env::var("GSTREAMER_DIR").unwrap()).join("lib").display());
}
