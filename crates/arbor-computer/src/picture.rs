//! Pictures of the screen: made smaller, and written as PNG files.

use crate::Shot;

/// The screen as it was captured: rows of red, green and blue, top to bottom.
pub(crate) struct Whole {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

/// `whole` as a PNG of `width` by `height`, each of its pixels the average of the ones it
/// stands for, which keeps small text readable where taking every other pixel would not.
pub(crate) fn small(whole: &Whole, width: u32, height: u32) -> Result<Shot, String> {
    let (from_wide, from_high) = (whole.width as usize, whole.height as usize);
    if from_wide == 0 || from_high == 0 || whole.rgb.len() < from_wide * from_high * 3 {
        return Err("The picture of the screen came back empty.".to_owned());
    }
    let (wide, high) = (width as usize, height as usize);
    let rgb = if (wide, high) == (from_wide, from_high) {
        whole.rgb[..wide * high * 3].to_vec()
    } else {
        let mut rgb = Vec::with_capacity(wide * high * 3);
        for row in 0..high {
            let (top, bottom) = span(row, high, from_high);
            for column in 0..wide {
                let (left, right) = span(column, wide, from_wide);
                let mut sums = [0u32; 3];
                for y in top..bottom {
                    let line = &whole.rgb[(y * from_wide + left) * 3..(y * from_wide + right) * 3];
                    for pixel in line.chunks_exact(3) {
                        for (sum, part) in sums.iter_mut().zip(pixel) {
                            *sum += u32::from(*part);
                        }
                    }
                }
                let count = ((bottom - top) * (right - left)) as u32;
                rgb.extend(sums.map(|sum| (sum / count) as u8));
            }
        }
        rgb
    };
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let written = encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&rgb).and_then(|()| writer.finish()));
    written.map_err(|error| format!("The picture of the screen could not be written: {error}."))?;
    Ok(Shot { png, width, height })
}

/// The pixels of the whole, along one side, that pixel `at` of the small picture stands for.
/// Never none.
fn span(at: usize, small: usize, whole: usize) -> (usize, usize) {
    let from = at * whole / small;
    let to = ((at + 1) * whole / small).max(from + 1).min(whole);
    (from.min(to - 1), to)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decoded(shot: &Shot) -> Vec<u8> {
        let mut reader = png::Decoder::new(std::io::Cursor::new(&shot.png))
            .read_info()
            .unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        pixels.truncate(info.buffer_size());
        pixels
    }

    #[test]
    fn a_picture_made_smaller_averages_what_each_pixel_stands_for() {
        // Two by two: black, white above, red twice below.
        let whole = Whole {
            width: 2,
            height: 2,
            rgb: vec![0, 0, 0, 255, 255, 255, 255, 0, 0, 255, 0, 0],
        };
        let shot = small(&whole, 1, 1).unwrap();
        assert_eq!((shot.width, shot.height), (1, 1));
        assert_eq!(decoded(&shot), [191, 63, 63]);
    }

    #[test]
    fn a_picture_of_the_size_asked_for_is_kept_as_it_is() {
        let whole = Whole {
            width: 2,
            height: 1,
            rgb: vec![1, 2, 3, 4, 5, 6],
        };
        assert_eq!(decoded(&small(&whole, 2, 1).unwrap()), [1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn a_picture_with_nothing_in_it_is_refused() {
        let whole = Whole {
            width: 0,
            height: 0,
            rgb: Vec::new(),
        };
        assert!(small(&whole, 1, 1).is_err());
    }
}
