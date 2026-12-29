//! What beam decided about the picture of the last share, and when, in a small file. Whoever wonders why a picture was
//! small or slow can look there. It names nobody and nothing that was shared.
use crate::settings::Settings;
use beam::event::Look;
use std::fs::File;
use std::io::Write;
use std::time::Instant;

const NAME: &str = "picture.log";
/// No share needs more. A broken one could fill the disk otherwise.
const MOST: u32 = 5000;

pub struct Diary {
    file: Option<File>,
    began: Instant,
    lines: u32,
}

impl Diary {
    /// Starts anew. Without a file, nothing is kept, and that does no harm.
    pub fn new() -> Self {
        let file = Settings::place(NAME).and_then(|f| {
            _ = std::fs::create_dir_all(f.parent()?);
            File::create(f).ok()
        });
        Self { file, began: Instant::now(), lines: 0 }
    }

    pub fn note(&mut self, look: &Look) {
        self.lines += 1;
        if let Some(file) = self.file.as_mut().filter(|_| self.lines <= MOST) {
            let line = format!("{:8.1} s  {look}\n", self.began.elapsed().as_secs_f64());
            _ = file.write_all(line.as_bytes());
        }
    }
}
