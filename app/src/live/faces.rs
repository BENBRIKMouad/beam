//! The pictures that people have in Tailscale, which only says where they lie. That is mostly at Google, GitHub or
//! Microsoft. Whoever has none, or one that does not come, stays a letter in a circle.
use super::*;
use image::{ImageFormat, RgbaImage};
use sha2::{Digest, Sha256};
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

/// The most that one may have: bytes, and pixels on each side.
const HEAVIEST: u64 = 2 << 20;
const WIDEST: u32 = 4096;
/// Enough for the largest place that shows it, on a screen with a scale of 200%.
const SIDE: u32 = 128;
/// For each step on the way to the server and for each answer, and once more for all that comes in.
const PATIENCE: Duration = Duration::from_secs(5);
const AT_ONCE: usize = 4;

/// The pictures by where they lie. None for one that is on its way or did not come. Nobody asks for that again before
/// the next start of beam.
pub type Faces = HashMap<String, Option<Image>>;

/// The picture of somebody, or an empty one. The user's own PCs have a monitor instead.
pub(super) fn face(person: &Person, faces: &Faces) -> Image {
    let url = person.picture.as_ref().filter(|_| !person.mine);
    url.and_then(|url| faces.get(url)?.clone()).unwrap_or_default()
}

/// Where a small copy is kept. The address itself could not be the name of a file.
fn kept(url: &str) -> Option<PathBuf> {
    let name: String = Sha256::digest(url).iter().map(|b| format!("{b:02x}")).collect();
    Settings::place(&format!("faces/{name}.png"))
}

/// The small copy, or a new one of what `get` brings.
fn load(url: &str, get: impl FnOnce(&str) -> Result<Vec<u8>>) -> Result<RgbaImage> {
    anyhow::ensure!(url.starts_with("https://"), "not safe");
    let kept = kept(url);
    let copy = kept.as_ref().and_then(|file| std::fs::read(file).ok());
    if let Some(copy) = copy.and_then(|bytes| profile::small(Cursor::new(bytes), &[ImageFormat::Png], SIDE, SIDE).ok()) {
        return Ok(copy);
    }
    let kinds = [ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::WebP];
    let small = profile::small(Cursor::new(get(url)?), &kinds, WIDEST, SIDE)?;
    // Without a copy, beam only has to get it again after its next start.
    if let Some(kept) = kept {
        _ = kept.parent().map(std::fs::create_dir_all);
        _ = small.save(kept);
    }
    Ok(small)
}

fn download(url: &str) -> Result<Vec<u8>> {
    let (mut bytes, begun) = (Vec::new(), Instant::now());
    let step = PATIENCE.as_millis() as i32;
    let result = crate::web::fetch(url, HEAVIEST, [step, step], &AtomicBool::new(false), &mut |piece| {
        bytes.extend(piece);
        // A server could also send one byte after the other.
        if begun.elapsed() < PATIENCE * 2 { Ok(()) } else { Err(Broke::Offline) }
    });
    result.map(|()| bytes).map_err(|why| anyhow::anyhow!("{why:?}"))
}

impl App {
    /// Gets the pictures that nobody asked for yet. Each one appears as soon as it is there.
    pub(super) fn look_for_faces(&self) {
        let new = self.new_faces();
        let threads = new.len().min(AT_ONCE);
        let queue = Arc::new(Mutex::new(new.into_iter()));
        for _ in 0..threads {
            let queue = queue.clone();
            let next = move || queue.lock().unwrap_or_else(PoisonError::into_inner).next();
            std::thread::spawn(move || {
                while let Some(url) = next() {
                    if let Ok(small) = load(&url, download) {
                        later(move |app| app.face_came(url, &small));
                    }
                }
            });
        }
    }

    /// Where those lie. From now on they count as asked for.
    fn new_faces(&self) -> Vec<String> {
        let (people, mut faces) = (self.people.borrow(), self.faces.borrow_mut());
        let mut new = Vec::new();
        for url in people.iter().filter(|p| !p.mine).filter_map(|p| p.picture.as_ref()) {
            if !faces.contains_key(url) {
                faces.insert(url.clone(), None);
                new.push(url.clone());
            }
        }
        new
    }

    fn face_came(&self, url: String, small: &RgbaImage) {
        self.faces.borrow_mut().insert(url, Some(picture(small.dimensions(), small.as_raw())));
        self.show_people();
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::app;
    use super::*;
    use crate::Hello;
    use crate::settings::tests::Own;
    use image::DynamicImage;

    const URL: &str = "https://example.com/sam?s=96";

    fn drawn(w: u32, h: u32, kind: ImageFormat) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        DynamicImage::new_rgb8(w, h).write_to(&mut bytes, kind).unwrap();
        bytes.into_inner()
    }

    fn none(_: &str) -> Result<Vec<u8>> {
        panic!("nobody may be asked")
    }

    #[test]
    fn a_picture_is_downloaded_only_once() {
        let _own = Own::new();
        for (url, kind) in [("png", ImageFormat::Png), ("jpeg", ImageFormat::Jpeg), ("webp", ImageFormat::WebP)] {
            let url = format!("https://example.com/{url}");
            assert_eq!(load(&url, |_| Ok(drawn(300, 200, kind))).unwrap().dimensions(), (SIDE, SIDE), "{url}");
            assert_eq!(load(&url, none).unwrap().dimensions(), (SIDE, SIDE), "{url}");
        }
        // One at another address is another one, and a damaged copy is replaced.
        assert_ne!(kept(URL), kept("https://example.com/sam?s=97"));
        assert!(load(URL, |_| anyhow::bail!("offline")).is_err());
        load(URL, |_| Ok(drawn(10, 10, ImageFormat::Png))).unwrap();
        std::fs::write(kept(URL).unwrap(), "damaged").unwrap();
        assert!(load(URL, |_| anyhow::bail!("offline")).is_err());
        load(URL, |_| Ok(drawn(10, 10, ImageFormat::Png))).unwrap();
        load(URL, none).unwrap();
    }

    #[test]
    fn what_is_no_small_picture_is_refused() {
        let _own = Own::new();
        for (what, bytes) in [
            ("nothing", Vec::new()),
            ("a page", b"<!doctype html><title>Sign in</title>".to_vec()),
            ("a drawing", br#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"/>"#.to_vec()),
            ("another kind", b"GIF89a\x01\0\x01\0\0\0\0;".to_vec()),
            ("half of one", drawn(300, 200, ImageFormat::WebP)[..40].to_vec()),
            ("too wide", drawn(WIDEST + 1, 1, ImageFormat::Png)),
        ] {
            assert!(load(URL, |_| Ok(bytes)).is_err(), "{what}");
            assert!(!kept(URL).unwrap().exists(), "{what}");
        }
        // A long and thin one is only cut.
        assert!(load(URL, |_| Ok(drawn(WIDEST, 1, ImageFormat::Png))).is_ok());
        for url in ["http://example.com/sam", "file:///C:/sam.png", ""] {
            assert!(load(url, none).is_err(), "{url}");
        }
    }

    #[test]
    fn a_picture_takes_the_place_of_the_letter_once_it_is_there() {
        let (app, _own) = app();
        let person = |id: &str, url: Option<&str>| Person {
            id: id.into(),
            name: id.into(),
            mine: id == "me",
            pcs: vec![([100, 64, 0, 1].into(), true)],
            picture: url.map(String::from),
        };
        let mine = "https://example.com/me";
        app.people.replace(vec![person("Sam", Some(URL)), person("Tom", None), person("me", Some(mine))]);
        app.show_people();
        let hello = app.window.global::<Hello>();
        let widths = |list: ModelRc<Someone>| list.iter().map(|s| s.picture.size().width).collect::<Vec<_>>();
        assert_eq!(widths(hello.get_people()), [0, 0, 0]);
        // Each one is asked for once, also if it never comes. The user's own PCs keep their monitor.
        assert_eq!(app.new_faces(), [URL]);
        assert!(app.new_faces().is_empty());
        app.face_came(URL.into(), &load(URL, |_| Ok(drawn(300, 200, ImageFormat::WebP))).unwrap());
        assert_eq!(widths(hello.get_people()), [SIDE, 0, 0]);
        assert_eq!(widths(hello.get_faces()), [SIDE, 0, 0]);
        assert_eq!(hello.get_people().row_data(0).unwrap().letter, "S");
        assert!(app.new_faces().is_empty());
    }
}
