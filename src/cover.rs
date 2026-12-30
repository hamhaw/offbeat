// Turns covers from image files into something we can draw.
//
// Windows has a built-in tool for reading images, called WIC. It understands
// PNG, JPEG and so on, so we don't have to.

use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICFormatConverter,
    IWICImagingFactory, WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant,
    WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::core::Result;

/// Reads the image in `file`, shrinks it to a square, `size` pixels wide, and
/// rounds its corners by `radius` pixels. It gives back the colours of its pixels.
/// That works on any thread, so the panel doesn't have to wait for it.
pub fn shrink(file: &[u8], size: u32, radius: f32) -> Result<Vec<u8>> {
    let small = open(file, size)?;
    // Each pixel takes 4 bytes: blue, green, red and how solid it is.
    let mut pixels = vec![0; (size * size * 4) as usize];
    unsafe { small.CopyPixels(std::ptr::null(), size * 4, &mut pixels)? };
    round_corners(&mut pixels, size as usize, radius);
    Ok(pixels)
}

/// Reads an image file, and makes it `size` pixels wide and high.
fn open(file: &[u8], size: u32) -> Result<IWICFormatConverter> {
    unsafe {
        let tools: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;

        // Open the image. Some files hold several pictures, so ask for the first.
        let stream = tools.CreateStream()?;
        stream.InitializeFromMemory(file)?;
        let image = tools
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?
            .GetFrame(0)?;

        // Shrink it. "Fant" blends the pixels, which looks best at small sizes.
        let small = tools.CreateBitmapScaler()?;
        small.Initialize(&image, size, size, WICBitmapInterpolationModeFant)?;

        // Put the colours in the order that Direct2D wants.
        let converted = tools.CreateFormatConverter()?;
        converted.Initialize(
            &small,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;

        Ok(converted)
    }
}

/// Makes the corners of a picture see-through. Doing this once, when it's loaded,
/// means that drawing it takes no longer than a square one.
fn round_corners(pixels: &mut [u8], size: usize, radius: f32) {
    // How far a pixel is past the point where the corner starts to curve.
    let past = |place: usize| {
        let from_edge = place.min(size - 1 - place) as f32 + 0.5;
        (radius - from_edge).max(0.0)
    };
    for (index, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = (past(index % size), past(index / size));
        if x > 0.0 && y > 0.0 {
            // Pixels right on the curve are partly see-through, so it looks smooth.
            let solid = (radius - x.hypot(y) + 0.5).clamp(0.0, 1.0);
            for part in pixel {
                *part = (*part as f32 * solid).round() as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_rounds_the_corners() {
        let size = 28;
        let mut pixels = vec![200; size * size * 4];
        round_corners(&mut pixels, size, 4.0);
        let at = |x: usize, y: usize| pixels[(y * size + x) * 4];
        for (x, y) in [(0, 0), (27, 0), (0, 27), (27, 27)] {
            assert_eq!(at(x, y), 0);
        }
        // The edges past the curve, and everything inside, stay as they were.
        assert_eq!(
            (at(4, 0), at(0, 4), at(27, 23), at(14, 14)),
            (200, 200, 200, 200)
        );
    }

    #[test]
    fn leaves_square_pictures_alone() {
        let mut pixels = vec![200; 22 * 22 * 4];
        round_corners(&mut pixels, 22, 0.0);
        assert!(pixels.iter().all(|part| *part == 200));
    }
}
