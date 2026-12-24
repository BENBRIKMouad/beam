//! For publish.ps1. `sign new` prints a new key, the secret half and the public one. `sign <version> <zip>` reads the
//! secret half from its input and prints what has to lie next to the zip. `sign check <signed> <zip>` looks whether beam
//! would take it, and prints the version. `sign public` reads a secret half too, and prints the public one.
use anyhow::{Context, Result, ensure};
use beam::release::{Release, new_key, public_of, version, write};
use std::fs::{File, read_to_string};
use std::io::{read_to_string as read, stdin};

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
        ["public"] => println!("{}", public_of(&read(stdin())?)?),
        [number, zip] => {
            let release = Release::of(version(number).context("no version")?, File::open(zip)?)?;
            print!("{}", release.sign(&read(stdin())?)?);
        }
        _ => anyhow::bail!("sign new, sign public, sign <version> <zip>, or sign check <signed> <zip>"),
    }
    Ok(())
}
