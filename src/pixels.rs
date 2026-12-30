// Changes a picture pixel by pixel. The panel does this for every frame while it
// opens and slides, because Direct2D would take more than twice as long.

use std::ops::Range;

use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

use crate::colors::TEXT;

/// One pixel: blue, green, red and how solid it is. The colours are already
/// multiplied by that last one, which is how Windows wants them.
pub type Pixel = [u8; 4];

pub fn pixel(color: D2D1_COLOR_F) -> Pixel {
    let part = |part: f32| (part * color.a * 255.0).round() as u8;
    [part(color.b), part(color.g), part(color.r), part(1.0)]
}

/// Fades a row of pixels in over a plain colour. A `solid` of 0 gives only that
/// colour, and 1 gives the row.
pub fn blend(to: &mut [Pixel], from: &[Pixel], behind: Pixel, solid: f32) {
    // Whole numbers are quicker, so count to 256 instead of to 1.
    let solid = (solid * 256.0).round() as u32;
    if solid == 256 {
        return to.copy_from_slice(from);
    }
    let behind = behind.map(|part| part as u32 * (256 - solid) + 128);
    for (to, from) in to.iter_mut().zip(from) {
        for part in 0..4 {
            to[part] = ((from[part] as u32 * solid + behind[part]) / 256) as u8;
        }
    }
}

/// Puts a colour behind a pixel, so you only see it where that's see-through.
pub fn put_under(pixel: &mut Pixel, color: Pixel) {
    let room = 255 - pixel[3] as u32;
    for (part, color) in pixel.iter_mut().zip(color) {
        // This never goes past 255, but a rounded colour could get close.
        *part = part.saturating_add((color as u32 * room / 255) as u8);
    }
}

/// Fills a rectangle of the picture with the text's colour, for the brackets.
pub fn fill(pixels: &mut [Pixel], columns: usize, x: Range<usize>, y: Range<usize>) {
    for row in y {
        pixels[row * columns + x.start..row * columns + x.end].fill(pixel(TEXT));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colors::{BACKGROUND, DANGER};

    #[test]
    fn blends_from_plain_to_the_picture() {
        let behind = pixel(BACKGROUND);
        let from = [pixel(TEXT); 2];
        let mut to = [[0; 4]; 2];
        blend(&mut to, &from, behind, 0.0);
        assert_eq!(to, [behind; 2]);
        blend(&mut to, &from, behind, 0.5);
        assert_eq!(to[0][3], 255); // still completely solid
        assert!(to[0][0] > behind[0] && to[0][0] < from[0][0]);
        blend(&mut to, &from, behind, 1.0);
        assert_eq!(to, from);
    }

    #[test]
    fn puts_colours_only_behind_see_through_pixels() {
        let mut solid = pixel(TEXT);
        put_under(&mut solid, pixel(DANGER));
        assert_eq!(solid, pixel(TEXT));
        let mut clear = [0; 4];
        put_under(&mut clear, pixel(DANGER));
        assert_eq!(clear, pixel(DANGER));
    }
}
