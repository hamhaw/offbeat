// Draws the bar's contents. The tools it uses are in canvas.rs.

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::core::Result;

use crate::buttons::{BLOCK_SIZE, Button, draw_button};
use crate::canvas::{Canvas, PreparedLine, SMALL_COVER_RADIUS, area};
use crate::colors::{CLASSIC, Colors, ON_DARK, ON_LIGHT, TEXT, fade};
use crate::media::{NowPlaying, Played};
use crate::settings;

const PADDING: f32 = 12.0;

// The small brackets in the Classic bar's corners.
const CORNER_LENGTH: f32 = 7.0;
const CORNER_GAP: f32 = 2.0;

/// How big the bar is when it starts opening: just enough for the four brackets.
const SMALLEST_WIDTH: f32 = 14.0;
const SMALLEST_HEIGHT: f32 = 16.0;

/// How far the progress line is from the bottom, which is level with the brackets.
const PROGRESS_GAP: f32 = 2.0;
/// The gap between that line and the brackets, if there are any.
const BRACKET_ROOM: f32 = 4.0;

// The album cover, and how far it is from the edges.
const COVER_GAP: f32 = 6.0;
const COVER_SIZE: f32 = 28.0;

// Where the text starts, and the sizes of its two lines.
const TEXT_LEFT: f32 = COVER_GAP + COVER_SIZE + 10.0;
const TITLE_SIZE: f32 = 12.0;
const ARTIST_SIZE: f32 = 10.0;

/// How far the text moves when the song changes. The cover stays where it is, as
/// Spotify doesn't want covers animated.
const CHANGE_DISTANCE: f32 = 24.0;

/// How much room each button gets. All of it can be clicked.
const BUTTON_WIDTH: f32 = 36.0;
/// Space after the last button, so its block is as far from the edge as the cover.
const BUTTONS_GAP: f32 = COVER_GAP - (BUTTON_WIDTH - BLOCK_SIZE) / 2.0;

/// The bar's buttons in order, from left to right.
pub const BUTTONS: [Button; 3] = [Button::Previous, Button::PlayPause, Button::Next];

/// Turns steady movement into one that starts quickly and slows down towards the
/// end, which looks smoother. Both go from 0 to 1.
pub fn ease(done: f32) -> f32 {
    1.0 - (1.0 - done).powi(3)
}

/// Everything on the bar that moves.
pub struct Motion {
    /// How lit up each button is, from 0 to 1.
    pub glow: [f32; BUTTONS.len()],
    /// How far the text has moved to the left, or 0 when it's still.
    pub scroll: f32,
    /// How much of the song has played.
    pub progress: Option<Played>,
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

/// Which song to draw during a change, and how.
pub struct Part {
    pub is_old: bool,
    /// How far to move it sideways.
    pub offset: f32,
    /// How visible it is, from 0 to 1.
    pub solid: f32,
}

impl Change {
    pub fn part(&self) -> Part {
        // Next moves everything to the left, and previous to the right.
        let way = if self.backwards { 1.0 } else { -1.0 };
        if self.done < 0.5 {
            // First half: the old song speeds up and fades out.
            let gone = self.done * 2.0;
            Part {
                is_old: true,
                offset: way * CHANGE_DISTANCE * gone * gone,
                solid: 1.0 - gone,
            }
        } else {
            // Second half: the new one follows it in, and slows down.
            let left = 2.0 - self.done * 2.0;
            Part {
                is_old: false,
                offset: -way * CHANGE_DISTANCE * left * left,
                solid: 1.0 - left,
            }
        }
    }
}

/// A song that's ready to draw.
struct PreparedSong {
    title: PreparedLine,
    artist: PreparedLine,
    cover: Option<ID2D1Bitmap>,
}

pub struct Painter {
    canvas: Canvas,
    current: Option<PreparedSong>,
    // The song before, kept only while it slides away.
    old: Option<PreparedSong>,
    /// How far the bar has opened, from 0 (nothing to see) to 1.
    pub opened: f32,
    // For putting each frame together while it opens.
    opening: Option<Canvas>,
}

impl Painter {
    pub fn new(window: HWND) -> Result<Painter> {
        Ok(Painter {
            canvas: Canvas::new(window, bar_colors())?,
            current: None,
            old: None,
            opened: 1.0,
            opening: None,
        })
    }

    /// Checks whether you've picked another theme, or the taskbar has gone from dark
    /// to light or back.
    pub fn update_colors(&mut self) {
        self.canvas.colors = bar_colors();
        self.opening = None; // it still has the old ones
    }

    /// Whether the bar is a solid box with brackets, instead of only what's on it.
    fn is_boxed(&self) -> bool {
        self.canvas.colors == CLASSIC
    }

    /// Gets a new song's text and cover ready. This is the slow part, so it's
    /// done once per song instead of every time we draw.
    pub fn set_song(&mut self, song: Option<&NowPlaying>) -> Result<()> {
        self.current = None;
        let Some(song) = song else {
            return Ok(());
        };
        let room = self.buttons_left() - PADDING - TEXT_LEFT;
        let mut prepared = PreparedSong {
            title: self.canvas.prepare_line(&song.title, TITLE_SIZE, room)?,
            artist: self.canvas.prepare_line(&song.artist, ARTIST_SIZE, room)?,
            cover: None,
        };
        let cover = self
            .canvas
            .prepare_cover(&song.cover, COVER_SIZE, SMALL_COVER_RADIUS);
        if let Ok(cover) = &cover {
            prepared.cover = cover.clone();
        }
        self.current = Some(prepared);
        // Without its cover, the rest is still useful, so report this last.
        cover.map(|_| ())
    }

    /// Keeps the current song to one side, so it can slide away.
    pub fn keep_old_song(&mut self) {
        self.old = self.current.take();
    }

    pub fn forget_old_song(&mut self) {
        self.old = None;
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
        self.canvas.width - BUTTONS_GAP - BUTTON_WIDTH * BUTTONS.len() as f32
    }

    /// Works out which button is at this spot, if any. `x` is in real pixels.
    pub fn button_at(&self, x: i32) -> Option<Button> {
        let from_first = x as f32 / self.canvas.scale - self.buttons_left();
        if from_first < 0.0 {
            return None; // over the text
        }
        // For example 50 / 36 is 1.4, which becomes 1: the second button.
        let index = (from_first / BUTTON_WIDTH) as usize;
        BUTTONS.get(index).copied()
    }

    /// Draws the whole bar. `song` is `None` when Spotify isn't open.
    pub fn draw(&mut self, song: Option<&NowPlaying>, motion: &Motion) -> Result<()> {
        let muted = self.canvas.colors.muted;
        self.canvas.draw(|| {
            // While the bar opens, the brackets move, so `show` draws them.
            if self.is_boxed() && self.opened == 1.0 {
                self.canvas
                    .draw_corners((0.0, 0.0), CORNER_GAP, CORNER_LENGTH)?;
            }
            match song {
                Some(song) => self.draw_song(song, motion),
                None => self
                    .canvas
                    .draw_text("Nothing playing", 12.0, PADDING, 12.0, muted),
            }
        })?;
        self.show()
    }

    /// Shows the bar, as open as it is now. It starts in the middle and spreads out
    /// to both ends, brackets first, while the rest fades in.
    pub fn show(&mut self) -> Result<()> {
        let nothing_cut = POINT::default();
        if self.opened == 0.0 || self.opened == 1.0 {
            self.opening = None;
            return self.canvas.show(None, self.opened, nothing_cut);
        }
        let frame = match self.opening.take() {
            Some(frame) => frame,
            None => self.canvas.another()?,
        };
        // How far each edge still has to go, in whole pixels to keep it sharp.
        let left_to_go = |size: f32, smallest: f32| {
            let distance = (size - smallest) / 2.0 * (1.0 - self.opened);
            (distance * frame.scale).round() / frame.scale
        };
        let x = left_to_go(frame.width, SMALLEST_WIDTH);
        let y = left_to_go(frame.height, SMALLEST_HEIGHT);
        // Nothing gets drawn outside of this.
        let space = area(x, y, frame.width - 2.0 * x, frame.height - 2.0 * y);
        frame.draw_part(space, || {
            frame.draw_canvas(&self.canvas, self.opened)?;
            if !self.is_boxed() {
                return Ok(());
            }
            let brackets = area(
                x + CORNER_GAP,
                y + CORNER_GAP,
                frame.width - 2.0 * (x + CORNER_GAP),
                frame.height - 2.0 * (y + CORNER_GAP),
            );
            frame.draw_brackets(brackets, CORNER_LENGTH, TEXT)
        })?;
        frame.show(None, 1.0, nothing_cut)?;
        self.opening = Some(frame);
        Ok(())
    }

    /// Draws the song that's playing, with its line and the buttons.
    fn draw_song(&self, song: &NowPlaying, motion: &Motion) -> Result<()> {
        if let Some(played) = &motion.progress {
            // Between the two bottom brackets, or else from the cover's left to the
            // last button's right.
            let left = if self.is_boxed() {
                CORNER_GAP + CORNER_LENGTH + BRACKET_ROOM
            } else {
                COVER_GAP
            };
            let right = self.canvas.width - left;
            let top = self.canvas.height - PROGRESS_GAP - 1.0;
            self.canvas.draw_progress(left, right, top, played.share)?;
        }

        match &motion.change {
            None => self.draw_details(&self.current, 0.0, 1.0, motion.scroll)?,
            Some(change) => {
                let part = change.part();
                let (song, scroll) = if part.is_old {
                    (&self.old, change.old_scroll)
                } else {
                    (&self.current, motion.scroll)
                };
                self.draw_details(song, part.offset, part.solid, scroll)?;
            }
        }

        // Each block goes in the middle of its button's space.
        let mut left = self.buttons_left() + (BUTTON_WIDTH - BLOCK_SIZE) / 2.0;
        let top = (self.canvas.height - BLOCK_SIZE) / 2.0;
        for (button, glow) in BUTTONS.into_iter().zip(motion.glow) {
            draw_button(&self.canvas, button.icon(song), left, top, glow)?;
            left += BUTTON_WIDTH;
        }
        Ok(())
    }

    /// Draws a song's cover, title and artist. `offset` moves the text sideways,
    /// and `solid` fades it, from 0 (invisible) to 1.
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
        let canvas = &self.canvas;
        let square = area(COVER_GAP, COVER_GAP, COVER_SIZE, COVER_SIZE);
        canvas.draw_cover(song.cover.as_ref(), square, SMALL_COVER_RADIUS)?;
        // The text never gets near the cover, even while it slides. The 2 pixels are
        // for letters that stick out a little.
        let start = TEXT_LEFT - 2.0;
        let room = self.buttons_left() - start;
        canvas.inside(area(start, 0.0, room, canvas.height), || {
            let left = TEXT_LEFT + offset;
            let (text, muted) = (canvas.colors.text, canvas.colors.muted);
            canvas.draw_prepared(&song.title, left, 4.0, fade(text, solid), scroll)?;
            canvas.draw_prepared(&song.artist, left, 21.0, fade(muted, solid), scroll)
        })
    }
}

/// The colours for your theme. On the Acrylic one, they have to be easy to read on
/// your taskbar, which can be dark or light.
fn bar_colors() -> Colors {
    if settings::is_classic() {
        CLASSIC
    } else if settings::has_light_taskbar() {
        ON_LIGHT
    } else {
        ON_DARK
    }
}
