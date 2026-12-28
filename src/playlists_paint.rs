// Draws your playlists. The list itself is in playlists.rs.
//
// Only the rows in sight get their text and cover ready, the first time they
// come into view. After that, scrolling past them again is quick.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::ops::Range;

use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::core::Result;

use crate::buttons::PLAY_ICON;
use crate::canvas::{
    BACKGROUND, Canvas, LINE_HEIGHT, MUTED, OUTLINE, Paragraph, RAISED, Shape, TEXT, area, fade,
};
use crate::playlists::{self, LIST_HEIGHT, LIST_TOP, ROW_HEIGHT, Row};

// Sizes at 100% display scaling.
const LEFT: f32 = 16.0;
const ROOM: f32 = 168.0;
const HEADING_TOP: f32 = 21.0;
const FILTER_TOP: f32 = 57.0;
const FILTER_LINE_TOP: f32 = 79.0;
/// Where you can click it, which is a little more than what you see.
const FILTER_BOX: Range<f32> = 50.0..84.0;
/// How many letters of the filter fit. For a longer one, we show its end.
const FILTER_LETTERS: usize = 21;
const COVER_SIZE: f32 = 18.0;
const COVER_LEFT: f32 = LEFT + 4.0;
const NAME_LEFT: f32 = COVER_LEFT + COVER_SIZE + 7.0;
const NAME_ROOM: f32 = LEFT + ROOM - 4.0 - NAME_LEFT;
/// The play button takes up the right end of a row.
const PLAY_LEFT: f32 = LEFT + ROOM - ROW_HEIGHT;
const PLAY_GAP: f32 = (ROW_HEIGHT - 12.0) / 2.0;
const SCROLLBAR_LEFT: f32 = LEFT + ROOM + 4.0;
const SCROLLBAR_WIDTH: f32 = 2.0;
/// It gets thicker while the mouse is on it.
const LIT_WIDTH: f32 = 4.0;
/// Where the scrollbar's space ends. All of it counts as being on the scrollbar,
/// as the bar itself is too thin to hit easily.
const SCROLLBAR_END: f32 = LEFT + ROOM + 12.0;

/// Marks where you clicked the middle button: an arrow up and an arrow down.
const ANCHOR_ICON: &[Shape] = &[
    &[[3.5, 4.0], [6.0, 1.5], [8.5, 4.0]],
    &[[3.5, 8.0], [6.0, 10.5], [8.5, 8.0]],
];
const ANCHOR_SIZE: f32 = 20.0;

/// The space around the text of a message.
const MESSAGE_GAP: f32 = 7.0;

/// What the mouse is on: a row, and maybe its play button.
#[derive(Clone, Copy, PartialEq)]
pub struct Pointed {
    pub row: usize,
    pub on_play: bool,
}

#[derive(Default)]
pub struct ListPainter {
    heading: Option<Paragraph>,
    // What you've typed, or what shows when you haven't.
    filter: Option<Paragraph>,
    is_filtered: bool,
    /// Whether you've clicked the filter's box, so that typing goes there.
    pub is_typing: bool,
    /// Whether the mouse is on that box.
    pub is_filter_lit: bool,
    no_matches: Option<Paragraph>,
    names: HashMap<usize, Paragraph>,
    covers: HashMap<usize, ID2D1Bitmap>,
    message: Option<Paragraph>,
    /// Whether the scrollbar is lit up by the mouse.
    pub is_bar_lit: bool,
    /// Where you clicked the middle button, while that's scrolling the list.
    pub anchor: Option<(f32, f32)>,
    version: u32,
    edition: u32,
}

impl ListPainter {
    /// Gets the rows in sight ready, if they aren't already.
    pub fn prepare(&mut self, canvas: &Canvas) -> Result<()> {
        if self.heading.is_none() {
            self.heading = Some(canvas.prepare_row("Playlists", ROOM)?);
        }
        if self.edition != playlists::edition() {
            // These belong to the list before.
            self.edition = playlists::edition();
            self.names.clear();
            self.covers.clear();
        }
        if self.version != playlists::version() {
            self.version = playlists::version();
            self.prepare_filter(canvas)?;
            let message = playlists::message();
            self.message = None;
            if !message.is_empty() {
                let room = ROOM - MESSAGE_GAP * 2.0;
                self.message = Some(canvas.prepare_paragraph(&message, room, true)?);
            }
        }
        let size = (COVER_SIZE * canvas.scale).round() as u32;
        for Row { index, .. } in playlists::rows() {
            if let Entry::Vacant(place) = self.names.entry(index) {
                place.insert(canvas.prepare_row(&playlists::name(index), NAME_ROOM)?);
            }
            if !self.covers.contains_key(&index)
                && let Some(pixels) = playlists::cover(index, size)
            {
                self.covers.insert(index, canvas.bitmap(&pixels, size)?);
            }
        }
        Ok(())
    }

    fn prepare_filter(&mut self, canvas: &Canvas) -> Result<()> {
        let typed = playlists::filter();
        self.is_filtered = !typed.is_empty();
        self.filter = Some(if self.is_filtered {
            let hidden = typed.chars().count().saturating_sub(FILTER_LETTERS);
            let end: String = typed.chars().skip(hidden).collect();
            canvas.prepare_row(&end, ROOM)?
        } else {
            canvas.prepare_row("Click to filter", ROOM)?
        });
        self.no_matches = None;
        if playlists::has_no_matches() {
            self.no_matches = Some(canvas.prepare_row("No matches", ROOM)?);
        }
        Ok(())
    }

    fn draw_filter(&self, canvas: &Canvas, solid: f32) -> Result<()> {
        let Some(filter) = &self.filter else {
            return Ok(());
        };
        let color = if self.is_filtered { TEXT } else { MUTED };
        let line_color = if self.is_typing || self.is_filter_lit {
            TEXT
        } else {
            OUTLINE
        };
        // Once you've clicked, "Click to filter" makes way for what you type.
        if self.is_filtered || !self.is_typing {
            canvas.draw_paragraph(filter, LEFT, FILTER_TOP, fade(color, solid))?;
        }
        let line = area(LEFT, FILTER_LINE_TOP, ROOM, 1.0);
        canvas.fill(line, fade(line_color, solid))?;
        if self.is_typing {
            // The marker that shows where your next letter goes.
            let width = if self.is_filtered { filter.width } else { 0.0 };
            let left = (LEFT + width).round().min(LEFT + ROOM - 1.0);
            let marker = area(left, FILTER_TOP + 3.0, 1.0, LINE_HEIGHT - 6.0);
            canvas.fill(marker, fade(TEXT, solid))?;
        }
        if let Some(text) = &self.no_matches {
            canvas.draw_paragraph(text, LEFT, LIST_TOP + 3.0, fade(MUTED, solid))?;
        }
        Ok(())
    }

    /// Whether this spot is on the filter's box.
    pub fn is_on_filter(x: f32, y: f32) -> bool {
        (LEFT..LEFT + ROOM).contains(&x) && FILTER_BOX.contains(&y)
    }

    /// Whether this spot is anywhere on the list, including its scrollbar.
    pub fn is_on_list(x: f32, y: f32) -> bool {
        (LEFT..SCROLLBAR_END).contains(&x) && (LIST_TOP..LIST_TOP + LIST_HEIGHT).contains(&y)
    }

    /// Whether this spot is on the scrollbar, or above or below it.
    pub fn is_on_bar(x: f32, y: f32) -> bool {
        x >= LEFT + ROOM && Self::is_on_list(x, y) && playlists::scrollbar().is_some()
    }

    /// Works out what's at this spot, if anything.
    pub fn at(&self, x: f32, y: f32) -> Option<Pointed> {
        if x >= LEFT + ROOM {
            return None;
        }
        // You can't click what's behind the message.
        if let Some(message) = &self.message
            && y >= LIST_TOP + LIST_HEIGHT - message.height - MESSAGE_GAP * 2.0
        {
            return None;
        }
        Some(Pointed {
            row: playlists::row_at(y)?,
            on_play: (PLAY_LEFT..LEFT + ROOM).contains(&x),
        })
    }

    /// Draws the list. `pointed` is what the mouse is on, and `solid` fades
    /// everything, from 0 (invisible) to 1.
    pub fn draw(&self, canvas: &Canvas, pointed: Option<Pointed>, solid: f32) -> Result<()> {
        if let Some(heading) = &self.heading {
            canvas.draw_paragraph(heading, LEFT, HEADING_TOP, fade(MUTED, solid))?;
        }
        self.draw_filter(canvas, solid)?;
        let list = area(LEFT, LIST_TOP, ROOM, LIST_HEIGHT);
        canvas.inside(list, || {
            for row in playlists::rows() {
                let pointed = pointed.filter(|pointed| pointed.row == row.index);
                self.draw_row(canvas, &row, pointed, solid)?;
            }
            Ok(())
        })?;
        if let Some((top, height)) = playlists::scrollbar() {
            let (width, color) = if self.is_bar_lit {
                (LIT_WIDTH, TEXT)
            } else {
                (SCROLLBAR_WIDTH, OUTLINE)
            };
            // Get thicker evenly on both sides.
            let left = SCROLLBAR_LEFT - (width - SCROLLBAR_WIDTH) / 2.0;
            canvas.fill(area(left, top, width, height), fade(color, solid))?;
        }
        if let Some(message) = &self.message {
            let height = message.height + MESSAGE_GAP * 2.0;
            let top = LIST_TOP + LIST_HEIGHT - height;
            let space = area(LEFT, top, ROOM, height);
            canvas.fill(space, fade(BACKGROUND, solid))?;
            canvas.draw_outline(space, fade(TEXT, solid))?;
            let (left, top) = (LEFT + MESSAGE_GAP, top + MESSAGE_GAP);
            canvas.draw_paragraph(message, left, top, fade(TEXT, solid))?;
        }
        if let Some((x, y)) = self.anchor {
            // Keep it off the edges, where part of it would be hidden.
            let half = ANCHOR_SIZE / 2.0;
            let left = (x - half).clamp(LEFT, LEFT + ROOM - ANCHOR_SIZE).round();
            let top = (y - half).round();
            let block = area(left, top, ANCHOR_SIZE, ANCHOR_SIZE);
            canvas.fill(block, fade(BACKGROUND, solid))?;
            canvas.draw_outline(block, fade(TEXT, solid))?;
            let edge = (ANCHOR_SIZE - 12.0) / 2.0;
            canvas.draw_icon(ANCHOR_ICON, left + edge, top + edge, fade(TEXT, solid))?;
        }
        Ok(())
    }

    fn draw_row(
        &self,
        canvas: &Canvas,
        row: &Row,
        pointed: Option<Pointed>,
        solid: f32,
    ) -> Result<()> {
        // Stay on whole pixels, or the text would shimmer while it moves.
        let top = (row.top * canvas.scale).round() / canvas.scale;
        let (mut color, mut back) = (TEXT, BACKGROUND);
        let block = area(LEFT, top, ROOM, ROW_HEIGHT);
        if row.is_playing {
            (color, back) = (BACKGROUND, TEXT);
        } else if pointed.is_some() || row.is_selected {
            back = RAISED;
        }
        canvas.fill(block, fade(back, solid))?;
        let cover_top = top + (ROW_HEIGHT - COVER_SIZE) / 2.0;
        let square = area(COVER_LEFT, cover_top, COVER_SIZE, COVER_SIZE);
        match self.covers.get(&row.index) {
            Some(cover) => canvas.draw_bitmap(cover, square, solid),
            None => canvas.draw_outline(square, fade(OUTLINE, solid))?,
        }
        if let Some(name) = self.names.get(&row.index) {
            let text_top = top + (ROW_HEIGHT - LINE_HEIGHT) / 2.0;
            canvas.draw_paragraph(name, NAME_LEFT, text_top, fade(color, solid))?;
        }
        if pointed.is_some() || row.is_selected {
            // This covers the end of a long name. It swaps its colours when the
            // mouse is on it.
            if pointed.is_some_and(|pointed| pointed.on_play) {
                (color, back) = (back, color);
            }
            let block = area(PLAY_LEFT, top, ROW_HEIGHT, ROW_HEIGHT);
            canvas.fill(block, fade(back, solid))?;
            let (left, top) = (PLAY_LEFT + PLAY_GAP, top + PLAY_GAP);
            canvas.draw_icon(PLAY_ICON, left, top, fade(color, solid))?;
        }
        Ok(())
    }
}
