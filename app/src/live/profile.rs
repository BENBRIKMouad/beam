//! The name and the picture of whoever uses this PC. They stand in the corner of our own window, and no friend gets them.
use super::*;
use crate::settings::{Profile, name_that_fits};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, RgbaImage, imageops::FilterType};
use std::io::{BufRead, BufReader, Seek};
use std::path::{Path, PathBuf};

/// The most that a file may have: bytes, and pixels on each side.
const HEAVIEST: u64 = 20 << 20;
const WIDEST: u32 = 8000;
/// Enough for the largest place that shows it, on a screen with a scale of 200%.
const SIDE: u32 = 96;

/// Why a file did not become the picture.
enum Refused {
    Unfit,
    NotSaved(String),
}

/// Where it is kept. A small copy, so that it stays the same whatever becomes of the file that was chosen.
fn kept() -> Option<PathBuf> {
    Settings::place("profile.png")
}

/// Puts everything but the picture into the corner. Without a name of one's own, it is that of the user in Windows.
pub fn show_profile(window: &MainWindow, profile: &Profile) {
    let usual = name_that_fits(&std::env::var("USERNAME").unwrap_or_default());
    let usual = if usual.is_empty() { window.global::<Say>().invoke_me() } else { usual.into() };
    let me = window.global::<Me>();
    let name = if profile.name.is_empty() { usual.clone() } else { profile.name.as_str().into() };
    me.set_letter(name.chars().take(1).collect::<String>().to_uppercase().into());
    me.set_name(name);
    me.set_usual(usual);
    me.set_hue(profile.colour as i32);
    // A space at the end is on its way to another word, and stays as long as somebody types.
    if name_that_fits(&me.get_typed()) != profile.name || me.get_typed().chars().count() > profile.name.chars().count() + 1 {
        me.set_typed(profile.name.as_str().into());
    }
}

impl App {
    pub(super) fn connect_profile(&self) {
        let me = self.window.global::<Me>();
        me.on_renamed(|text| later(move |app| app.change_profile(|p| p.name = name_that_fits(&text))));
        me.on_paint(|colour| later(move |app| app.change_profile(|p| p.colour = colour.max(0) as usize)));
        me.on_choose_picture(|| later(App::choose_picture));
        me.on_remove_picture(|| later(App::remove_picture));
        self.load_picture();
    }

    fn change_profile(&self, how: impl FnOnce(&mut Profile)) {
        self.keep_reset();
        self.settings.change(|s| how(&mut s.profile));
        show_profile(&self.window, &self.settings.borrow().profile);
    }

    /// Without the file, or with one that is damaged, it is the letter.
    pub(super) fn load_picture(&self) {
        let wanted = self.settings.borrow().profile.own_picture;
        let small = kept().filter(|_| wanted).and_then(|file| read(&file).ok());
        let shown = small.map_or_else(Image::default, |small| picture(small.dimensions(), small.as_raw()));
        self.window.global::<Me>().set_picture(shown);
    }

    fn choose_picture(&self) {
        let Some(window) = native::handle(self.window.window()) else { return };
        let kind = self.window.global::<Say>().invoke_pictures();
        native::choose_file(window, &kind, "*.png;*.jpg;*.jpeg", self.covers(), |file| {
            let result = take(&file);
            later(move |app| app.picture_chosen(result));
        });
    }

    fn picture_chosen(&self, result: Result<(), Refused>) {
        let say = self.window.global::<Say>();
        let note = match result {
            Ok(()) => {
                self.change_profile(|p| p.own_picture = true);
                self.load_picture();
                "".into()
            }
            Err(Refused::Unfit) => say.invoke_not_a_picture(),
            Err(Refused::NotSaved(why)) => say.invoke_not_saved(state::plain(&why).into()),
        };
        self.window.global::<Me>().set_note(note);
    }

    fn remove_picture(&self) {
        self.change_profile(|p| p.own_picture = false);
        _ = kept().map(std::fs::remove_file);
        self.load_picture();
        self.window.global::<Me>().set_note("".into());
    }
}

fn read(file: &Path) -> Result<RgbaImage> {
    let file = std::fs::File::open(file)?;
    anyhow::ensure!(file.metadata()?.len() <= HEAVIEST, "too heavy");
    small(BufReader::new(file), &[ImageFormat::Png, ImageFormat::Jpeg], WIDEST, SIDE)
}

/// The middle of a picture, upright, and as small as `side`. Its first bytes say of which kind it is.
pub(super) fn small(from: impl BufRead + Seek, kinds: &[ImageFormat], widest: u32, side: u32) -> Result<RgbaImage> {
    let mut reader = ImageReader::new(from).with_guessed_format()?;
    anyhow::ensure!(reader.format().is_some_and(|kind| kinds.contains(&kind)), "another kind of file");
    // What is larger is refused before there is any room made for it.
    let mut limits = Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(widest), Some(widest));
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let turned = decoder.orientation()?;
    let mut picture = DynamicImage::from_decoder(decoder)?;
    picture.apply_orientation(turned);
    // The middle first. Otherwise a long and thin picture would become a huge one on the way.
    let (w, h) = (picture.width(), picture.height());
    let middle = picture.crop_imm((w - w.min(h)) / 2, (h - w.min(h)) / 2, w.min(h), w.min(h));
    Ok(middle.resize_exact(side, side, FilterType::Triangle).into_rgba8())
}

/// Checks a file, and keeps a copy of it.
fn take(file: &Path) -> Result<(), Refused> {
    let small = read(file).map_err(|_| Refused::Unfit)?;
    let save = || -> Result<()> {
        let kept = kept().ok_or_else(|| anyhow::anyhow!("LOCALAPPDATA is not set"))?;
        std::fs::create_dir_all(kept.parent().unwrap_or(&kept))?;
        Ok(small.save(kept)?)
    };
    save().map_err(|error| Refused::NotSaved(format!("{error:#}")))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{app, catch_up};
    use super::*;
    use crate::demo::tests::{click, started, targets};

    fn click_on(app: &App, name: &str) {
        let all = targets(&app.window);
        let place = all.iter().find(|(n, _)| n.starts_with(name)).unwrap_or_else(|| panic!("no {name} in {all:?}")).1;
        click(app.window.window(), place);
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(20));
        catch_up();
    }

    #[test]
    fn a_name_is_kept_and_an_empty_one_is_the_usual_one_again() {
        let (app, _own) = app();
        let me = app.window.global::<Me>();
        let usual = me.get_usual();
        assert!(!usual.is_empty() && me.get_name() == usual);
        let rename = |text: &str| {
            me.set_typed(text.into());
            me.invoke_renamed(text.into());
            catch_up();
            (me.get_name().to_string(), me.get_typed().to_string(), Settings::load().profile.name)
        };
        let all = |name: &str, typed: &str| (name.to_string(), typed.to_string(), name.to_string());
        assert_eq!(rename("anna"), all("anna", "anna"));
        assert_eq!(me.get_letter(), "A");
        assert_eq!(rename("anna "), all("anna", "anna "), "the next word can follow");
        let long = "x".repeat(40);
        assert_eq!(rename(&"x".repeat(60)), all(&long, &long));
        assert_eq!(rename("  "), (usual.to_string(), "".into(), "".into()));
        assert_eq!(rename(""), (usual.to_string(), "".into(), "".into()));
    }

    #[test]
    fn the_corner_leads_to_the_profile_and_to_the_settings() {
        let (app, _own) = app();
        let (w, room) = (&app.window, app.window.global::<Room>());
        started(w.window(), 1040.0, 720.0);
        for page in [Page::Home, Page::Sharing] {
            w.set_page(page);
            catch_up();
            click_on(&app, "Your profile");
            assert_eq!(room.get_panel(), Panel::Profile);
            click_on(&app, "Avatar color: Green");
            assert_eq!((w.global::<Me>().get_hue(), Settings::load().profile.colour), (5, 5));
            click_on(&app, "Avatar color: Blue");
            assert_eq!(Settings::load().profile.colour, 0);
            // The first click beside it only closes it.
            click_on(&app, "Open beam settings");
            assert_eq!((w.get_page(), room.get_panel()), (page, Panel::None));
            click_on(&app, "Open beam settings");
            assert_eq!(w.get_page(), Page::Settings);
        }
    }

    #[test]
    fn a_picture_is_kept_and_a_broken_one_is_the_letter() {
        let (app, _own) = app();
        let me = app.window.global::<Me>();
        let shown = || me.get_picture().size().width;
        let file = Settings::place("chosen.jpg").unwrap();
        let choose = || {
            app.picture_chosen(take(&file));
            shown()
        };
        std::fs::write(&file, "no picture").unwrap();
        assert_eq!((choose(), app.settings.borrow().profile.own_picture), (0, false));
        assert!(!me.get_note().is_empty());
        DynamicImage::new_rgb8(WIDEST + 1, 1).save_with_format(&file, image::ImageFormat::Png).unwrap();
        assert_eq!(choose(), 0, "too wide");
        DynamicImage::new_rgb8(300, 200).save(&file).unwrap();
        assert_eq!((choose(), me.get_note().as_str()), (SIDE, ""));
        // It does not need the file that was chosen.
        std::fs::remove_file(&file).unwrap();
        app.load_picture();
        assert_eq!((shown(), Settings::load().profile.own_picture), (SIDE, true));
        // A reset takes it away, and can be undone.
        app.reset();
        assert_eq!(shown(), 0);
        app.undo_reset();
        assert_eq!(shown(), SIDE);
        std::fs::write(kept().unwrap(), "damaged").unwrap();
        app.load_picture();
        assert_eq!(shown(), 0);
        app.remove_picture();
        assert!(!kept().unwrap().exists() && !Settings::load().profile.own_picture);
    }
}
