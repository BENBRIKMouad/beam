//! For publish.ps1. `sign new` prints a new key, the secret half and the public one. `sign <version> <zip>` reads the
//! secret half from its input and prints what has to lie next to the zip. `sign check <signed> <zip>` looks whether beam
//! would take it, and prints the version.
use anyhow::{Context, Result, ensure};
use beam::release::{Release, new_key, version, write};
use std::fs::{File, read_to_string};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["new"] => {
            let (secret, public) = new_key();
            println!("{secret}\n{public}");
        }
        ["check", signed, zip] => {
            let release = Release::read(&read_to_string(signed)?)?;
            ensure!(Release::of(release.version, File::open(zip)?)? == release, "signed for another file");
            println!("{}", write(release.version));
        }
        [number, zip] => {
            let release = Release::of(version(number).context("no version")?, File::open(zip)?)?;
            print!("{}", release.sign(&std::io::read_to_string(std::io::stdin())?)?);
        }
        _ => anyhow::bail!("sign new, sign <version> <zip>, or sign check <signed> <zip>"),
    }
    Ok(())
}
