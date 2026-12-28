// Draws the bar's contents, using two drawing tools built into Windows:
// Direct2D for shapes and colours, and DirectWrite for text.
//
// The taskbar hides anything drawn straight into a window on top of it. So we
// draw a picture in memory, then hand Windows the finished picture to show.

use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory,
    ID2D1DCRenderTarget, ID2D1Factory,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_RANGE, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory,
    IDWriteFactory5, IDWriteFontCollection1, IDWriteTextLayout1,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC,
    CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP, HDC, SelectObject,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, ULW_ALPHA, UpdateLayeredWindow};
use windows::core::{Interface, Result, w};
use windows_numerics::Vector2;

use crate::media::NowPlaying;

// The font file is stored inside the .exe, so it doesn't need installing.
static FONT: &[u8] = include_bytes!("../assets/GeistMono-Medium.ttf");

const BACKGROUND: D2D1_COLOR_F = color(0x121316);
const TEXT: D2D1_COLOR_F = color(0xf2f1ee);
const MUTED: D2D1_COLOR_F = color(0xa3a29f);

const PADDING: f32 = 12.0;
/// Extra space after each letter, as a share of the text size.
const LETTER_SPACING: f32 = 0.08;

/// Turns a web colour like 0xf2f1ee into what Direct2D wants: red, green and
/// blue as numbers from 0 to 1.
const fn color(hex: u32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((hex >> 16) & 0xff) as f32 / 255.0,
        g: ((hex >> 8) & 0xff) as f32 / 255.0,
        b: (hex & 0xff) as f32 / 255.0,
        a: 1.0,
    }
}

/// Everything needed to draw on one window.
pub struct Painter {
    window: HWND,
    canvas: ID2D1DCRenderTarget,
    // The picture in memory, and the handle used to work with it.
    picture: HBITMAP,
    memory: HDC,
    area: RECT,
    writer: IDWriteFactory5,
    fonts: IDWriteFontCollection1,
    width: f32,
}

impl Painter {
    pub fn new(window: HWND) -> Result<Painter> {
        unsafe {
            let mut area = RECT::default();
            GetClientRect(window, &mut area)?;
            let dpi = GetDpiForWindow(window) as f32;

            // SOFTWARE means the processor does the drawing. For a bar this
            // small that's instant, and it leaves the graphics card to games.
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let canvas = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: dpi,
                dpiY: dpi,
                ..Default::default()
            })?;
            canvas.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

            // Make the blank picture. The minus sign means "first row at the top".
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: area.right,
                    biHeight: -area.bottom,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut pixels = std::ptr::null_mut();
            let picture = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut pixels, None, 0)?;
            let memory = CreateCompatibleDC(None);
            SelectObject(memory, picture.into());
            let writer: IDWriteFactory5 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let fonts = load_font(&writer)?;
            Ok(Painter {
                window,
                canvas,
                picture,
                memory,
                area,
                writer,
                fonts,
                width: area.right as f32 * 96.0 / dpi,
            })
        }
    }

    /// Draws the whole bar. `None` means Spotify isn't open.
    pub fn draw(&self, song: Option<&NowPlaying>) -> Result<()> {
        unsafe {
            self.canvas.BindDC(self.memory, &self.area)?;
            self.canvas.BeginDraw();
            self.canvas.Clear(Some(&BACKGROUND));
            let text = match song {
                Some(song) => self
                    .draw_line(&song.title, 12.0, 4.0, &TEXT)
                    .and_then(|_| self.draw_line(&song.artist, 10.0, 21.0, &MUTED)),
                None => self.draw_line("Spotify is closed", 12.0, 12.0, &MUTED),
            };
            // Always finish the drawing, even if some text failed.
            self.canvas.EndDraw(None, None)?;
            text?;
            self.show()
        }
    }

    /// Hands the finished picture to Windows.
    fn show(&self) -> Result<()> {
        let size = SIZE {
            cx: self.area.right,
            cy: self.area.bottom,
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
            ..Default::default()
        };
        unsafe {
            UpdateLayeredWindow(
                self.window,
                None,
                None,
                Some(&size),
                Some(self.memory),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        }
    }

    /// Draws one line of capitals, ending in "..." if it doesn't fit.
    fn draw_line(&self, text: &str, size: f32, top: f32, color: &D2D1_COLOR_F) -> Result<()> {
        // Windows wants text as a list of 16-bit numbers.
        let letters: Vec<u16> = text.to_uppercase().encode_utf16().collect();
        unsafe {
            let format = self.writer.CreateTextFormat(
                w!("Geist Mono"),
                &self.fonts,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("en-gb"),
            )?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let dots = self.writer.CreateEllipsisTrimmingSign(&format)?;
            let trimming = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                ..Default::default()
            };
            format.SetTrimming(&trimming, &dots)?;

            let layout: IDWriteTextLayout1 = self
                .writer
                .CreateTextLayout(&letters, &format, self.width - PADDING * 2.0, size * 1.5)?
                .cast()?;
            let everything = DWRITE_TEXT_RANGE {
                startPosition: 0,
                length: letters.len() as u32,
            };
            layout.SetCharacterSpacing(0.0, size * LETTER_SPACING, 0.0, everything)?;

            let brush = self.canvas.CreateSolidColorBrush(color, None)?;
            let position = Vector2 { x: PADDING, y: top };
            self.canvas
                .DrawTextLayout(position, &layout, &brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
        Ok(())
    }
}

/// Runs by itself when a Painter is no longer needed, to give the picture's
/// memory back to Windows.
impl Drop for Painter {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.memory);
            let _ = DeleteObject(self.picture.into());
        }
    }
}

/// Makes the font inside our .exe available to DirectWrite.
fn load_font(writer: &IDWriteFactory5) -> Result<IDWriteFontCollection1> {
    unsafe {
        let loader = writer.CreateInMemoryFontFileLoader()?;
        writer.RegisterFontFileLoader(&loader)?;
        let file = loader.CreateInMemoryFontFileReference(
            writer,
            FONT.as_ptr().cast(),
            FONT.len() as u32,
            None,
        )?;
        let builder = writer.CreateFontSetBuilder()?;
        builder.AddFontFile(&file)?;
        writer.CreateFontCollectionFromFontSet(&builder.CreateFontSet()?)
    }
}
