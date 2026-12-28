// Draws the bar's contents, using two drawing tools built into Windows:
// Direct2D for shapes and colours, and DirectWrite for text.
//
// The taskbar hides anything drawn straight into a window on top of it. So we
// draw a picture in memory, then hand Windows the finished picture to show.

use std::cell::OnceCell;

use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory,
    ID2D1Bitmap, ID2D1DCRenderTarget, ID2D1Factory, ID2D1SolidColorBrush,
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
// The part of the progress line that hasn't played yet.
const DIVIDER: D2D1_COLOR_F = color(0x44454b);

const PADDING: f32 = 12.0;
/// Extra space after each letter, as a share of the text size.
const LETTER_SPACING: f32 = 0.08;

// The small brackets in the bar's corners.
const CORNER_LENGTH: f32 = 6.0;
const CORNER_GAP: f32 = 2.0;

/// The gap between the progress line and the corner brackets.
const PROGRESS_GAP: f32 = 5.0;

// The album cover fits just inside the brackets.
const COVER_GAP: f32 = 6.0;
const COVER_SIZE: f32 = 28.0;

// Where the text starts, and the sizes of its two lines.
const TEXT_LEFT: f32 = COVER_GAP + COVER_SIZE + 10.0;
const TITLE_SIZE: f32 = 12.0;
const ARTIST_SIZE: f32 = 10.0;
/// The space between the end of scrolling text and its next copy.
const SCROLL_GAP: f32 = 40.0;

/// How far the cover and text move when the song changes.
const CHANGE_DISTANCE: f32 = 24.0;

/// How much room each button gets. All of it can be clicked.
const BUTTON_WIDTH: f32 = 36.0;
/// The solid block behind the button under the mouse. It's the same size as the
/// cover, so it stays clear of the brackets and the progress line.
const BLOCK_SIZE: f32 = COVER_SIZE;
/// Space after the last button, so its block is as far from the edge as the cover.
const BUTTONS_GAP: f32 = COVER_GAP - (BUTTON_WIDTH - BLOCK_SIZE) / 2.0;
const ICON_SIZE: f32 = 12.0;
const ICON_THICKNESS: f32 = 1.4;

/// The buttons on the bar.
#[derive(Clone, Copy, PartialEq)] // lets us copy and compare them
pub enum Button {
    Previous,
    PlayPause,
    Next,
}

/// Everything on the bar that moves.
pub struct Motion {
    /// How lit up each button is, from 0 to 1.
    pub glow: [f32; BUTTONS.len()],
    /// How far the text has moved to the left, or 0 when it's still.
    pub scroll: f32,
    /// How much of the song has played, from 0 to 1.
    pub progress: Option<f32>,
    /// Set while one song is making way for another.
    pub change: Option<Change>,
}

/// Partway between two songs.
pub struct Change {
    /// How far along we are, from 0 to 1.
    pub done: f32,
    /// Whether we're going to the previous song, not the next one.
    pub backwards: bool,
    /// How far the old song's text had scrolled.
    pub old_scroll: f32,
}

/// The buttons in order, from left to right.
pub const BUTTONS: [Button; 3] = [Button::Previous, Button::PlayPause, Button::Next];

// Each icon is a list of shapes on a 12 by 12 grid, where 0, 0 is the top left.
// A shape is a list of points (x, y) joined by straight lines. If it ends where
// it began, all of its corners come out sharp.
type Shape = &'static [[f32; 2]];
const PREVIOUS_ICON: &[Shape] = &[
    &[[1.5, 1.5], [1.5, 10.5]],
    &[[10.5, 1.5], [4.0, 6.0], [10.5, 10.5], [10.5, 1.5]],
];
const PLAY_ICON: &[Shape] = &[&[[3.0, 1.0], [10.5, 6.0], [3.0, 11.0], [3.0, 1.0]]];
const PAUSE_ICON: &[Shape] = &[&[[3.5, 1.5], [3.5, 10.5]], &[[8.5, 1.5], [8.5, 10.5]]];
const NEXT_ICON: &[Shape] = &[
    &[[1.5, 1.5], [8.0, 6.0], [1.5, 10.5], [1.5, 1.5]],
    &[[10.5, 1.5], [10.5, 10.5]],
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

/// One line of the song's text, worked out once so that drawing it is quick.
struct PreparedLine {
    /// Cut off with "..." if it's too long.
    short: IDWriteTextLayout1,
    /// All of it, for scrolling.
    full: IDWriteTextLayout1,
    /// How far it has to scroll to get back to where it started, or `None` if
    /// it fits.
    distance: Option<f32>,
}

/// A song that's ready to draw.
struct PreparedSong {
    title: PreparedLine,
    artist: PreparedLine,
    cover: Option<ID2D1Bitmap>,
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
    // Makes the icons' shapes.
    factory: ID2D1Factory,
    current: Option<PreparedSong>,
    // The song before, kept only while it slides away.
    old: Option<PreparedSong>,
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

            let (writer, fonts) = text_tools()?;
            let scale = dpi / 96.0;
            Ok(Painter {
                window,
                canvas,
                picture,
                memory,
                area,
                writer,
                fonts,
                factory,
                current: None,
                old: None,
                width: area.right as f32 / scale,
                height: area.bottom as f32 / scale,
                scale,
            })
        }
    }

    /// Gets a new song's text and cover ready. This is the slow part, so it's
    /// done once per song instead of every time we draw.
    pub fn set_song(&mut self, song: Option<&NowPlaying>) -> Result<()> {
        self.current = None;
        if let Some(song) = song {
            self.current = Some(PreparedSong {
                title: self.prepare_line(&song.title, TITLE_SIZE)?,
                artist: self.prepare_line(&song.artist, ARTIST_SIZE)?,
                cover: None,
            });
            // Comes last, so we still have the text if the cover doesn't work.
            if !song.cover.is_empty() {
                let size = (COVER_SIZE * self.scale).round() as u32;
                let cover = cover::load(&self.canvas, &song.cover, size)?;
                if let Some(current) = &mut self.current {
                    current.cover = Some(cover);
                }
            }
        }
        Ok(())
    }

    /// Keeps the current song to one side, so it can slide away.
    pub fn keep_old_song(&mut self) {
        self.old = self.current.take();
    }

    pub fn forget_old_song(&mut self) {
        self.old = None;
    }

    fn prepare_line(&self, text: &str, size: f32) -> Result<PreparedLine> {
        let room = self.buttons_left() - PADDING - TEXT_LEFT;
        // Give it far more room than it needs, to find out its full width.
        let full = self.lay_out(text, size, 10_000.0)?;
        let mut measured = DWRITE_TEXT_METRICS::default();
        unsafe { full.GetMetrics(&mut measured)? };
        let width = measured.widthIncludingTrailingWhitespace;

        Ok(PreparedLine {
            short: self.lay_out(text, size, room)?,
            full,
            distance: (width > room).then_some(width + SCROLL_GAP),
        })
    }

    /// How far the text has to scroll, or `None` if it all fits.
    pub fn scroll_distance(&self) -> Option<f32> {
        let song = self.current.as_ref()?;
        let (title, artist) = (song.title.distance, song.artist.distance);
        // Keep going until the longer one is done. `None` counts as the shortest.
        if title > artist { title } else { artist }
    }

    /// How far from the left the buttons start.
    fn buttons_left(&self) -> f32 {
        self.width - BUTTONS_GAP - BUTTON_WIDTH * BUTTONS.len() as f32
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

    /// Draws the whole bar. `song` is `None` when Spotify isn't open.
    pub fn draw(&self, song: Option<&NowPlaying>, motion: &Motion) -> Result<()> {
        unsafe {
            self.canvas.BindDC(self.memory, &self.area)?;
            self.canvas.BeginDraw();
            self.canvas.Clear(Some(&BACKGROUND));
            let drawn = self.draw_corners().and_then(|_| match song {
                Some(song) => self.draw_song(song, motion),
                None => {
                    self.draw_line("Spotify is closed", 12.0, PADDING, 12.0, self.width, &MUTED)
                }
            });
            // Always finish the drawing, even if part of it failed.
            self.canvas.EndDraw(None, None)?;
            drawn?;
            self.show(None, 1.0)
        }
    }

    /// Draws the panel's picture, ready for `show`.
    pub fn draw_panel(&self) -> Result<()> {
        unsafe {
            self.canvas.BindDC(self.memory, &self.area)?;
            self.canvas.BeginDraw();
            self.canvas.Clear(Some(&BACKGROUND));
            let drawn = self.draw_corners();
            self.canvas.EndDraw(None, None)?;
            drawn
        }
    }

    /// Draws a small bracket in each corner of the window.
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

    fn draw_song(&self, song: &NowPlaying, motion: &Motion) -> Result<()> {
        if let Some(progress) = motion.progress {
            self.draw_progress(progress)?;
        }

        match &motion.change {
            None => self.draw_details(&self.current, 0.0, 1.0, motion.scroll)?,
            Some(change) => {
                // Next moves everything to the left, and previous to the right.
                let way = if change.backwards { 1.0 } else { -1.0 };
                if change.done < 0.5 {
                    // First half: the old song speeds up and fades out.
                    let part = change.done * 2.0;
                    let offset = way * CHANGE_DISTANCE * part * part;
                    self.draw_details(&self.old, offset, 1.0 - part, change.old_scroll)?;
                } else {
                    // Second half: the new one follows it in, and slows down.
                    let left = 2.0 - change.done * 2.0;
                    let offset = -way * CHANGE_DISTANCE * left * left;
                    self.draw_details(&self.current, offset, 1.0 - left, motion.scroll)?;
                }
            }
        }

        let right = self.buttons_left();
        let mut button_left = right;
        for (button, glow) in BUTTONS.into_iter().zip(motion.glow) {
            let icon = match button {
                Button::Previous => PREVIOUS_ICON,
                Button::PlayPause if song.is_playing => PAUSE_ICON,
                Button::PlayPause => PLAY_ICON,
                Button::Next => NEXT_ICON,
            };
            self.draw_button(icon, button_left, glow)?;
            button_left += BUTTON_WIDTH;
        }
        Ok(())
    }

    /// Draws a song's cover, title and artist. `offset` moves them sideways, and
    /// `solid` fades them, from 0 (invisible) to 1.
    fn draw_details(
        &self,
        song: &Option<PreparedSong>,
        offset: f32,
        solid: f32,
        scroll: f32,
    ) -> Result<()> {
        let Some(song) = song else {
            return Ok(());
        };
        // Stay between the bar's left edge and the buttons.
        let area = D2D_RECT_F {
            left: COVER_GAP,
            top: 0.0,
            right: self.buttons_left(),
            bottom: self.height,
        };
        let title_color = D2D1_COLOR_F { a: solid, ..TEXT };
        let artist_color = D2D1_COLOR_F { a: solid, ..MUTED };
        unsafe {
            self.canvas
                .PushAxisAlignedClip(&area, D2D1_ANTIALIAS_MODE_ALIASED);
        }
        let drawn = self
            .draw_cover(&song.cover, offset, solid)
            .and_then(|_| self.draw_prepared(&song.title, offset, 4.0, &title_color, scroll))
            .and_then(|_| self.draw_prepared(&song.artist, offset, 21.0, &artist_color, scroll));
        // Always undo the limit, even if part of the drawing failed.
        unsafe { self.canvas.PopAxisAlignedClip() };
        drawn
    }

    /// Draws a line of the song's text, partway through scrolling if it's too
    /// long. A second copy follows the first, so it runs smoothly back round.
    fn draw_prepared(
        &self,
        line: &PreparedLine,
        offset: f32,
        top: f32,
        color: &D2D1_COLOR_F,
        scroll: f32,
    ) -> Result<()> {
        let distance = line.distance.unwrap_or_default();
        let start = TEXT_LEFT + offset;
        unsafe {
            let brush = self.canvas.CreateSolidColorBrush(color, None)?;
            let draw = |text: &IDWriteTextLayout1, x: f32| {
                let position = Vector2 { x, y: top };
                self.canvas
                    .DrawTextLayout(position, text, &brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            };

            if scroll == 0.0 || scroll >= distance {
                // It fits, hasn't started, or has already gone all the way round.
                draw(&line.short, start);
                return Ok(());
            }

            // Only draw inside this area, so the text slides out of sight at the
            // cover and the buttons instead of running over them.
            let area = D2D_RECT_F {
                left: start,
                top: 0.0,
                right: self.buttons_left() - PADDING,
                bottom: self.height,
            };
            self.canvas
                .PushAxisAlignedClip(&area, D2D1_ANTIALIAS_MODE_ALIASED);
            draw(&line.full, start - scroll);
            draw(&line.full, start - scroll + distance);
            self.canvas.PopAxisAlignedClip();
        }
        Ok(())
    }

    /// Draws the thin line between the two bottom brackets.
    fn draw_progress(&self, progress: f32) -> Result<()> {
        let left = CORNER_GAP + CORNER_LENGTH + PROGRESS_GAP;
        let right = self.width - left;
        let played = left + (right - left) * progress;
        // Level with the bottom of the brackets.
        let y = self.height - CORNER_GAP - 0.5;
        unsafe {
            for (color, from, to) in [(&DIVIDER, left, right), (&TEXT, left, played)] {
                let brush = self.canvas.CreateSolidColorBrush(color, None)?;
                self.canvas.DrawLine(
                    Vector2 { x: from, y },
                    Vector2 { x: to, y },
                    &brush,
                    1.0,
                    None,
                );
            }
        }
        Ok(())
    }

    /// Draws the album cover, or a plain square if there isn't one.
    fn draw_cover(&self, cover: &Option<ID2D1Bitmap>, offset: f32, solid: f32) -> Result<()> {
        let left = COVER_GAP + offset;
        let square = D2D_RECT_F {
            left,
            top: COVER_GAP,
            right: left + COVER_SIZE,
            bottom: COVER_GAP + COVER_SIZE,
        };
        unsafe {
            if let Some(cover) = cover {
                let smooth = D2D1_BITMAP_INTERPOLATION_MODE_LINEAR;
                self.canvas
                    .DrawBitmap(cover, Some(&square), solid, smooth, None);
            } else {
                let color = D2D1_COLOR_F { a: solid, ..PANEL };
                let brush = self.canvas.CreateSolidColorBrush(&color, None)?;
                self.canvas.FillRectangle(&square, &brush);
            }
        }
        Ok(())
    }

    /// Draws one button. With a `glow` of 0 it's a plain icon, with 1 it's a
    /// solid block with a dark icon, and in between it's partway there.
    fn draw_button(&self, icon: &[Shape], left: f32, glow: f32) -> Result<()> {
        unsafe {
            if glow > 0.0 {
                let block_left = left + (BUTTON_WIDTH - BLOCK_SIZE) / 2.0;
                let block_top = (self.height - BLOCK_SIZE) / 2.0;
                let block = D2D_RECT_F {
                    left: block_left,
                    top: block_top,
                    right: block_left + BLOCK_SIZE,
                    bottom: block_top + BLOCK_SIZE,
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
            for shape in icon {
                self.draw_shape(shape, x, y, &brush)?;
            }
        }
        Ok(())
    }

    /// Draws the outline of one shape, with its grid's top left at `x`, `y`.
    fn draw_shape(&self, shape: Shape, x: f32, y: f32, brush: &ID2D1SolidColorBrush) -> Result<()> {
        // `[first, .., last]` looks at both ends of the list at once.
        let [first, .., last] = shape else {
            return Ok(()); // one point isn't enough for a line
        };
        let place = |point: &[f32; 2]| Vector2 {
            x: x + point[0],
            y: y + point[1],
        };
        let end = if first == last {
            D2D1_FIGURE_END_CLOSED
        } else {
            D2D1_FIGURE_END_OPEN
        };
        unsafe {
            let outline = self.factory.CreatePathGeometry()?;
            let pen = outline.Open()?;
            pen.BeginFigure(place(first), D2D1_FIGURE_BEGIN_HOLLOW);
            for point in &shape[1..] {
                pen.AddLine(place(point));
            }
            pen.EndFigure(end);
            pen.Close()?;
            self.canvas
                .DrawGeometry(&outline, brush, ICON_THICKNESS, None);
        }
        Ok(())
    }
    /// Hands the finished picture to Windows. `position` can move the window too,
    /// and `solid` fades it, from 0 (invisible) to 1.
    pub fn show(&self, position: Option<POINT>, solid: f32) -> Result<()> {
        let size = SIZE {
            cx: self.area.right,
            cy: self.area.bottom,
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
