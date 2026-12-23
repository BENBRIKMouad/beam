//! The app's window. So far a demo with made-up data, to decide about the look.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod art;
mod code;
mod demo;
mod motion;

slint::include_modules!();

use anyhow::Result;
use clap::Parser;
use slint::winit_030::winit::{
    dpi::PhysicalSize,
    platform::windows::{IconExtWindows, WindowAttributesExtWindows},
    window::Icon,
};

#[derive(Parser)]
struct Args {
    /// Shows a screen with made-up data. One of those that --demo list prints
    #[arg(long, hide = true, default_value = "home")]
    demo: String,
    /// Light instead of dark
    #[arg(long, hide = true)]
    light: bool,
    /// Writes a picture of it and ends, without showing anything
    #[arg(long, hide = true)]
    picture: Option<std::path::PathBuf>,
    /// Keeps the window out of sight, for checks by other programs
    #[arg(long, hide = true)]
    aside: bool,
    /// Whether things move. Here always, so that it can be looked at
    #[arg(long, hide = true, value_enum, default_value = "always")]
    motion: motion::Motion,
    /// Walks through the app by itself, for ten seconds, and measures how evenly it moves
    #[arg(long, hide = true)]
    frames: bool,
}

fn main() -> Result<()> {
    let args = Args::parse();
    if args.demo == "list" {
        println!("{}", demo::SCREENS.join("\n"));
        return Ok(());
    }
    let aside = args.aside || args.picture.is_some();
    slint::BackendSelector::new()
        .with_winit_window_attributes_hook(move |attributes| {
            let attributes = if aside {
                let away = slint::winit_030::winit::dpi::PhysicalPosition::new(-20_000, -20_000);
                attributes.with_position(away).with_active(false)
            } else {
                attributes
            };
            // The sharpest version for each place, out of the program itself.
            let icon = |size| Icon::from_resource(1, Some(PhysicalSize::new(size, size))).ok();
            attributes.with_window_icon(icon(32)).with_taskbar_icon(icon(48))
        })
        .select()?;
    if args.frames {
        return demo::frames();
    }
    demo::run(&args.demo, !args.light, args.motion, args.picture)
}
