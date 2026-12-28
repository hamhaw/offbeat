// Turns an album cover from an image file into something we can draw.
//
// Windows has a built-in tool for reading images, called WIC. It understands
// PNG, JPEG and so on, so we don't have to.

use windows::Win32::Graphics::Direct2D::{ID2D1Bitmap, ID2D1DCRenderTarget};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::core::Result;

/// Reads the image in `file` and shrinks it to a square, `size` pixels wide.
pub fn load(canvas: &ID2D1DCRenderTarget, file: &[u8], size: u32) -> Result<ID2D1Bitmap> {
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

        canvas.CreateBitmapFromWicBitmap(&converted, None)
    }
}
