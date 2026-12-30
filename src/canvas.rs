// The drawing tools that the bar and the panel share. They use two parts of
// Windows: Direct2D for shapes and colours, and DirectWrite for text.
//
// The taskbar hides anything drawn straight into a window on top of it. So we
// draw a picture in memory, then hand Windows the finished picture to show.

use std::cell::OnceCell;
use std::ffi::c_void;
use std::ops::Range;

use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES,
    D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE, D2D1_DRAW_TEXT_OPTIONS,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_ROUNDED_RECT, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
    D2D1CreateFactory, ID2D1Bitmap, ID2D1DCRenderTarget, ID2D1Factory,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_DEMI_BOLD, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_HIT_TEST_METRICS,
    DWRITE_LINE_SPACING_METHOD_UNIFORM, DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
    DWriteCreateFactory, IDWriteFactory5, IDWriteFontCollection1, IDWriteTextFormat,
    IDWriteTextLayout1,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC,
    CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, HBITMAP, HDC, SelectObject,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, ULW_ALPHA, UpdateLayeredWindow};
use windows::core::{Interface, Result, w};
use windows_numerics::Vector2;

use crate::colors::{Colors, TEXT, color, fade};
use crate::cover;
use crate::pixels::{Pixel, blend, fill, pixel, put_under};

// The font file is stored inside the .exe, so it doesn't need installing.
static FONT: &[u8] = include_bytes!("../assets/GeistMono-Medium.ttf");

/// How round the corners of covers are, for small ones and big ones. These are
/// Spotify's sizes. Everything else in the app has sharp corners.
pub const SMALL_COVER_RADIUS: f32 = 4.0;
pub const BIG_COVER_RADIUS: f32 = 8.0;

/// Extra space after each letter, as a share of the text size.
const LETTER_SPACING: f32 = 0.08;
/// The space between the end of scrolling text and its next copy.
pub const SCROLL_GAP: f32 = 40.0;
/// How thick the lines of icons are.
const ICON_THICKNESS: f32 = 1.4;

/// The size of longer text, and from one of its lines to the next.
const PARAGRAPH_SIZE: f32 = 11.0;
pub const LINE_HEIGHT: f32 = 18.0;
/// The size of tiny numbers, and how tall their digits end up.
const TINY_SIZE: f32 = 9.0;
pub const DIGIT_HEIGHT: f32 = 7.0;
/// How far down each line the letters stand.
const LETTERS_BOTTOM: f32 = 13.0;

/// Hide what doesn't fit, and draw emoji in colour.
const TEXT_OPTIONS: D2D1_DRAW_TEXT_OPTIONS = D2D1_DRAW_TEXT_OPTIONS(
    D2D1_DRAW_TEXT_OPTIONS_CLIP.0 | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT.0,
);

/// How the glass usually looks through the panel's own colour.
const GLASS_GREY: D2D1_COLOR_F = color(0x646668);

/// A list of points (x, y) joined by straight lines. If it ends where it began,
/// all of its corners come out sharp.
pub type Shape = &'static [[f32; 2]];

/// A rectangle, from its top left corner and its size.
pub const fn area(left: f32, top: f32, width: f32, height: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

/// Where a window's corner brackets go: how far from the edges, and how long.
#[derive(Clone, Copy)]
pub struct Corners {
    pub gap: f32,
    pub length: f32,
}

/// One line of the song's text, worked out once so that drawing it is quick.
pub struct PreparedLine {
    /// Cut off with "..." if it's too long.
    short: IDWriteTextLayout1,
    /// All of it, for scrolling.
    full: IDWriteTextLayout1,
    /// How much space it has.
    room: f32,
    /// How much of that it uses.
    pub width: f32,
    /// How far it has to scroll to get back to where it started, or `None` if
    /// it fits.
    pub distance: Option<f32>,
}

/// Text that carries on over as many lines as it needs.
pub struct Paragraph {
    layout: IDWriteTextLayout1,
    pub width: f32,
    pub height: f32,
}

impl Paragraph {
    /// How far to the right the cursor goes when it's in front of a letter. The
    /// letters are counted the way Windows does: in 16-bit numbers.
    pub fn cursor_at(&self, letter: usize) -> Result<f32> {
        let (mut left, mut top) = (0.0, 0.0);
        let mut found = DWRITE_HIT_TEST_METRICS::default();
        unsafe {
            self.layout.HitTestTextPosition(
                letter as u32,
                false,
                &mut left,
                &mut top,
                &mut found,
            )?;
        }
        Ok(left)
    }
}

/// Text that's already drawn, for rows that move. Emoji and other alphabets take about
/// ten times as long to draw as plain letters, which is too long to do every frame.
pub struct TextPicture {
    bitmap: ID2D1Bitmap,
    // Where it goes, counted from the left of the window and the top of its row.
    space: D2D_RECT_F,
}

/// The picture for one window, and the tools to draw it.
pub struct Canvas {
    window: HWND,
    target: ID2D1DCRenderTarget,
    // The picture in memory, and the handle used to work with it.
    picture: HBITMAP,
    memory: HDC,
    // Where the picture's first pixel is.
    pixels: *const c_void,
    whole: RECT,
    writer: IDWriteFactory5,
    fonts: IDWriteFontCollection1,
    // Makes the icons' shapes.
    factory: ID2D1Factory,
    // The window's size at 100% scaling, and how much bigger it really is.
    pub width: f32,
    pub height: f32,
    pub scale: f32,
    pub colors: Colors,
}

impl Canvas {
    pub fn new(window: HWND, colors: Colors) -> Result<Canvas> {
        unsafe {
            let mut whole = RECT::default();
            GetClientRect(window, &mut whole)?;
            Canvas::with_size(window, whole, GetDpiForWindow(window) as f32, colors)
        }
    }

    /// Makes another canvas of the same size for the same window.
    pub fn another(&self) -> Result<Canvas> {
        Canvas::with_size(self.window, self.whole, self.scale * 96.0, self.colors)
    }

    fn with_size(window: HWND, whole: RECT, dpi: f32, colors: Colors) -> Result<Canvas> {
        unsafe {
            // SOFTWARE means the processor does the drawing. For windows this
            // small that's quick, and it leaves the graphics card to games.
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let target = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: dpi,
                dpiY: dpi,
                ..Default::default()
            })?;
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let (writer, fonts) = text_tools()?;

            // Make the blank picture. The minus sign means "first row at the top".
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: whole.right,
                    biHeight: -whole.bottom,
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

            let scale = dpi / 96.0;
            Ok(Canvas {
                window,
                target,
                picture,
                memory,
                pixels,
                whole,
                writer,
                fonts,
                factory,
                width: whole.right as f32 / scale,
                height: whole.bottom as f32 / scale,
                scale,
                colors,
            })
        }
    }

    /// Starts a new picture, and lets `contents` fill it in.
    pub fn draw(&self, contents: impl FnOnce() -> Result<()>) -> Result<()> {
        self.draw_part(area(0.0, 0.0, self.width, self.height), contents)
    }

    /// Draws one part of the picture again, and leaves the rest as it was.
    pub fn draw_part(&self, part: D2D_RECT_F, contents: impl FnOnce() -> Result<()>) -> Result<()> {
        unsafe {
            self.target.BindDC(self.memory, &self.whole)?;
            self.target.BeginDraw();
            let drawn = self.inside(part, || {
                self.target.Clear(Some(&self.colors.behind));
                contents()
            });
            // Always finish the picture, even if part of it failed.
            self.target.EndDraw(None, None)?;
            drawn
        }
    }

    /// Hands the finished picture to Windows. `position` can move the window too,
    /// and `solid` fades it, from 0 (invisible) to 1. `cut` leaves out that many
    /// pixels on the left and at the top, which makes the window smaller.
    pub fn show(&self, position: Option<POINT>, solid: f32, cut: POINT) -> Result<()> {
        let size = SIZE {
            cx: self.whole.right - cut.x,
            cy: self.whole.bottom - cut.y,
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            SourceConstantAlpha: (solid * 255.0) as u8,
            AlphaFormat: AC_SRC_ALPHA as u8,
            ..Default::default()
        };
        unsafe {
            UpdateLayeredWindow(
                self.window,
                None,
                position.as_ref().map(|position| position as *const POINT),
                Some(&size),
                Some(self.memory),
                Some(&cut),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        }
    }

    /// Hides whatever `contents` draws outside of `area`.
    pub fn inside(&self, area: D2D_RECT_F, contents: impl FnOnce() -> Result<()>) -> Result<()> {
        unsafe {
            self.target
                .PushAxisAlignedClip(&area, D2D1_ANTIALIAS_MODE_ALIASED);
            let drawn = contents();
            // Always undo the limit, even if part of the drawing failed.
            self.target.PopAxisAlignedClip();
            drawn
        }
    }

    /// Fills a rectangle with one colour.
    pub fn fill(&self, area: D2D_RECT_F, color: D2D1_COLOR_F) -> Result<()> {
        unsafe {
            let brush = self.target.CreateSolidColorBrush(&color, None)?;
            self.target.FillRectangle(&area, &brush);
        }
        Ok(())
    }

    /// Draws a thin line around the inside of a rectangle.
    pub fn draw_outline(&self, space: D2D_RECT_F, color: D2D1_COLOR_F) -> Result<()> {
        let (width, height) = (space.right - space.left, space.bottom - space.top);
        for y in [space.top, space.bottom - 1.0] {
            self.fill(area(space.left, y, width, 1.0), color)?;
        }
        // These leave the corners alone, or they'd be drawn twice.
        for x in [space.left, space.right - 1.0] {
            self.fill(area(x, space.top + 1.0, 1.0, height - 2.0), color)?;
        }
        Ok(())
    }

    /// Draws a small bracket in each corner, `gap` away from the edges. `start` is
    /// where the top left is, which is 0, 0 unless part of the picture is cut off.
    pub fn draw_corners(&self, start: (f32, f32), gap: f32, length: f32) -> Result<()> {
        let (left, top) = (start.0 + gap, start.1 + gap);
        let (right, bottom) = (self.width - gap, self.height - gap);
        let space = area(left, top, right - left, bottom - top);
        self.draw_brackets(space, length, TEXT)
    }

    /// Draws a small bracket in each corner of a rectangle.
    pub fn draw_brackets(&self, space: D2D_RECT_F, length: f32, color: D2D1_COLOR_F) -> Result<()> {
        for y in [space.top, space.bottom - 1.0] {
            self.fill(area(space.left, y, length, 1.0), color)?;
            self.fill(area(space.right - length, y, length, 1.0), color)?;
        }
        // These leave the corners alone, or they'd be drawn twice.
        let rest = length - 1.0;
        for x in [space.left, space.right - 1.0] {
            self.fill(area(x, space.top + 1.0, 1.0, rest), color)?;
            self.fill(area(x, space.bottom - length, 1.0, rest), color)?;
        }
        Ok(())
    }

    /// Draws the thin line that shows how much of the song has played.
    pub fn draw_progress(&self, left: f32, right: f32, top: f32, share: f32) -> Result<()> {
        let width = right - left;
        let played = width * share;
        // Side by side, because the line can be see-through.
        self.fill(
            area(left + played, top, width - played, 1.0),
            self.colors.line,
        )?;
        self.fill(area(left, top, played, 1.0), self.colors.text)
    }

    /// Draws an icon's shapes, with the top left of its grid at `x`, `y`.
    pub fn draw_icon(
        &self,
        icon: &[&[[f32; 2]]],
        x: f32,
        y: f32,
        color: D2D1_COLOR_F,
    ) -> Result<()> {
        let place = |point: &[f32; 2]| Vector2 {
            x: x + point[0],
            y: y + point[1],
        };
        unsafe {
            let brush = self.target.CreateSolidColorBrush(&color, None)?;
            for shape in icon {
                // `[first, .., last]` looks at both ends of the list at once.
                let [first, .., last] = shape else {
                    continue; // one point isn't enough for a line
                };
                let end = if first == last {
                    D2D1_FIGURE_END_CLOSED
                } else {
                    D2D1_FIGURE_END_OPEN
                };
                let outline = self.factory.CreatePathGeometry()?;
                let pen = outline.Open()?;
                pen.BeginFigure(place(first), D2D1_FIGURE_BEGIN_HOLLOW);
                for point in &shape[1..] {
                    pen.AddLine(place(point));
                }
                pen.EndFigure(end);
                pen.Close()?;
                self.target
                    .DrawGeometry(&outline, &brush, ICON_THICKNESS, None);
            }
        }
        Ok(())
    }

    /// Reads an album cover, `size` wide, and rounds its corners by `radius`.
    /// `file` is the image file's bytes, or empty if there's no cover.
    pub fn prepare_cover(
        &self,
        file: &[u8],
        size: f32,
        radius: f32,
    ) -> Result<Option<ID2D1Bitmap>> {
        if file.is_empty() {
            return Ok(None);
        }
        let pixels = (size * self.scale).round() as u32;
        let picture = cover::shrink(file, pixels, radius * self.scale)?;
        self.bitmap(&picture, pixels).map(Some)
    }

    /// Draws a cover, or a plain shape of the same size if there isn't one. The
    /// cover's own corners were rounded when it was loaded.
    pub fn draw_cover(
        &self,
        cover: Option<&ID2D1Bitmap>,
        square: D2D_RECT_F,
        radius: f32,
    ) -> Result<()> {
        let Some(cover) = cover else {
            let shape = D2D1_ROUNDED_RECT {
                rect: square,
                radiusX: radius,
                radiusY: radius,
            };
            unsafe {
                let brush = self
                    .target
                    .CreateSolidColorBrush(&self.colors.no_cover, None)?;
                self.target.FillRoundedRectangle(&shape, &brush);
            }
            return Ok(());
        };
        self.draw_bitmap(cover, square, 1.0);
        Ok(())
    }

    pub fn draw_bitmap(&self, bitmap: &ID2D1Bitmap, square: D2D_RECT_F, solid: f32) {
        let smooth = D2D1_BITMAP_INTERPOLATION_MODE_LINEAR;
        unsafe {
            self.target
                .DrawBitmap(bitmap, Some(&square), solid, smooth, None);
        }
    }

    /// Makes something we can draw from the colours of its pixels.
    pub fn bitmap(&self, pixels: &[u8], size: u32) -> Result<ID2D1Bitmap> {
        let shape = D2D_SIZE_U {
            width: size,
            height: size,
        };
        let start = Some(pixels.as_ptr().cast());
        let about = self.about_pixels();
        // Each pixel takes 4 bytes.
        unsafe { self.target.CreateBitmap(shape, start, size * 4, &about) }
    }

    /// Draws another canvas's whole picture on this one. They have to be the same
    /// size.
    pub fn draw_canvas(&self, other: &Canvas, solid: f32) -> Result<()> {
        let size = D2D_SIZE_U {
            width: other.whole.right as u32,
            height: other.whole.bottom as u32,
        };
        let row = size.width * 4;
        let picture = unsafe {
            // Make sure that Windows has finished drawing it.
            let _ = GdiFlush();
            self.target
                .CreateBitmap(size, Some(other.pixels), row, &self.about_pixels())?
        };
        let everything = area(0.0, 0.0, self.width, self.height);
        self.draw_bitmap(&picture, everything, solid);
        Ok(())
    }

    /// Describes our kind of pixels to Direct2D.
    fn about_pixels(&self) -> D2D1_BITMAP_PROPERTIES {
        D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0 * self.scale,
            dpiY: 96.0 * self.scale,
        }
    }

    /// Gets a line of text ready, which has to fit in `room` or else scroll.
    pub fn prepare_line(&self, text: &str, size: f32, room: f32) -> Result<PreparedLine> {
        // Give it far more room than it needs, to find out its full width.
        let full = self.lay_out(text, size, 10_000.0)?;
        let width = width_of(&full)?;
        Ok(PreparedLine {
            short: self.lay_out(text, size, room)?,
            full,
            room,
            width: width.min(room),
            distance: (width > room).then_some(width + SCROLL_GAP),
        })
    }

    /// Draws a line of the song's text, partway through scrolling if it's too
    /// long. A second copy follows the first, so it runs smoothly back round.
    pub fn draw_prepared(
        &self,
        line: &PreparedLine,
        left: f32,
        top: f32,
        color: D2D1_COLOR_F,
        scroll: f32,
    ) -> Result<()> {
        let distance = line.distance.unwrap_or_default();
        if scroll == 0.0 || scroll >= distance {
            // It fits, hasn't started, or has already gone all the way round.
            return self.draw_layout(&line.short, left, top, color);
        }
        // The text slides out of sight at both ends of its space.
        self.inside(area(left, 0.0, line.room, self.height), || {
            self.draw_layout(&line.full, left - scroll, top, color)?;
            self.draw_layout(&line.full, left - scroll + distance, top, color)
        })
    }

    /// Gets longer text ready, starting a new line whenever `room` runs out.
    pub fn prepare_paragraph(&self, text: &str, room: f32, capitals: bool) -> Result<Paragraph> {
        let text = if capitals {
            text.to_uppercase()
        } else {
            text.to_string()
        };
        let format = self.text_format(PARAGRAPH_SIZE)?;
        unsafe { format.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)? };
        keep_lines_even(&format)?;
        // Things you copy look more familiar without the extra space.
        let spacing = if capitals {
            PARAGRAPH_SIZE * LETTER_SPACING
        } else {
            0.0
        };
        let layout = self.place_letters(&text, &format, PARAGRAPH_SIZE, room, spacing)?;
        let measured = measure(&layout)?;
        // Make room for every line, because anything outside gets hidden.
        unsafe { layout.SetMaxHeight(measured.height)? };
        Ok(Paragraph {
            layout,
            // The space after the last letter doesn't count.
            width: (measured.width - spacing).max(0.0),
            height: measured.height,
        })
    }

    /// Gets one line of small text ready. If it's wider than `room`, it gets cut
    /// off with "..." at the end.
    pub fn prepare_row(&self, text: &str, room: f32) -> Result<Paragraph> {
        let format = self.text_format(PARAGRAPH_SIZE)?;
        self.cut_off(&format)?;
        keep_lines_even(&format)?;
        let spacing = PARAGRAPH_SIZE * LETTER_SPACING;
        let text = text.to_uppercase();
        let layout = self.place_letters(&text, &format, PARAGRAPH_SIZE, room, spacing)?;
        let measured = measure(&layout)?;
        unsafe { layout.SetMaxHeight(LINE_HEIGHT)? };
        Ok(Paragraph {
            layout,
            // Counts a space at the end too, so the typing marker moves past it.
            width: measured.widthIncludingTrailingWhitespace,
            height: LINE_HEIGHT,
        })
    }

    /// Draws a row's text once, to keep. `left` is where it goes in the window, and
    /// `down` is how far below the top of its row.
    pub fn picture_of(&self, text: &Paragraph, left: f32, down: f32) -> Result<TextPicture> {
        // Start and end on whole pixels, so that it stays sharp.
        let start = (left * self.scale).floor();
        let width = ((left + text.width) * self.scale).ceil() - start;
        let height = ((down + text.height) * self.scale).ceil();
        let size = D2D_SIZE_U {
            width: width.max(1.0) as u32,
            height: height as u32,
        };
        let size_here = D2D_SIZE_F {
            width: size.width as f32 / self.scale,
            height: size.height as f32 / self.scale,
        };
        unsafe {
            let paper = self.target.CreateCompatibleRenderTarget(
                Some(&size_here),
                Some(&size),
                None,
                D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE,
            )?;
            paper.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = paper.CreateSolidColorBrush(&TEXT, None)?;
            let place = Vector2 {
                x: left - start / self.scale,
                y: down,
            };
            paper.BeginDraw();
            paper.Clear(None);
            paper.DrawTextLayout(place, &text.layout, &brush, TEXT_OPTIONS);
            paper.EndDraw(None, None)?;
            Ok(TextPicture {
                bitmap: paper.GetBitmap()?,
                space: area(start / self.scale, 0.0, size_here.width, size_here.height),
            })
        }
    }

    /// Draws that again, in the row that starts at `top`.
    pub fn draw_text_picture(&self, picture: &TextPicture, top: f32, solid: f32) {
        let mut space = picture.space;
        space.top += top;
        space.bottom += top;
        self.draw_bitmap(&picture.bitmap, space, solid);
    }

    /// Draws longer text, or a row's.
    pub fn draw_paragraph(
        &self,
        text: &Paragraph,
        left: f32,
        top: f32,
        color: D2D1_COLOR_F,
    ) -> Result<()> {
        self.draw_layout(&text.layout, left, top, color)
    }

    /// Draws a short piece of text that doesn't need to scroll.
    pub fn draw_text(
        &self,
        text: &str,
        size: f32,
        left: f32,
        top: f32,
        color: D2D1_COLOR_F,
    ) -> Result<()> {
        let layout = self.lay_out(text, size, self.width - left)?;
        self.draw_layout(&layout, left, top, color)
    }

    /// The same, but ending at `right` instead of starting at `left`.
    pub fn draw_text_right(
        &self,
        text: &str,
        size: f32,
        right: f32,
        top: f32,
        color: D2D1_COLOR_F,
    ) -> Result<()> {
        let layout = self.lay_out(text, size, right)?;
        // The space after the last letter doesn't count.
        let width = width_of(&layout)? - size * LETTER_SPACING;
        self.draw_layout(&layout, right - width, top, color)
    }

    /// Draws a tiny number with its middle at `middle`. This uses Windows' own
    /// font, because ours is too wide and gets blurry at this size.
    pub fn draw_tiny_number(
        &self,
        number: &str,
        middle: f32,
        top: f32,
        color: D2D1_COLOR_F,
    ) -> Result<()> {
        // How far down the bottom of the digits is, with some room above them.
        let bottom = DIGIT_HEIGHT + 3.0;
        let format = unsafe {
            let format = self.writer.CreateTextFormat(
                w!("Segoe UI"),
                None, // look for it in Windows' fonts
                DWRITE_FONT_WEIGHT_DEMI_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                TINY_SIZE,
                w!("en-gb"),
            )?;
            format.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, 12.0, bottom)?;
            format
        };
        let layout = self.place_letters(number, &format, TINY_SIZE, self.width, 0.0)?;
        // Start on a whole pixel, so that it doesn't get any blurrier.
        let left = (middle - width_of(&layout)? / 2.0).round();
        self.draw_layout(&layout, left, top + DIGIT_HEIGHT - bottom, color)
    }

    fn draw_layout(
        &self,
        layout: &IDWriteTextLayout1,
        x: f32,
        y: f32,
        color: D2D1_COLOR_F,
    ) -> Result<()> {
        unsafe {
            let brush = self.target.CreateSolidColorBrush(&color, None)?;
            let position = Vector2 { x, y };
            self.target
                .DrawTextLayout(position, layout, &brush, TEXT_OPTIONS);
        }
        Ok(())
    }

    /// Works out where each letter goes, in capitals. Text that's wider than
    /// `room` gets cut off with "..." at the end.
    fn lay_out(&self, text: &str, size: f32, room: f32) -> Result<IDWriteTextLayout1> {
        let format = self.text_format(size)?;
        self.cut_off(&format)?;
        let spacing = size * LETTER_SPACING;
        self.place_letters(&text.to_uppercase(), &format, size, room, spacing)
    }

    /// Keeps text on one line, with "..." where it doesn't fit.
    fn cut_off(&self, format: &IDWriteTextFormat) -> Result<()> {
        unsafe {
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let dots = self.writer.CreateEllipsisTrimmingSign(format)?;
            let trimming = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                ..Default::default()
            };
            format.SetTrimming(&trimming, &dots)
        }
    }

    /// Our font, at this size.
    fn text_format(&self, size: f32) -> Result<IDWriteTextFormat> {
        unsafe {
            self.writer.CreateTextFormat(
                w!("Geist Mono"),
                &self.fonts,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("en-gb"),
            )
        }
    }

    /// Sets out text in a font, with this much extra space after each letter.
    fn place_letters(
        &self,
        text: &str,
        format: &IDWriteTextFormat,
        size: f32,
        room: f32,
        spacing: f32,
    ) -> Result<IDWriteTextLayout1> {
        // Windows wants text as a list of 16-bit numbers.
        let letters: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let layout: IDWriteTextLayout1 = self
                .writer
                .CreateTextLayout(&letters, format, room, size * 1.5)?
                .cast()?;
            let everything = DWRITE_TEXT_RANGE {
                startPosition: 0,
                length: letters.len() as u32,
            };
            layout.SetCharacterSpacing(0.0, spacing, 0.0, everything)?;
            Ok(layout)
        }
    }

    /// The picture's pixels, row by row from the top left. Each one is blue, green,
    /// red and how solid it is.
    fn pixels(&self) -> &[Pixel] {
        unsafe {
            // Make sure that Windows has finished drawing it.
            let _ = GdiFlush();
            std::slice::from_raw_parts(self.pixels.cast(), self.columns() * self.rows())
        }
    }

    fn pixels_mut(&mut self) -> &mut [Pixel] {
        let count = self.columns() * self.rows();
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts_mut(self.pixels.cast_mut().cast(), count)
        }
    }

    fn columns(&self) -> usize {
        self.whole.right as usize
    }

    fn rows(&self) -> usize {
        self.whole.bottom as usize
    }

    /// Turns a size at 100% scaling into real pixels.
    fn real(&self, size: f32) -> usize {
        (size * self.scale).round() as usize
    }

    /// Keeps a copy of the left of the picture, `width` wide, for `slide_left`.
    pub fn copy_left(&self, width: f32) -> Vec<Pixel> {
        let width = self.real(width);
        let rows = self.pixels().chunks_exact(self.columns());
        rows.flat_map(|row| &row[..width]).copied().collect()
    }

    /// Draws one step of the left side sliding: the copy from earlier, faded, with the
    /// two brackets that move along. `cut` is how many pixels aren't in sight.
    pub fn slide_left(&mut self, copy: &[Pixel], cut: i32, solid: f32, corners: Corners) {
        let (columns, rows) = (self.columns(), self.rows());
        let (width, cut) = (copy.len() / rows, cut as usize);
        let (gap, length, thin) = self.real_corners(corners);
        let behind = pixel(self.colors.behind);
        let pixels = self.pixels_mut();
        for (to, from) in pixels
            .chunks_exact_mut(columns)
            .zip(copy.chunks_exact(width))
        {
            blend(&mut to[cut..width], &from[cut..], behind, solid);
        }
        let left = cut + gap;
        let mut fill = |x: Range<usize>, y: Range<usize>| fill(pixels, columns, x, y);
        for y in [gap, rows - gap - thin] {
            fill(left..left + length, y..y + thin);
        }
        for y in [gap, rows - gap - length] {
            fill(left..left + thin, y..y + length);
        }
    }

    /// Draws one step of growing upwards: the `finished` picture without its top, and
    /// with the top brackets on the edge where it starts now. `solid` fades what's on
    /// it. `held_back` is how many rows at the top may have no glass behind them.
    pub fn grow(
        &mut self,
        finished: &Canvas,
        cut: POINT,
        solid: f32,
        held_back: f32,
        corners: Corners,
    ) {
        let (columns, rows) = (self.columns(), self.rows());
        let (left, top) = (cut.x as usize, cut.y as usize);
        let (gap, length, thin) = self.real_corners(corners);
        let behind = pixel(self.colors.behind);
        // These get a grey that looks like the glass. It fades away as they do.
        let grey = pixel(fade(GLASS_GREY, (held_back / 3.0).min(1.0) * 0.8));
        let grey_end = if held_back > 0.0 {
            top + self.real(held_back + 2.0)
        } else {
            top
        };
        let from = finished.pixels();
        let to = self.pixels_mut();
        for y in top..rows {
            let row = y * columns + left..(y + 1) * columns;
            if y < gap + length {
                // Only the finished picture's own brackets are up here.
                to[row.clone()].fill(behind);
            } else {
                blend(&mut to[row.clone()], &from[row.clone()], behind, solid);
            }
            if y < grey_end {
                for pixel in &mut to[row] {
                    put_under(pixel, grey);
                }
            }
        }
        let right = columns - gap;
        let bottom = rows - gap;
        // Near the start, there isn't room for all of it yet.
        let mut fill = |x: Range<usize>, y: Range<usize>| {
            fill(to, columns, x, y.start.max(top)..y.end.min(rows));
        };
        for y in [top + gap, bottom - thin] {
            fill(left + gap..left + gap + length, y..y + thin);
            fill(right - length..right, y..y + thin);
        }
        for x in [left + gap, right - thin] {
            fill(x..x + thin, top + gap..top + gap + length);
            fill(x..x + thin, bottom - length..bottom);
        }
    }

    /// The brackets' gap, length and thickness in real pixels.
    fn real_corners(&self, corners: Corners) -> (usize, usize, usize) {
        let thin = self.real(1.0).max(1);
        (self.real(corners.gap), self.real(corners.length), thin)
    }
}

/// Runs by itself when a Canvas is no longer needed, to give the picture's
/// memory back to Windows.
impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.memory);
            let _ = DeleteObject(self.picture.into());
        }
    }
}

/// Makes every line the same height, even with emoji in it.
fn keep_lines_even(format: &IDWriteTextFormat) -> Result<()> {
    let method = DWRITE_LINE_SPACING_METHOD_UNIFORM;
    unsafe { format.SetLineSpacing(method, LINE_HEIGHT, LETTERS_BOTTOM) }
}

fn measure(layout: &IDWriteTextLayout1) -> Result<DWRITE_TEXT_METRICS> {
    let mut measured = DWRITE_TEXT_METRICS::default();
    unsafe { layout.GetMetrics(&mut measured)? };
    Ok(measured)
}

/// How wide the text is, with the space after its last letter.
fn width_of(layout: &IDWriteTextLayout1) -> Result<f32> {
    Ok(measure(layout)?.widthIncludingTrailingWhitespace)
}

/// What we need for writing text: DirectWrite itself, and our font.
type TextTools = (IDWriteFactory5, IDWriteFontCollection1);

thread_local! {
    // Empty until it's first needed. The bar and the panel share it, so opening
    // the panel doesn't load the font again.
    static TEXT_TOOLS: OnceCell<TextTools> = const { OnceCell::new() };
}

fn text_tools() -> Result<TextTools> {
    TEXT_TOOLS.with(|tools| {
        if let Some(tools) = tools.get() {
            return Ok(tools.clone()); // only copies the links, not the font
        }
        let writer: IDWriteFactory5 = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let fonts = load_font(&writer)?;
        Ok(tools.get_or_init(|| (writer, fonts)).clone())
    })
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
