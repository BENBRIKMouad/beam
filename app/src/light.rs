//! Small copies of pictures.

/// The least that is left of a picture in the bar of the picker, which shows it at half of this, or at all of it on a
/// screen with a scale of 200%.
const LITTLE: (usize, usize) = (160, 90);

/// A picture made smaller, where each pixel is the average of those it stands for.
pub fn little(size: (u32, u32), rgba: &[u8]) -> ((u32, u32), Vec<u8>) {
    let (width, height) = (size.0 as usize, size.1 as usize);
    let by = (width / LITTLE.0).min(height / LITTLE.1).max(1);
    if by == 1 {
        return (size, rgba[..width * height * 4].to_vec());
    }
    smaller(width, height, by, rgba)
}

fn smaller(width: usize, height: usize, by: usize, rgba: &[u8]) -> ((u32, u32), Vec<u8>) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unscaled_picture_ignores_trailing_bytes() {
        let rgba = [10, 20, 30, 40, 50, 60, 70, 80, 90];
        assert_eq!(little((2, 1), &rgba), ((2, 1), vec![10, 20, 30, 40, 50, 60, 70, 80]));
        assert_eq!(little((0, 1), &rgba), ((0, 1), vec![]));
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
}
