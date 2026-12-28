// Turns covers from image files into something we can draw.
//
// Windows has a built-in tool for reading images, called WIC. It understands
// PNG, JPEG and so on, so we don't have to.

use windows::Win32::Graphics::Direct2D::{ID2D1Bitmap, ID2D1DCRenderTarget};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICFormatConverter,
    IWICImagingFactory, WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant,
    WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::core::Result;

/// Reads the image in `file` and shrinks it to a square, `size` pixels wide.
pub fn load(canvas: &ID2D1DCRenderTarget, file: &[u8], size: u32) -> Result<ID2D1Bitmap> {
    let small = open(file, size)?;
    unsafe { canvas.CreateBitmapFromWicBitmap(&small, None) }
}

/// The same, but gives back the colours of its pixels. That works on any thread,
/// so the panel doesn't have to wait for it.
pub fn shrink(file: &[u8], size: u32) -> Result<Vec<u8>> {
    let small = open(file, size)?;
    // Each pixel takes 4 bytes: blue, green, red and how solid it is.
    let mut pixels = vec![0; (size * size * 4) as usize];
    unsafe { small.CopyPixels(std::ptr::null(), size * 4, &mut pixels)? };
    Ok(pixels)
}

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
