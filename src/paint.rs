// Draws the bar's contents. The tools it uses are in canvas.rs.

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::core::Result;

use crate::canvas::{BACKGROUND, Canvas, MUTED, PreparedLine, Shape, TEXT, area, fade, mix};
use crate::media::{NowPlaying, Played};

const PADDING: f32 = 12.0;

// The small brackets in the bar's corners.
const CORNER_LENGTH: f32 = 7.0;
const CORNER_GAP: f32 = 2.0;

/// The gap between the progress line and the corner brackets.
const PROGRESS_GAP: f32 = 4.0;

// The album cover fits just inside the brackets.
const COVER_GAP: f32 = 6.0;
const COVER_SIZE: f32 = 28.0;

// Where the text starts, and the sizes of its two lines.
const TEXT_LEFT: f32 = COVER_GAP + COVER_SIZE + 10.0;
const TITLE_SIZE: f32 = 12.0;
const ARTIST_SIZE: f32 = 10.0;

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

/// The buttons in order, from left to right.
pub const BUTTONS: [Button; 3] = [Button::Previous, Button::PlayPause, Button::Next];

// Each icon is a list of shapes on a 12 by 12 grid, where 0, 0 is the top left.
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
}

impl Painter {
    pub fn new(window: HWND) -> Result<Painter> {
        Ok(Painter {
            canvas: Canvas::new(window)?,
            current: None,
            old: None,
        })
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
        let cover = self.canvas.prepare_cover(&song.cover, COVER_SIZE);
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
    pub fn draw(&self, song: Option<&NowPlaying>, motion: &Motion) -> Result<()> {
        self.canvas.draw(|| {
            self.canvas.draw_corners(CORNER_GAP, CORNER_LENGTH)?;
            match song {
                Some(song) => self.draw_song(song, motion),
                None => self
                    .canvas
                    .draw_text("Spotify is closed", 12.0, PADDING, 12.0, MUTED),
            }
        })?;
        self.canvas.show(None, 1.0)
    }

    fn draw_song(&self, song: &NowPlaying, motion: &Motion) -> Result<()> {
        if let Some(played) = &motion.progress {
            // Between the two bottom brackets, and level with them.
            let left = CORNER_GAP + CORNER_LENGTH + PROGRESS_GAP;
            let right = self.canvas.width - left;
            let top = self.canvas.height - CORNER_GAP - 1.0;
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

        let mut button_left = self.buttons_left();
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
        let canvas = &self.canvas;
        // Stay between the bar's left edge and the buttons.
        let room = self.buttons_left() - COVER_GAP;
        canvas.inside(area(COVER_GAP, 0.0, room, canvas.height), || {
            let square = area(COVER_GAP + offset, COVER_GAP, COVER_SIZE, COVER_SIZE);
            canvas.draw_cover(&song.cover, square, solid)?;
            let left = TEXT_LEFT + offset;
            canvas.draw_prepared(&song.title, left, 4.0, fade(TEXT, solid), scroll)?;
            canvas.draw_prepared(&song.artist, left, 21.0, fade(MUTED, solid), scroll)
        })
    }

    /// Draws one button. With a `glow` of 0 it's a plain icon, with 1 it's a
    /// solid block with a dark icon, and in between it's partway there.
    fn draw_button(&self, icon: &[Shape], left: f32, glow: f32) -> Result<()> {
        // Puts something this wide in the middle of the button.
        let middle = |size: f32| {
            let x = left + (BUTTON_WIDTH - size) / 2.0;
            (x, (self.canvas.height - size) / 2.0)
        };
        if glow > 0.0 {
            let (x, y) = middle(BLOCK_SIZE);
            self.canvas
                .fill(area(x, y, BLOCK_SIZE, BLOCK_SIZE), fade(TEXT, glow))?;
        }
        let (x, y) = middle(ICON_SIZE);
        self.canvas
            .draw_icon(icon, x, y, mix(TEXT, BACKGROUND, glow))
    }
}
