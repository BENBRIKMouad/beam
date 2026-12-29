//! The light that a picture gives: a few soft colours that stand for all of it. They are made here, and scene.rs draws
//! with them.

/// How far the top and the bottom edge come in at their middle, and how round the corners are. Of the height.
pub const BEND: f32 = 0.026;
pub const ROUND: f32 = 0.05;
/// A few pixels that stand for the whole picture. Everything that is only light comes from here.
#[derive(Clone)]
pub struct Blur(Vec<[f32; 3]>);

const WIDE: usize = 32;
const HIGH: usize = 18;

impl Default for Blur {
    /// No light.
    fn default() -> Self {
        Self(vec![[0.0; 3]; WIDE * HIGH])
    }
}

impl Blur {
    /// Four bytes for each pixel.
    pub fn of(size: (u32, u32), rgba: &[u8]) -> Self {
        let (width, height) = (size.0 as usize, size.1 as usize);
        let mut all = vec![[0.0; 3]; WIDE * HIGH];
        if width == 0 || height == 0 || rgba.len() < width * height * 4 {
            return Self(all);
        }
        for (n, sum) in all.iter_mut().enumerate() {
            let (x, y) = (n % WIDE, n / WIDE);
            let across = |i: usize, all: usize, of: usize| (i * all / of, ((i + 1) * all / of).max(i * all / of + 1).min(all));
            let ((left, right), (top, bottom)) = (across(x, width, WIDE), across(y, height, HIGH));
            // Not every pixel, because nobody could see the difference.
            let (step_x, step_y) = (((right - left) / 6).max(1), ((bottom - top) / 6).max(1));
            let mut count = 0.0;
            for row in (top..bottom).step_by(step_y) {
                for column in (left..right).step_by(step_x) {
                    let at = (row * width + column) * 4;
                    (0..3).for_each(|c| sum[c] += rgba[at + c] as f32);
                    count += 1.0;
                }
            }
            sum.iter_mut().for_each(|s| *s /= f32::max(count, 1.0));
        }
        let mut soft = Self(all);
        for _ in 0..3 {
            soft = soft.softer();
        }
        soft
    }

    fn softer(&self) -> Self {
        let one = |n: usize| {
            let (x, y) = ((n % WIDE) as isize, (n / WIDE) as isize);
            let mut sum = [0.0; 3];
            for (dx, dy) in (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (dx, dy))) {
                let (x, y) = ((x + dx).clamp(0, WIDE as isize - 1), (y + dy).clamp(0, HIGH as isize - 1));
                let part = self.0[y as usize * WIDE + x as usize];
                (0..3).for_each(|c| sum[c] += part[c] / 9.0);
            }
            sum
        };
        Self((0..WIDE * HIGH).map(one).collect())
    }

    /// As a small picture.
    pub fn pixels(&self) -> ((u32, u32), Vec<u8>) {
        let rgba = self.0.iter().flat_map(|c| [c[0].round() as u8, c[1].round() as u8, c[2].round() as u8, 255]).collect();
        ((WIDE as u32, HIGH as u32), rgba)
    }

    /// Takes over a part of what is different there. False once nobody could see a difference any more.
    pub fn follow(&mut self, to: &Self, part: f32) -> bool {
        let mut most = 0.0_f32;
        for (now, to) in self.0.iter_mut().flatten().zip(to.0.iter().flatten()) {
            *now += (to - *now) * part;
            most = most.max((to - *now).abs());
        }
        if most < 0.8 {
            self.0.clone_from(&to.0);
        }
        most >= 0.8
    }
}

/// The least that is left of a picture in the bar of the picker, which shows it at half of this, or at all of it on a
/// screen with a scale of 200%.
const LITTLE: (usize, usize) = (160, 90);

/// A picture made smaller, where each pixel is the average of those it stands for.
pub fn little(size: (u32, u32), rgba: &[u8]) -> ((u32, u32), Vec<u8>) {
    let (width, height) = (size.0 as usize, size.1 as usize);
    let by = (width / LITTLE.0).min(height / LITTLE.1).max(1);
    let (wide, high) = (width / by, height / by);
    let mut all = Vec::with_capacity(wide * high * 4);
    for (x, y) in (0..high).flat_map(|y| (0..wide).map(move |x| (x, y))) {
        let mut sum = [0; 4];
        for row in y * by..(y + 1) * by {
            let from = (row * width + x * by) * 4;
            for pixel in rgba[from..from + by * 4].as_chunks::<4>().0 {
                (0..4).for_each(|c| sum[c] += pixel[c] as usize);
            }
        }
        all.extend(sum.map(|s| (s / (by * by)) as u8));
    }
    ((wide as u32, high as u32), all)
}

/// The same colours, but bright enough to light something, also if the picture is a dark one.
pub fn vivid(blur: &Blur) -> Blur {
    let bright = |c: &[f32; 3]| c.iter().copied().fold(0.0, f32::max);
    let most = blur.0.iter().map(bright).fold(0.0, f32::max);
    let gain = (235.0 / most.max(1.0)).clamp(1.0, 4.0);
    // What is dark comes up more than what is bright.
    let one = |c: &[f32; 3]| {
        let own = bright(c).max(1.0) * gain;
        let more = gain * (own / 255.0).min(1.0).powf(-0.45);
        c.map(|c| (c * more).min(255.0))
    };
    Blur(blur.0.iter().map(one).collect())
}

/// For a light room. There, a dark colour would be dirt on the wall and not light.
pub fn pale(blur: &Blur) -> Blur {
    let one = |c: &[f32; 3]| c.map(|c| c + (255.0 - c) * 0.3);
    Blur(vivid(blur).0.iter().map(one).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (u32, u32) = (160, 90);

    fn plain(color: [u8; 3]) -> Vec<u8> {
        [color[0], color[1], color[2], 255].repeat((SIZE.0 * SIZE.1) as usize)
    }

    #[test]
    fn a_little_picture_mixes_what_it_leaves_out() {
        // Lines of one pixel, which would be all black or all white if some were left out.
        let lines =
            |(w, h): (u32, u32)| (0..w * h).flat_map(|n| [if n % w % 2 == 0 { 0 } else { 200 }, 0, 0, 255]).collect::<Vec<_>>();
        let (size, rgba) = little((960, 540), &lines((960, 540)));
        assert_eq!(size, (160, 90));
        assert!(rgba.as_chunks::<4>().0.iter().all(|c| *c == [100, 0, 0, 255]));
        let small = lines((100, 270));
        assert_eq!(little((100, 270), &small), ((100, 270), small), "that one is little already");
        assert_eq!(little((0, 0), &[]).0, (0, 0));
    }

    #[test]
    fn the_light_has_the_colours_of_the_picture() {
        let mut picture = plain([0, 0, 255]);
        for (n, pixel) in picture.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            if n % 160 < 80 {
                *pixel = [255, 0, 0, 255];
            }
        }
        let (size, rgba) = Blur::of(SIZE, &picture).pixels();
        assert_eq!((size, rgba.len()), ((32, 18), 32 * 18 * 4));
        let row = &rgba.as_chunks::<4>().0[32 * 9..32 * 10];
        assert!(row[1][0] > 250 && row[1][2] < 5 && row[30][2] > 250 && row[30][0] < 5, "{row:?}");
    }

    #[test]
    fn a_dark_picture_gives_light_too() {
        let dark = Blur::of(SIZE, &plain([20, 10, 40]));
        let light = vivid(&dark).0[0];
        assert!(light[2] > 120.0 && light[2] > light[0] && light[0] > light[1], "{light:?}");
        assert_eq!(vivid(&Blur::of(SIZE, &plain([0; 3]))).0[0], [0.0; 3]);
        // In a light room, no light is a dark one.
        assert!(pale(&dark).0.iter().flatten().all(|c| *c > 70.0));
    }

    #[test]
    fn it_follows_and_arrives() {
        let to = Blur::of(SIZE, &plain([200, 100, 50]));
        let mut now = Blur::default();
        let steps = (0..100).take_while(|_| now.follow(&to, 0.2)).count();
        assert!((5..40).contains(&steps), "{steps}");
        assert_eq!(now.0, to.0);
    }

    #[test]
    fn nothing_is_too_small_or_broken_for_it() {
        for (size, rgba) in [((0, 0), &[][..]), ((1, 1), &[9; 4]), ((100, 100), &[0; 7])] {
            assert_eq!(Blur::of(size, rgba).pixels().1.len(), 32 * 18 * 4);
        }
    }
}
