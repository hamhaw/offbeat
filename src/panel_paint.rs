// Draws the panel's contents. The tools it uses are in canvas.rs.

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::core::Result;

use crate::buttons::{BLOCK_SIZE, Button, draw_button};
use crate::canvas::{Canvas, MUTED, PreparedLine, Shape, TEXT, area, fade};
use crate::media::{NowPlaying, Played};
use crate::paint::Motion;

// Sizes at 100% display scaling. "Top" is counted from the top of the panel.
const PADDING: f32 = 16.0;
const CORNER_GAP: f32 = 4.0;
const CORNER_LENGTH: f32 = 12.0;

const TITLE_SIZE: f32 = 14.0;
const TEXT_SIZE: f32 = 11.0;

const HEADING_TOP: f32 = 23.0;
const COVER_TOP: f32 = 52.0;
const TITLE_TOP: f32 = 262.0;
const ARTIST_TOP: f32 = 284.0;
const ALBUM_TOP: f32 = 302.0;
const PROGRESS_TOP: f32 = 328.0;
const TIMES_TOP: f32 = 334.0;
const BUTTONS_TOP: f32 = 352.0;

/// From the left of one button to the left of the next, so that the first and
/// last line up with the edges of the cover.
const BUTTON_STEP: f32 = 43.0;

/// The panel's buttons in order, from left to right.
pub const PANEL_BUTTONS: [Button; 5] = [
    Button::Shuffle,
    Button::Previous,
    Button::PlayPause,
    Button::Next,
    Button::Repeat,
];

/// A song that's ready to draw.
struct PreparedSong {
    title: PreparedLine,
    artist: PreparedLine,
    album: PreparedLine,
    cover: Option<ID2D1Bitmap>,
}

/// The parts of the picture that change while a song plays.
#[derive(PartialEq)]
struct Look {
    scroll: f32,
    seconds: Option<i64>,
    glow: [f32; PANEL_BUTTONS.len()],
}

pub struct PanelPainter {
    canvas: Canvas,
    current: Option<PreparedSong>,
    // The song before, kept only while it slides away.
    old: Option<PreparedSong>,
    // Each button's icon, and whether it's switched on.
    buttons: Vec<(&'static [Shape], bool)>,
    /// How lit up each button is by the mouse, from 0 to 1.
    pub glow: [f32; PANEL_BUTTONS.len()],
    // What the picture shows now, or `None` if it needs drawing again.
    drawn: Option<Look>,
}

impl PanelPainter {
    pub fn new(window: HWND) -> Result<PanelPainter> {
        Ok(PanelPainter {
            canvas: Canvas::new(window)?,
            current: None,
            old: None,
            buttons: Vec::new(),
            glow: [0.0; PANEL_BUTTONS.len()],
            drawn: None,
        })
    }

    /// Gets a new song's text, cover and buttons ready.
    pub fn set_song(&mut self, song: &NowPlaying) -> Result<()> {
        self.drawn = None;
        self.buttons.clear();
        for button in PANEL_BUTTONS {
            self.buttons.push((button.icon(song), button.is_on(song)));
        }
        let room = self.canvas.width - PADDING * 2.0;
        let line = |text: &str, size| self.canvas.prepare_line(text, size, room);
        let mut prepared = PreparedSong {
            title: line(&song.title, TITLE_SIZE)?,
            artist: line(&song.artist, TEXT_SIZE)?,
            album: line(&song.album, TEXT_SIZE)?,
            cover: None,
        };
        // The cover is a square, as wide as the text.
        let cover = self.canvas.prepare_cover(&song.cover, room);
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

    /// How far the longest line has to scroll, or `None` if they all fit.
    pub fn scroll_distance(&self) -> Option<f32> {
        let song = self.current.as_ref()?;
        let mut longest = None;
        for line in [&song.title, &song.artist, &song.album] {
            // `None` counts as the shortest.
            if line.distance > longest {
                longest = line.distance;
            }
        }
        longest
    }

    /// Draws the picture again, but only if something on it has changed. Says
    /// whether it did.
    pub fn draw(&mut self, motion: &Motion) -> Result<bool> {
        let look = Look {
            scroll: motion.scroll,
            seconds: motion.progress.as_ref().map(|played| played.seconds),
            glow: self.glow,
        };
        if motion.change.is_none() && self.drawn.as_ref() == Some(&look) {
            return Ok(false);
        }

        let right = self.canvas.width - PADDING;
        self.canvas.draw(|| {
            self.canvas.draw_corners(CORNER_GAP, CORNER_LENGTH)?;
            self.canvas
                .draw_text_right("Now playing", TEXT_SIZE, right, HEADING_TOP, MUTED)?;
            if let Some(played) = &motion.progress {
                self.draw_progress(played)?;
            }
            self.draw_buttons()?;
            match &motion.change {
                None => self.draw_details(&self.current, 0.0, 1.0, motion.scroll),
                Some(change) => {
                    let part = change.part();
                    let (song, scroll) = if part.is_old {
                        (&self.old, change.old_scroll)
                    } else {
                        (&self.current, motion.scroll)
                    };
                    self.draw_details(song, part.offset, part.solid, scroll)
                }
            }
        })?;
        // While songs are changing, every frame is different.
        self.drawn = motion.change.is_none().then_some(look);
        Ok(true)
    }

    /// Works out which button is at this spot, if any, in real pixels. The space
    /// around each block counts too, so they're easy to hit.
    pub fn button_at(&self, x: i32, y: i32) -> Option<Button> {
        let gap = BUTTON_STEP - BLOCK_SIZE;
        let from_first = x as f32 / self.canvas.scale - (PADDING - gap / 2.0);
        let from_top = y as f32 / self.canvas.scale - (BUTTONS_TOP - gap / 2.0);
        if from_first < 0.0 || !(0.0..BUTTON_STEP).contains(&from_top) {
            return None;
        }
        let index = (from_first / BUTTON_STEP) as usize;
        PANEL_BUTTONS.get(index).copied()
    }

    fn draw_buttons(&self) -> Result<()> {
        let mut left = PADDING;
        for ((icon, is_on), glow) in self.buttons.iter().zip(self.glow) {
            // One that's switched on stays fully lit.
            let glow = if *is_on { 1.0 } else { glow };
            draw_button(&self.canvas, icon, left, BUTTONS_TOP, glow)?;
            left += BUTTON_STEP;
        }
        Ok(())
    }

    pub fn show(&self, position: POINT, solid: f32) -> Result<()> {
        self.canvas.show(Some(position), solid)
    }

    /// Draws a song's cover, title, artist and album. `offset` moves them
    /// sideways, and `solid` fades them, from 0 (invisible) to 1.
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
        let left = PADDING + offset;
        let room = canvas.width - PADDING * 2.0;
        canvas.inside(area(PADDING, 0.0, room, canvas.height), || {
            canvas.draw_cover(&song.cover, area(left, COVER_TOP, room, room), solid)?;
            let muted = fade(MUTED, solid);
            canvas.draw_prepared(&song.title, left, TITLE_TOP, fade(TEXT, solid), scroll)?;
            canvas.draw_prepared(&song.artist, left, ARTIST_TOP, muted, scroll)?;
            canvas.draw_prepared(&song.album, left, ALBUM_TOP, muted, scroll)
        })
    }

    /// Draws the progress line, with the times underneath.
    fn draw_progress(&self, played: &Played) -> Result<()> {
        let canvas = &self.canvas;
        let right = canvas.width - PADDING;
        canvas.draw_progress(PADDING, right, PROGRESS_TOP, played.share)?;
        let (now, end) = (clock(played.seconds), clock(played.length));
        canvas.draw_text(&now, TEXT_SIZE, PADDING, TIMES_TOP, MUTED)?;
        canvas.draw_text_right(&end, TEXT_SIZE, right, TIMES_TOP, MUTED)
    }
}

/// Writes a number of seconds like a clock, so 92 becomes "1:32".
fn clock(seconds: i64) -> String {
    // `:02` means "at least two digits", so 5 seconds is "0:05".
    format!("{}:{:02}", seconds / 60, seconds % 60)
}
