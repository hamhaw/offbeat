// Draws the bar's contents, using two drawing tools built into Windows:
// Direct2D for shapes and colours, and DirectWrite for text.
//
// The taskbar hides anything drawn straight into a window on top of it. So we
// draw a picture in memory, then hand Windows the finished picture to show.

use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_CAP_STYLE_ROUND,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_STROKE_STYLE_PROPERTIES,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1Bitmap, ID2D1DCRenderTarget,
    ID2D1Factory, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE, DWRITE_TRIMMING,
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

use crate::cover;
use crate::media::NowPlaying;

// The font file is stored inside the .exe, so it doesn't need installing.
static FONT: &[u8] = include_bytes!("../assets/GeistMono-Medium.ttf");

const BACKGROUND: D2D1_COLOR_F = color(0x121316);
const TEXT: D2D1_COLOR_F = color(0xf2f1ee);
const MUTED: D2D1_COLOR_F = color(0xa3a29f);
// Shown in place of a missing cover.
const PANEL: D2D1_COLOR_F = color(0x1d1e22);

const PADDING: f32 = 12.0;
/// Extra space after each letter, as a share of the text size.
const LETTER_SPACING: f32 = 0.08;

// The small brackets in the bar's corners.
const CORNER_LENGTH: f32 = 6.0;
const CORNER_GAP: f32 = 2.0;

// The album cover fits just inside the brackets.
const COVER_GAP: f32 = 6.0;
const COVER_SIZE: f32 = 28.0;

// Where the text starts, and the sizes of its two lines.
const TEXT_LEFT: f32 = COVER_GAP + COVER_SIZE + 10.0;
const TITLE_SIZE: f32 = 12.0;
const ARTIST_SIZE: f32 = 10.0;
/// The space between the end of scrolling text and its next copy.
const SCROLL_GAP: f32 = 40.0;

const BUTTON_WIDTH: f32 = 36.0;
const ICON_SIZE: f32 = 12.0;
const ICON_THICKNESS: f32 = 1.4;

/// The buttons on the bar.
#[derive(Clone, Copy, PartialEq)] // lets us copy and compare them
pub enum Button {
    Previous,
    PlayPause,
    Next,
}

/// The buttons in order, from left to right.
pub const BUTTONS: [Button; 3] = [Button::Previous, Button::PlayPause, Button::Next];

// Each icon is a list of straight lines on a 12 by 12 grid, where 0, 0 is the
// top left. One line is: from x, from y, to x, to y.
type Line = [f32; 4];
const PREVIOUS_ICON: &[Line] = &[
    [1.5, 1.5, 1.5, 10.5],
    [10.5, 1.5, 4.0, 6.0],
    [4.0, 6.0, 10.5, 10.5],
    [10.5, 10.5, 10.5, 1.5],
];
const PLAY_ICON: &[Line] = &[
    [3.0, 1.0, 10.5, 6.0],
    [10.5, 6.0, 3.0, 11.0],
    [3.0, 11.0, 3.0, 1.0],
];
const PAUSE_ICON: &[Line] = &[[3.5, 1.5, 3.5, 10.5], [8.5, 1.5, 8.5, 10.5]];
const NEXT_ICON: &[Line] = &[
    [1.5, 1.5, 8.0, 6.0],
    [8.0, 6.0, 1.5, 10.5],
    [1.5, 10.5, 1.5, 1.5],
    [10.5, 1.5, 10.5, 10.5],
];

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

/// Mixes two colours. An `amount` of 0 gives the first, and 1 gives the second.
fn mix(first: &D2D1_COLOR_F, second: &D2D1_COLOR_F, amount: f32) -> D2D1_COLOR_F {
    let blend = |a: f32, b: f32| a + (b - a) * amount;
    D2D1_COLOR_F {
        r: blend(first.r, second.r),
        g: blend(first.g, second.g),
        b: blend(first.b, second.b),
        a: blend(first.a, second.a),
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
    // Gives the icons' lines rounded ends, so their corners join neatly.
    round_ends: ID2D1StrokeStyle,
    cover: Option<ID2D1Bitmap>,
    // The bar's size at 100% scaling, and how much bigger it really is.
    width: f32,
    height: f32,
    scale: f32,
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

            let ends = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                ..Default::default()
            };
            let round_ends = factory.CreateStrokeStyle(&ends, None)?;

            let writer: IDWriteFactory5 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let fonts = load_font(&writer)?;
            let scale = dpi / 96.0;
            Ok(Painter {
                window,
                canvas,
                picture,
                memory,
                area,
                writer,
                fonts,
                round_ends,
                cover: None,
                width: area.right as f32 / scale,
                height: area.bottom as f32 / scale,
                scale,
            })
        }
    }

    /// Prepares a new album cover, so it's ready each time we draw. `file` is
    /// the image file's bytes, or empty if there's no cover.
    pub fn set_cover(&mut self, file: &[u8]) -> Result<()> {
        self.cover = None;
        if !file.is_empty() {
            let size = (COVER_SIZE * self.scale).round() as u32;
            self.cover = Some(cover::load(&self.canvas, file, size)?);
        }
        Ok(())
    }

    /// How far from the left the buttons start.
    fn buttons_left(&self) -> f32 {
        self.width - BUTTON_WIDTH * BUTTONS.len() as f32
    }

    /// Works out which button is at this spot, if any. `x` is in real pixels.
    pub fn button_at(&self, x: i32) -> Option<Button> {
        let from_first = x as f32 / self.scale - self.buttons_left();
        if from_first < 0.0 {
            return None; // over the text
        }
        // For example 50 / 36 is 1.4, which becomes 1: the second button.
        let index = (from_first / BUTTON_WIDTH) as usize;
        BUTTONS.get(index).copied()
    }

    /// Draws the whole bar. `song` is `None` when Spotify isn't open, and
    /// `glow` is how lit up each button is, from 0 to 1. `scroll` is how far the
    /// text has moved to the left, or 0 when it's still.
    pub fn draw(&self, song: Option<&NowPlaying>, glow: &[f32; 3], scroll: f32) -> Result<()> {
        unsafe {
            self.canvas.BindDC(self.memory, &self.area)?;
            self.canvas.BeginDraw();
            self.canvas.Clear(Some(&BACKGROUND));
            let drawn = self.draw_corners().and_then(|_| match song {
                Some(song) => self.draw_song(song, glow, scroll),
                None => {
                    self.draw_line("Spotify is closed", 12.0, PADDING, 12.0, self.width, &MUTED)
                }
            });
            // Always finish the drawing, even if part of it failed.
            self.canvas.EndDraw(None, None)?;
            drawn?;
            self.show()
        }
    }

    /// Draws a small bracket in each corner of the bar.
    fn draw_corners(&self) -> Result<()> {
        // Lines are drawn around their middle, so half a pixel keeps them sharp.
        let near = CORNER_GAP + 0.5;
        unsafe {
            let brush = self.canvas.CreateSolidColorBrush(&TEXT, None)?;
            // `in_x` and `in_y` say which way is towards the middle of the bar.
            for (x, in_x) in [(near, 1.0), (self.width - near, -1.0)] {
                for (y, in_y) in [(near, 1.0), (self.height - near, -1.0)] {
                    // Start slightly outside, so the two lines meet in a neat corner.
                    let across = (x - 0.5 * in_x, x + CORNER_LENGTH * in_x);
                    self.canvas.DrawLine(
                        Vector2 { x: across.0, y },
                        Vector2 { x: across.1, y },
                        &brush,
                        1.0,
                        None,
                    );
                    self.canvas.DrawLine(
                        Vector2 { x, y },
                        Vector2 {
                            x,
                            y: y + CORNER_LENGTH * in_y,
                        },
                        &brush,
                        1.0,
                        None,
                    );
                }
            }
        }
        Ok(())
    }

    fn draw_song(&self, song: &NowPlaying, glow: &[f32; 3], scroll: f32) -> Result<()> {
        self.draw_cover()?;

        // The text goes between the cover and the buttons.
        self.draw_scrolling(&song.title, TITLE_SIZE, 4.0, &TEXT, scroll)?;
        self.draw_scrolling(&song.artist, ARTIST_SIZE, 21.0, &MUTED, scroll)?;

        let right = self.buttons_left();
        let mut button_left = right;
        for (button, glow) in BUTTONS.into_iter().zip(glow) {
            let icon = match button {
                Button::Previous => PREVIOUS_ICON,
                Button::PlayPause if song.is_playing => PAUSE_ICON,
                Button::PlayPause => PLAY_ICON,
                Button::Next => NEXT_ICON,
            };
            self.draw_button(icon, button_left, *glow)?;
            button_left += BUTTON_WIDTH;
        }
        Ok(())
    }

    /// How far this song's text has to scroll to get back to where it started,
    /// or `None` if it all fits.
    pub fn scroll_distance(&self, song: &NowPlaying) -> Result<Option<f32>> {
        let title = self.line_distance(&song.title, TITLE_SIZE)?;
        let artist = self.line_distance(&song.artist, ARTIST_SIZE)?;
        // Keep going until the longer one is done. `None` counts as the shortest.
        Ok(if title > artist { title } else { artist })
    }

    /// The same, for one line of text.
    fn line_distance(&self, text: &str, size: f32) -> Result<Option<f32>> {
        let room = self.buttons_left() - PADDING - TEXT_LEFT;
        let mut measured = DWRITE_TEXT_METRICS::default();
        unsafe {
            // Lay it out with far more room than it needs, to get its full width.
            self.lay_out(text, size, 10_000.0)?
                .GetMetrics(&mut measured)?;
        }
        let width = measured.widthIncludingTrailingWhitespace;
        Ok((width > room).then_some(width + SCROLL_GAP))
    }

    /// Draws a line of the song's text, partway through scrolling if it's too
    /// long. A second copy follows the first, so it runs smoothly back round.
    fn draw_scrolling(
        &self,
        text: &str,
        size: f32,
        top: f32,
        color: &D2D1_COLOR_F,
        scroll: f32,
    ) -> Result<()> {
        let distance = self.line_distance(text, size)?.unwrap_or_default();
        if scroll == 0.0 || scroll >= distance {
            // It fits, hasn't started, or has already gone all the way round.
            return self.draw_line(text, size, TEXT_LEFT, top, self.buttons_left(), color);
        }

        let layout = self.lay_out(text, size, 10_000.0)?;
        // Only draw inside this area, so the text slides out of sight at the
        // cover and the buttons instead of running over them.
        let area = D2D_RECT_F {
            left: TEXT_LEFT,
            top: 0.0,
            right: self.buttons_left() - PADDING,
            bottom: self.height,
        };
        unsafe {
            let brush = self.canvas.CreateSolidColorBrush(color, None)?;
            self.canvas
                .PushAxisAlignedClip(&area, D2D1_ANTIALIAS_MODE_ALIASED);
            for x in [TEXT_LEFT - scroll, TEXT_LEFT - scroll + distance] {
                let position = Vector2 { x, y: top };
                self.canvas
                    .DrawTextLayout(position, &layout, &brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
            self.canvas.PopAxisAlignedClip();
        }
        Ok(())
    }

    /// Draws the album cover, or a plain square if there isn't one.
    fn draw_cover(&self) -> Result<()> {
        let square = D2D_RECT_F {
            left: COVER_GAP,
            top: COVER_GAP,
            right: COVER_GAP + COVER_SIZE,
            bottom: COVER_GAP + COVER_SIZE,
        };
        unsafe {
            if let Some(cover) = &self.cover {
                let smooth = D2D1_BITMAP_INTERPOLATION_MODE_LINEAR;
                self.canvas
                    .DrawBitmap(cover, Some(&square), 1.0, smooth, None);
            } else {
                let brush = self.canvas.CreateSolidColorBrush(&PANEL, None)?;
                self.canvas.FillRectangle(&square, &brush);
            }
        }
        Ok(())
    }

    /// Draws one button. With a `glow` of 0 it's a plain icon, with 1 it's a
    /// solid block with a dark icon, and in between it's partway there.
    fn draw_button(&self, icon: &[Line], left: f32, glow: f32) -> Result<()> {
        unsafe {
            if glow > 0.0 {
                let block = D2D_RECT_F {
                    left,
                    top: 0.0,
                    right: left + BUTTON_WIDTH,
                    bottom: self.height,
                };
                // `a` is how solid the colour is, so the block fades in.
                let color = D2D1_COLOR_F { a: glow, ..TEXT };
                let brush = self.canvas.CreateSolidColorBrush(&color, None)?;
                self.canvas.FillRectangle(&block, &brush);
            }

            let color = mix(&TEXT, &BACKGROUND, glow);
            let brush = self.canvas.CreateSolidColorBrush(&color, None)?;
            // Put the icon in the middle of the button.
            let x = left + (BUTTON_WIDTH - ICON_SIZE) / 2.0;
            let y = (self.height - ICON_SIZE) / 2.0;
            for [from_x, from_y, to_x, to_y] in icon {
                self.canvas.DrawLine(
                    Vector2 {
                        x: x + from_x,
                        y: y + from_y,
                    },
                    Vector2 {
                        x: x + to_x,
                        y: y + to_y,
                    },
                    &brush,
                    ICON_THICKNESS,
                    &self.round_ends,
                );
            }
        }
        Ok(())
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

    /// Draws one line of capitals between `left` and `right`, ending in "..."
    /// if it doesn't fit.
    fn draw_line(
        &self,
        text: &str,
        size: f32,
        left: f32,
        top: f32,
        right: f32,
        color: &D2D1_COLOR_F,
    ) -> Result<()> {
        let layout = self.lay_out(text, size, right - left - PADDING)?;
        unsafe {
            let brush = self.canvas.CreateSolidColorBrush(color, None)?;
            let position = Vector2 { x: left, y: top };
            self.canvas
                .DrawTextLayout(position, &layout, &brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
        Ok(())
    }

    /// Works out where each letter goes, in capitals. Text that's wider than
    /// `room` gets cut off with "..." at the end.
    fn lay_out(&self, text: &str, size: f32, room: f32) -> Result<IDWriteTextLayout1> {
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
                .CreateTextLayout(&letters, &format, room, size * 1.5)?
                .cast()?;
            let everything = DWRITE_TEXT_RANGE {
                startPosition: 0,
                length: letters.len() as u32,
            };
            layout.SetCharacterSpacing(0.0, size * LETTER_SPACING, 0.0, everything)?;
            Ok(layout)
        }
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
