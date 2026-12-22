//! Puts the FFmpeg DLLs where the built executables can find them.
use std::{env, fs, path::Path};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=FFMPEG_DIR");
    let bin = Path::new(&env::var("FFMPEG_DIR").expect("FFMPEG_DIR")).join("bin");
    let out = env::var("OUT_DIR").unwrap();
    let out = Path::new(&out);
    // target/<profile>/, for running beam.exe directly.
    let profile = out
        .ancestors()
        .find(|p| p.file_name().is_some_and(|n| n == "build"))
        .unwrap()
        .parent()
        .unwrap();
    for entry in fs::read_dir(&bin).expect("FFmpeg bin folder") {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if ["avcodec-", "avutil-", "swresample-"]
            .iter()
            .any(|p| name.starts_with(p))
        {
            for dir in [out, profile] {
                fs::copy(&path, dir.join(&name)).expect("copy FFmpeg DLL");
            }
        }
    }
    // Cargo adds link-search folders to PATH for `cargo run` and `cargo test`.
    println!("cargo:rustc-link-search=native={}", out.display());
}
