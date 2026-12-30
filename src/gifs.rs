//! GIFs, which stand in for the picture during a pause. A friend's PC gets one before it is needed, because a PC that
//! sleeps cannot send anything.
use anyhow::{Context, ensure};
use gif::{ColorOutput, DecodeOptions, Decoder, DisposalMethod, MemoryLimit};
use std::io::Cursor;
use std::num::NonZeroU64;
use std::path::Path;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

/// How large a file may be. It goes to everyone who watches.
pub const HEAVIEST: usize = 8 << 20;
/// How many pixels each side may have.
pub const WIDEST: u32 = 2000;

/// The one that everybody has.
pub fn own() -> Arc<[u8]> {
    static OWN: LazyLock<Arc<[u8]>> = LazyLock::new(|| include_bytes!("pause.gif")[..].into());
    OWN.clone()
}

/// Why something cannot be used.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Unfit {
    NotOne,
    TooHeavy,
    TooWide,
}

impl std::error::Error for Unfit {}

impl std::fmt::Display for Unfit {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::NotOne => f.write_str("this is not a GIF that beam can show"),
            Self::TooHeavy => write!(f, "this GIF has more than {} MB", HEAVIEST >> 20),
            Self::TooWide => write!(f, "this GIF is more than {WIDEST} pixels wide or high"),
        }
    }
}

/// Reads one from a file, and checks it.
pub fn load(path: &Path) -> anyhow::Result<Arc<[u8]>> {
    let name = || path.display().to_string();
    ensure!(std::fs::metadata(path).with_context(name)?.len() <= HEAVIEST as u64, Unfit::TooHeavy);
    let bytes: Arc<[u8]> = std::fs::read(path).with_context(name)?.into();
    Gif::new(bytes.clone(), true).with_context(name)?;
    Ok(bytes)
}

type Reader = Decoder<Cursor<Arc<[u8]>>>;

/// Plays one, and keeps only the picture that shows now.
pub struct Gif {
    bytes: Arc<[u8]>,
    reader: Reader,
    pub size: (u32, u32),
    /// Four bytes for each pixel. Nothing at all where it can be seen through.
    pub rgba: Vec<u8>,
    /// What to do with the last frame before the next one, and where it is.
    after: (DisposalMethod, [usize; 4]),
    /// The rows under a Previous frame, packed together without the rest of the canvas.
    before: Vec<u8>,
    due: Instant,
    /// Has only one picture, or one is enough.
    still: bool,
    /// We have seen a second frame, so there is something to loop.
    animated: bool,
}

fn read(bytes: &Arc<[u8]>) -> Result<Reader, Unfit> {
    let mut options = DecodeOptions::new();
    options.set_color_output(ColorOutput::RGBA);
    options.set_memory_limit(MemoryLimit::Bytes(NonZeroU64::new(4 * WIDEST as u64 * WIDEST as u64).expect("not zero")));
    options.read_info(Cursor::new(bytes.clone())).map_err(|_| Unfit::NotOne)
}

impl Gif {
    /// With its first picture. `still` if it should not move.
    pub fn new(bytes: Arc<[u8]>, still: bool) -> Result<Self, Unfit> {
        if bytes.len() > HEAVIEST {
            return Err(Unfit::TooHeavy);
        }
        let reader = read(&bytes)?;
        let size = (reader.width() as u32, reader.height() as u32);
        if size.0 == 0 || size.1 == 0 {
            return Err(Unfit::NotOne);
        }
        if size.0 > WIDEST || size.1 > WIDEST {
            return Err(Unfit::TooWide);
        }
        let rgba = vec![0; size.0 as usize * size.1 as usize * 4];
        let after = (DisposalMethod::Any, [0; 4]);
        let mut gif = Self { bytes, reader, size, rgba, after, before: Vec::new(), due: Instant::now(), still, animated: false };
        if !gif.draw() {
            return Err(Unfit::NotOne);
        }
        Ok(gif)
    }

    /// Goes on to the picture that belongs to this moment. True if it is another one.
    pub fn step(&mut self, now: Instant) -> bool {
        if self.still || now < self.due {
            return false;
        }
        // After a break it goes on from where it was, instead of catching up.
        if now - self.due > Duration::from_secs(1) {
            self.due = now;
        }
        if self.draw() {
            self.animated = true;
            return true;
        }
        if !self.animated {
            self.still = true;
            return false;
        }
        let Ok(again) = read(&self.bytes) else { return false };
        self.reader = again;
        self.rgba.fill(0);
        self.after = (DisposalMethod::Any, [0; 4]);
        let drawn = self.draw();
        self.still |= !drawn;
        drawn
    }

    /// When the next one is due.
    pub fn due(&self) -> Option<Instant> {
        (!self.still).then_some(self.due)
    }

    /// Puts the next frame over what is there. False after the last one, or if there is something wrong with it.
    fn draw(&mut self) -> bool {
        let Ok(Some(frame)) = self.reader.read_next_frame() else { return false };
        let (width, height) = (self.size.0 as usize, self.size.1 as usize);
        let rows =
            |[left, top, right, bottom]: [usize; 4]| (top..bottom).map(move |y| (y * width + left) * 4..(y * width + right) * 4);
        match self.after {
            (DisposalMethod::Background, place) => rows(place).for_each(|row| self.rgba[row].fill(0)),
            (DisposalMethod::Previous, place) => {
                for (i, row) in rows(place).enumerate() {
                    let bytes = row.len();
                    self.rgba[row].copy_from_slice(&self.before[i * bytes..][..bytes]);
                }
            }
            _ => {}
        }
        let (left, top) = ((frame.left as usize).min(width), (frame.top as usize).min(height));
        let wide = frame.width as usize;
        let (right, bottom) = ((left + wide).min(width), (top + frame.height as usize).min(height));
        let place = [left, top, right, bottom];
        if frame.dispose == DisposalMethod::Previous {
            self.before.clear();
            self.before.reserve((right - left) * (bottom - top) * 4);
            for row in rows(place) {
                self.before.extend_from_slice(&self.rgba[row]);
            }
        }
        for y in top..bottom {
            for x in left..right {
                let from = ((y - top) * wide + x - left) * 4;
                if let Some(pixel) = frame.buffer.get(from..from + 4).filter(|p| p[3] != 0) {
                    self.rgba[(y * width + x) * 4..][..4].copy_from_slice(pixel);
                }
            }
        }
        self.after = (frame.dispose, place);
        // Nobody means it when they ask for a hundred pictures a second. Browsers do the same.
        let hundredths = if frame.delay < 2 { 10 } else { frame.delay as u64 };
        self.due += Duration::from_millis(10 * hundredths);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A few pixels, each frame of one colour, with a delay in hundredths of a second.
    pub fn made(size: (u16, u16), frames: &[([u8; 3], u16)]) -> Arc<[u8]> {
        let mut out = Vec::new();
        let mut encoder = gif::Encoder::new(&mut out, size.0, size.1, &[]).unwrap();
        for (colour, delay) in frames {
            let pixels = vec![0; size.0 as usize * size.1 as usize];
            let frame = gif::Frame::from_palette_pixels(size.0, size.1, pixels, *colour, None);
            encoder.write_frame(&gif::Frame { delay: *delay, ..frame }).unwrap();
        }
        drop(encoder);
        out.into()
    }

    #[test]
    fn it_goes_on_in_time_and_begins_again() {
        let mut gif = Gif::new(made((2, 2), &[([255, 0, 0], 10), ([0, 255, 0], 20)]), false).unwrap();
        let (begun, at) = (gif.due().unwrap() - Duration::from_millis(100), Duration::from_millis);
        assert_eq!((gif.size, &gif.rgba[..4]), ((2, 2), &[255, 0, 0, 255][..]));
        assert!(!gif.step(begun + at(90)));
        assert!(gif.step(begun + at(100)));
        assert_eq!(gif.rgba[..4], [0, 255, 0, 255]);
        assert!(!gif.step(begun + at(290)));
        assert!(gif.step(begun + at(300)));
        assert_eq!(gif.rgba[..4], [255, 0, 0, 255]);
        // Nobody looked for a long time.
        assert!(gif.step(begun + at(90_000)));
        assert!(gif.due().unwrap() > begun + at(90_000));
    }

    #[test]
    fn previous_restores_only_the_part_of_the_frame_on_the_canvas() {
        use DisposalMethod::{Background, Keep, Previous};

        // A 3 by 3 picture. Zero is transparent, one is red and two is green.
        let mut out = Vec::new();
        let mut encoder = gif::Encoder::new(&mut out, 3, 3, &[0, 0, 0, 255, 0, 0, 0, 255, 0]).unwrap();
        let mut add = |left, top, width, dispose, pixels: &[u8]| {
            let frame = gif::Frame {
                left,
                top,
                width,
                height: pixels.len() as u16 / width,
                dispose,
                transparent: Some(0),
                buffer: pixels.to_vec().into(),
                ..Default::default()
            };
            encoder.write_frame(&frame).unwrap();
        };
        add(0, 0, 3, Keep, &[0, 1, 2, 1, 2, 1, 2, 1, 2]);
        add(1, 0, 2, Previous, &[2, 0, 1, 2]);
        add(0, 1, 2, Previous, &[2, 0, 1, 2]);
        add(1, 1, 1, Background, &[1]);
        add(2, 1, 2, Previous, &[2, 2, 1, 1, 2, 2]);
        add(4, 0, 1, Previous, &[2]);
        add(0, 4, 1, Previous, &[2]);
        add(0, 0, 3, Previous, &[2; 9]);
        add(0, 0, 1, Keep, &[1]);
        drop(encoder);

        let mut gif = Gif::new(out.into(), false).unwrap();
        let mut step = |expected: [usize; 9], saved: usize| {
            assert!(gif.step(gif.due().unwrap()));
            let colours = [[0; 4], [255, 0, 0, 255], [0, 255, 0, 255]];
            assert_eq!(gif.rgba, expected.map(|i| colours[i]).concat());
            if gif.after.0 == Previous {
                assert_eq!(gif.before.len(), saved * 4);
            }
        };
        step([0, 2, 2, 1, 1, 2, 2, 1, 2], 4);
        step([0, 1, 2, 2, 2, 1, 1, 2, 2], 4);
        step([0, 1, 2, 1, 1, 1, 2, 1, 2], 0);
        step([0, 1, 2, 1, 0, 2, 2, 1, 1], 2);
        step([0, 1, 2, 1, 0, 1, 2, 1, 2], 0);
        step([0, 1, 2, 1, 0, 1, 2, 1, 2], 0);
        step([2; 9], 9);
        step([1, 1, 2, 1, 0, 1, 2, 1, 2], 0);
        step([0, 1, 2, 1, 2, 1, 2, 1, 2], 0); // Back to the first picture.
    }

    #[test]
    fn it_stands_still_for_those_who_want_that() {
        let mut gif = Gif::new(made((2, 2), &[([255, 0, 0], 10), ([0, 255, 0], 20)]), true).unwrap();
        assert_eq!(gif.due(), None);
        assert!(!gif.step(Instant::now() + Duration::from_secs(9)));
    }

    #[test]
    fn a_single_picture_stops_after_the_first_delay() {
        let mut gif = Gif::new(made((2, 2), &[([255, 0, 0], 10)]), false).unwrap();
        let due = gif.due().unwrap();
        assert!(!gif.step(due));
        assert_eq!(gif.due(), None);
        assert!(!gif.step(due + Duration::from_secs(9)));
        assert_eq!(gif.rgba[..4], [255, 0, 0, 255]);
    }

    #[test]
    fn what_is_no_fitting_gif_is_turned_down() {
        let unfit = |bytes: Vec<u8>| Gif::new(bytes.into(), false).err();
        assert_eq!(unfit(Vec::new()), Some(Unfit::NotOne));
        assert_eq!(unfit(b"no picture at all".to_vec()), Some(Unfit::NotOne));
        assert_eq!(unfit(vec![0; HEAVIEST + 1]), Some(Unfit::TooHeavy));
        assert_eq!(unfit(made((2001, 1), &[([1, 2, 3], 5)]).to_vec()), Some(Unfit::TooWide));
        // Cut off in the middle.
        let whole = made((40, 40), &[([255, 0, 0], 10), ([0, 255, 0], 20)]);
        for n in 0..whole.len() {
            if let Ok(mut gif) = Gif::new(whole[..n].into(), false) {
                if gif.step(gif.due().unwrap()) {
                    assert_eq!(gif.rgba[..4], [0, 255, 0, 255]);
                    assert!(gif.step(gif.due().unwrap()));
                } else {
                    assert_eq!(gif.due(), None);
                }
                assert_eq!(gif.rgba[..4], [255, 0, 0, 255]);
                assert_eq!(gif.rgba.len(), 40 * 40 * 4);
            }
        }
    }

    #[test]
    fn our_own_one_plays_all_the_way() {
        let mut gif = Gif::new(own(), false).unwrap();
        let (first, mut frames) = (gif.rgba.clone(), 0);
        loop {
            assert!(gif.step(gif.due().unwrap()));
            frames += 1;
            if gif.rgba == first || frames > 200 {
                break;
            }
        }
        assert_eq!(frames, 40);
        assert!(own().len() < 100_000);
    }
}
