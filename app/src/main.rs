//! beam in a window. It shows and asks, and the engine in the library `beam` does the work.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod art;
mod code;
mod demo;
mod diary;
mod find;
mod jam;
mod light;
mod live;
mod manner;
mod motion;
mod native;
mod overlay;
mod picks;
mod scene;
mod settings;
mod shelf;
mod stage;
mod state;
mod tray;
mod turns;
mod updates;

use anyhow::Result;
use beam_ui::*;
use clap::Parser;
use slint::winit_030::winit::{
    dpi::PhysicalSize,
    platform::windows::{IconExtWindows, WindowAttributesExtWindows},
    window::Icon,
};
use std::cell::Cell;
use std::panic::catch_unwind;

// An update starts the new version with --version first, see updates.rs. That has to go on opening and touching nothing.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Shows a screen with made-up data. One of those that --demo list prints
    #[arg(long, hide = true, num_args = 0..=1, default_missing_value = "home")]
    demo: Option<String>,
    /// Light instead of dark
    #[arg(long, hide = true)]
    light: bool,
    /// What the demo speaks: de, es or fr
    #[arg(long, hide = true, default_value = "")]
    language: String,
    /// Writes a picture of it and ends, without showing anything
    #[arg(long, hide = true)]
    picture: Option<std::path::PathBuf>,
    /// Writes pictures of many screens into this folder with one start: those named after it, or all.
    /// --language takes several here, such as en,de
    #[arg(long, hide = true, num_args = 1.., value_names = ["FOLDER", "SCREEN"], conflicts_with_all = ["demo", "picture"])]
    pictures: Option<Vec<String>>,
    /// Keeps the window out of sight, for checks by other programs
    #[arg(long, hide = true)]
    aside: bool,
    /// Starts beside the clock, without a window. This is how Windows starts it
    #[arg(long, hide = true)]
    tray: bool,
    /// Puts a downloaded version into place once that process has ended, see updates.rs
    #[arg(long, hide = true)]
    swap: Option<u32>,
    /// The first start after that
    #[arg(long, hide = true)]
    updated: bool,
    /// The first start after it did not work
    #[arg(long, hide = true)]
    not_updated: bool,
    /// Whether things move. As Windows is set, but always in the demo
    #[arg(long, hide = true, value_enum)]
    motion: Option<motion::Motion>,
    /// Walks through the app by itself, for fifteen seconds, and measures how evenly it moves
    #[arg(long, hide = true)]
    frames: bool,
}

thread_local!(static QUIET: Cell<bool> = const { Cell::new(false) });

/// The next window that is made never takes the keyboard when it comes up, and is not in the taskbar.
pub fn quiet_window() {
    QUIET.set(true);
}

fn main() {
    beam::begin();
    let args = Args::parse();
    let pictures = args.picture.is_some() || args.pictures.is_some();
    let result = catch_unwind(|| start(args));
    let why = match result {
        Ok(Ok(())) => return,
        Ok(Err(error)) => format!("{error:#}"),
        Err(_) => "beam made a mistake.".into(),
    };
    // A script takes the pictures, and it would wait for ever until somebody closes the message.
    if pictures {
        eprintln!("{why}");
        std::process::exit(1);
    }
    // Whatever was shared ends with this program.
    native::complain(&format!("beam had to stop. If you were sharing, nobody sees anything any more.\n\n{why}"));
    std::process::exit(1);
}

fn start(args: Args) -> Result<()> {
    if args.demo.as_deref() == Some("list") {
        println!("{}", demo::SCREENS.join("\n"));
        return Ok(());
    }
    if let Some(before) = args.swap {
        updates::swap(before);
        return Ok(());
    }
    let real = args.demo.is_none() && args.pictures.is_none() && !args.frames;
    if real && !native::is_first(live::come_forward) {
        return Ok(());
    }
    let aside = args.aside || args.picture.is_some() || args.pictures.is_some();
    slint::BackendSelector::new()
        .with_winit_window_attributes_hook(move |attributes| {
            let attributes = if aside {
                let away = slint::winit_030::winit::dpi::PhysicalPosition::new(-20_000, -20_000);
                attributes.with_position(away).with_active(false)
            } else {
                attributes
            };
            let quiet = QUIET.replace(false);
            let attributes = if quiet { attributes.with_active(false).with_skip_taskbar(true) } else { attributes };
            // The sharpest version for each place, out of the program itself.
            let icon = |size| Icon::from_resource(1, Some(PhysicalSize::new(size, size))).ok();
            attributes.with_window_icon(icon(32)).with_taskbar_icon(icon(48))
        })
        .select()?;
    if args.frames {
        return demo::frames();
    }
    if let Some([folder, screens @ ..]) = args.pictures.as_deref() {
        let languages: Vec<String> = args.language.split(',').map(|l| if l == "en" { "" } else { l }.into()).collect();
        return demo::pictures(&languages, screens, !args.light, folder.as_ref());
    }
    match args.demo {
        Some(screen) => {
            demo::run(&args.language, &screen, !args.light, args.motion.unwrap_or(motion::Motion::Always), args.picture)
        }
        None => {
            let updated = (args.updated || args.not_updated).then_some(args.updated);
            live::run(args.motion.unwrap_or(motion::Motion::Windows), args.light.then_some(true), args.tray, updated)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asked_for_its_version_it_only_says_that() {
        let end = Args::try_parse_from(["beam-app", "--version"]).err().map(|e| e.kind());
        assert_eq!(end, Some(clap::error::ErrorKind::DisplayVersion));
    }
}
