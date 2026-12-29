// Draws your playlists, and the pages for folders. The list itself is in
// playlists.rs.
//
// Only the rows in sight get their text and cover ready, the first time they
// come into view. After that, scrolling past them again is quick.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::ops::Range;

use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::core::Result;

use crate::buttons::PLAY_ICON;
use crate::canvas::{
    BACKGROUND, Canvas, LINE_HEIGHT, MUTED, OUTLINE, PLAYING, Paragraph, RAISED,
    SMALL_COVER_RADIUS, Shape, TEXT, area, fade,
};
use crate::playlists::{self, Item, LIST_TOP, Page, PageButton, ROW_HEIGHT, Row};
use crate::wave::{WAVE_WIDTH, Wave};

// Sizes at 100% display scaling.
const LEFT: f32 = 16.0;
const ROOM: f32 = 168.0;
const RIGHT: f32 = LEFT + ROOM;
const HEADING_TOP: f32 = 21.0;
const ICON_SIZE: f32 = 12.0;

// The text box, for the filter or a folder's name.
const TEXT_TOP: f32 = 57.0;
const TEXT_LINE_TOP: f32 = 79.0;
/// Where you can click it, which is a little more than what you see.
const TEXT_BOX: Range<f32> = 50.0..84.0;
/// How many letters fit in it. For a longer text, we show its end.
const TEXT_LETTERS: usize = 21;
/// Where the playlist goes that you're moving, in place of the text box.
const MOVING_TOP: f32 = 52.0;

// Inside a row.
const EDGE: f32 = 4.0;
const COVER_SIZE: f32 = 18.0;
const COVER_GAP: f32 = 7.0;
/// How far playlists in a folder move to the right.
const INDENT: f32 = 18.0;
/// The play button and the ticks take up the right end of a row.
const END_LEFT: f32 = RIGHT - ROW_HEIGHT;
const END_GAP: f32 = (ROW_HEIGHT - ICON_SIZE) / 2.0;
const TICK_SIZE: f32 = 10.0;
/// The brackets in the corners of the playlist that's playing.
const BRACKET_LENGTH: f32 = 5.0;
/// The space on both sides of the sound wave.
const WAVE_GAP: f32 = 7.0;
const WAVE_LEFT: f32 = RIGHT - WAVE_GAP - WAVE_WIDTH;
const FOLDER_NAME_LEFT: f32 = LEFT + EDGE + ICON_SIZE + 4.0;

// The buttons around the list.
const BUTTON_HEIGHT: f32 = 28.0;
const ADD_BUTTON: D2D_RECT_F = area(END_LEFT, 18.0, ROW_HEIGHT, ROW_HEIGHT);
const MAIN_BUTTON: D2D_RECT_F = area(LEFT, 316.0, ROOM, BUTTON_HEIGHT);
/// This one only shows while you make a folder, above the main button.
const COPY_BUTTON: D2D_RECT_F = area(LEFT, 280.0, ROOM, BUTTON_HEIGHT);
const FOOTER_TOP: f32 = 358.0;
const BACK_BUTTON: D2D_RECT_F = area(LEFT, FOOTER_TOP - 4.0, 60.0, LINE_HEIGHT + 8.0);
const DELETE_BUTTON: D2D_RECT_F = area(RIGHT - 90.0, FOOTER_TOP - 4.0, 90.0, LINE_HEIGHT + 8.0);

const SCROLLBAR_LEFT: f32 = RIGHT + 4.0;
const SCROLLBAR_WIDTH: f32 = 2.0;
/// It gets thicker while the mouse is on it.
const LIT_WIDTH: f32 = 4.0;
/// Where the scrollbar's space ends. All of it counts as being on the scrollbar,
/// as the bar itself is too thin to hit easily.
const SCROLLBAR_END: f32 = RIGHT + 12.0;

const PLUS_ICON: &[Shape] = &[&[[6.0, 1.5], [6.0, 10.5]], &[[1.5, 6.0], [10.5, 6.0]]];
const CLOSED_ICON: &[Shape] = &[&[[4.5, 2.5], [8.0, 6.0], [4.5, 9.5]]];
const OPEN_ICON: &[Shape] = &[&[[2.5, 4.5], [6.0, 8.0], [9.5, 4.5]]];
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
    pub item: Item,
    pub on_play: bool,
}

/// The texts around the list, which change along with the page.
struct Words {
    heading: Paragraph,
    /// How many playlists are ticked.
    count: Option<Paragraph>,
    /// What you've typed, or what shows when you haven't.
    typed: Paragraph,
    has_typed: bool,
    no_matches: Option<Paragraph>,
    main_button: Option<Paragraph>,
    copy: Option<Paragraph>,
    back: Option<Paragraph>,
    delete: Option<Paragraph>,
    message: Option<Paragraph>,
}

/// A folder's name, how many playlists it has, and whether it's open.
struct FolderWords {
    name: Paragraph,
    count: Paragraph,
    is_open: bool,
}

#[derive(Default)]
pub struct ListPainter {
    words: Option<Words>,
    folders: HashMap<usize, FolderWords>,
    no_folder: Option<Paragraph>,
    // The names, by playlist and by how much room they have.
    names: HashMap<(usize, u32), Paragraph>,
    covers: HashMap<usize, ID2D1Bitmap>,
    /// Whether you've clicked the text box, so that typing goes there.
    pub is_typing: bool,
    /// The marker in the text box blinks, so it's only there half the time.
    pub is_marker_on: bool,
    /// Whether the mouse is on the text box.
    pub is_text_lit: bool,
    /// The button under the mouse, if there is one.
    pub lit_button: Option<PageButton>,
    /// Whether the scrollbar is lit up by the mouse.
    pub is_bar_lit: bool,
    /// Where you clicked the middle button, while that's scrolling the list.
    pub anchor: Option<(f32, f32)>,
    /// The sound wave on the playlist that's playing.
    pub wave: Wave,
    version: u32,
    edition: u32,
}

impl ListPainter {
    /// Gets the rows in sight ready, if they aren't already.
    pub fn prepare(&mut self, canvas: &Canvas) -> Result<()> {
        if self.edition != playlists::edition() {
            // These belong to the list before.
            self.edition = playlists::edition();
            self.names.clear();
            self.covers.clear();
        }
        if self.version != playlists::version() || self.words.is_none() {
            self.version = playlists::version();
            self.folders.clear();
            self.words = Some(prepare_words(canvas)?);
        }
        for row in playlists::rows() {
            match row.item {
                Item::Playlist(index) => {
                    self.prepare_playlist(canvas, index, name_room(row.is_inside))?;
                }
                Item::Folder(index) => {
                    if let Entry::Vacant(place) = self.folders.entry(index) {
                        place.insert(prepare_folder(canvas, index)?);
                    }
                }
                Item::NoFolder => {
                    if self.no_folder.is_none() {
                        self.no_folder = Some(canvas.prepare_row("No folder", ROOM)?);
                    }
                }
            }
        }
        if let Page::Move(index) = playlists::page() {
            self.prepare_playlist(canvas, index, name_room(false))?;
        }
        Ok(())
    }

    fn prepare_playlist(&mut self, canvas: &Canvas, index: usize, room: f32) -> Result<()> {
        if let Entry::Vacant(place) = self.names.entry((index, room as u32)) {
            place.insert(canvas.prepare_row(&playlists::name(index), room)?);
        }
        let size = (COVER_SIZE * canvas.scale).round() as u32;
        let radius = SMALL_COVER_RADIUS * canvas.scale;
        if !self.covers.contains_key(&index)
            && let Some(pixels) = playlists::cover(index, size, radius)
        {
            self.covers.insert(index, canvas.bitmap(&pixels, size)?);
        }
        Ok(())
    }

    /// Whether this spot is on the text box. There isn't one while you're moving
    /// a playlist.
    pub fn is_on_text(x: f32, y: f32) -> bool {
        let has_box = !matches!(playlists::page(), Page::Move(_));
        has_box && (LEFT..RIGHT).contains(&x) && TEXT_BOX.contains(&y)
    }

    /// Whether this spot is anywhere on the list, including its scrollbar.
    pub fn is_on_list(x: f32, y: f32) -> bool {
        let bottom = LIST_TOP + playlists::list_height();
        (LEFT..SCROLLBAR_END).contains(&x) && (LIST_TOP..bottom).contains(&y)
    }

    /// Whether this spot is on the scrollbar, or above or below it.
    pub fn is_on_bar(x: f32, y: f32) -> bool {
        x >= RIGHT && Self::is_on_list(x, y) && playlists::scrollbar().is_some()
    }

    /// Works out which of this page's buttons is at this spot, if any.
    pub fn button_at(x: f32, y: f32) -> Option<PageButton> {
        let is_on = |space: D2D_RECT_F| {
            (space.left..space.right).contains(&x) && (space.top..space.bottom).contains(&y)
        };
        let page = playlists::page();
        if page == Page::List {
            return is_on(ADD_BUTTON).then_some(PageButton::Add);
        }
        if is_on(MAIN_BUTTON) {
            return Some(PageButton::Main);
        }
        if page == Page::NewFolder && is_on(COPY_BUTTON) {
            return Some(PageButton::Copy);
        }
        if is_on(BACK_BUTTON) {
            return Some(PageButton::Back);
        }
        let can_delete = matches!(page, Page::EditFolder(_));
        (can_delete && is_on(DELETE_BUTTON)).then_some(PageButton::Delete)
    }

    /// Works out which row is at this spot, if any.
    pub fn at(&self, x: f32, y: f32) -> Option<Pointed> {
        if x >= RIGHT {
            return None;
        }
        // You can't click what's behind the message.
        if let Some(words) = &self.words
            && let Some(message) = &words.message
            && y >= message_space(message).top
        {
            return None;
        }
        let item = playlists::row_at(y)?;
        let can_play = matches!(item, Item::Playlist(_)) && playlists::page() == Page::List;
        Some(Pointed {
            item,
            on_play: can_play && x >= END_LEFT,
        })
    }

    /// Where the sound wave is, if it's in sight.
    pub fn wave_space() -> Option<D2D_RECT_F> {
        if playlists::page() != Page::List {
            return None;
        }
        let row = playlists::rows().into_iter().find(|row| row.is_playing)?;
        let top = row.top.max(LIST_TOP);
        let bottom = (row.top + ROW_HEIGHT).min(LIST_TOP + playlists::list_height());
        Some(area(WAVE_LEFT, top, WAVE_WIDTH, bottom - top))
    }

    /// Draws only the sound wave again, because it moves all the time and drawing
    /// the whole list takes much longer. Says no if something is on top of it, as
    /// then the whole list has to be drawn.
    pub fn draw_wave(&self, canvas: &Canvas, pointed: Option<Pointed>) -> Result<bool> {
        let has_message = (self.words.as_ref()).is_some_and(|words| words.message.is_some());
        let rows = playlists::rows();
        if has_message || self.anchor.is_some() || rows.iter().any(|row| row.is_dragged) {
            return Ok(false);
        }
        let Some(row) = rows.into_iter().find(|row| row.is_playing) else {
            return Ok(false);
        };
        if pointed.is_some_and(|pointed| pointed.item == row.item) {
            return Ok(false); // the play button is there
        }
        // On a whole pixel, like the row itself.
        let top = (row.top * canvas.scale).round() / canvas.scale;
        canvas.fill(area(WAVE_LEFT, top, WAVE_WIDTH, ROW_HEIGHT), PLAYING)?;
        self.wave
            .draw(canvas, WAVE_LEFT, top + ROW_HEIGHT / 2.0, TEXT)?;
        Ok(true)
    }

    /// Draws the page. `pointed` is what the mouse is on, and `solid` fades
    /// everything, from 0 (invisible) to 1.
    pub fn draw(&self, canvas: &Canvas, pointed: Option<Pointed>, solid: f32) -> Result<()> {
        let Some(words) = &self.words else {
            return Ok(());
        };
        let page = playlists::page();
        canvas.draw_paragraph(&words.heading, LEFT, HEADING_TOP, fade(MUTED, solid))?;
        if let Some(count) = &words.count {
            let left = (RIGHT - count.width).round();
            canvas.draw_paragraph(count, left, HEADING_TOP, fade(MUTED, solid))?;
        }
        if let Page::Move(index) = page {
            let color = fade(TEXT, solid);
            self.draw_playlist(canvas, index, false, MOVING_TOP, color, solid)?;
            canvas.fill(area(LEFT, TEXT_LINE_TOP, ROOM, 1.0), fade(OUTLINE, solid))?;
        } else {
            self.draw_text_box(canvas, words, solid)?;
        }

        canvas.inside(area(LEFT, LIST_TOP, ROOM, playlists::list_height()), || {
            for row in playlists::rows() {
                let pointed = pointed.filter(|pointed| pointed.item == row.item);
                self.draw_row(canvas, page, &row, pointed, solid)?;
            }

            Ok(())
        })?;
        self.draw_scrollbar(canvas, solid)?;
        self.draw_page_buttons(canvas, words, page, solid)?;
        if let Some(message) = &words.message {
            let space = message_space(message);
            canvas.fill(space, fade(BACKGROUND, solid))?;
            canvas.draw_outline(space, fade(TEXT, solid))?;
            let (left, top) = (space.left + MESSAGE_GAP, space.top + MESSAGE_GAP);
            canvas.draw_paragraph(message, left, top, fade(TEXT, solid))?;
        }
        self.draw_anchor(canvas, solid)
    }

    fn draw_text_box(&self, canvas: &Canvas, words: &Words, solid: f32) -> Result<()> {
        // Once you've clicked, "Click to..." makes way for what you type.
        if words.has_typed || !self.is_typing {
            let color = if words.has_typed { TEXT } else { MUTED };
            canvas.draw_paragraph(&words.typed, LEFT, TEXT_TOP, fade(color, solid))?;
        }
        let color = if self.is_typing || self.is_text_lit {
            TEXT
        } else {
            OUTLINE
        };
        canvas.fill(area(LEFT, TEXT_LINE_TOP, ROOM, 1.0), fade(color, solid))?;
        if self.is_typing && self.is_marker_on {
            // The marker that shows where your next letter goes.
            let width = if words.has_typed {
                words.typed.width
            } else {
                0.0
            };
            let left = (LEFT + width).round().min(RIGHT - 1.0);
            let marker = area(left, TEXT_TOP + 3.0, 1.0, LINE_HEIGHT - 6.0);
            canvas.fill(marker, fade(TEXT, solid))?;
        }
        if let Some(text) = &words.no_matches {
            canvas.draw_paragraph(text, LEFT, LIST_TOP + 3.0, fade(MUTED, solid))?;
        }
        Ok(())
    }

    fn draw_scrollbar(&self, canvas: &Canvas, solid: f32) -> Result<()> {
        let Some((top, height)) = playlists::scrollbar() else {
            return Ok(());
        };
        let (width, color) = if self.is_bar_lit {
            (LIT_WIDTH, TEXT)
        } else {
            (SCROLLBAR_WIDTH, OUTLINE)
        };
        // Get thicker evenly on both sides.
        let left = SCROLLBAR_LEFT - (width - SCROLLBAR_WIDTH) / 2.0;
        canvas.fill(area(left, top, width, height), fade(color, solid))
    }

    fn draw_page_buttons(
        &self,
        canvas: &Canvas,
        words: &Words,
        page: Page,
        solid: f32,
    ) -> Result<()> {
        let is_lit = |button| self.lit_button == Some(button);
        if page == Page::List {
            let mut color = TEXT;
            if is_lit(PageButton::Add) {
                canvas.fill(ADD_BUTTON, fade(TEXT, solid))?;
                color = BACKGROUND;
            }
            let (left, top) = (ADD_BUTTON.left + END_GAP, ADD_BUTTON.top + END_GAP);
            canvas.draw_icon(PLUS_ICON, left, top, fade(color, solid))?;
        }
        if let Some(label) = &words.main_button {
            // Saving a folder is the main thing to do on its page, but it needs a
            // name first. For moving, the button is only a side step.
            let is_form = !matches!(page, Page::Move(_));
            let mut color = TEXT;
            if is_form && words.has_typed {
                let back = if is_lit(PageButton::Main) {
                    MUTED
                } else {
                    TEXT
                };
                canvas.fill(MAIN_BUTTON, fade(back, solid))?;
                color = BACKGROUND;
            } else {
                let is_bright = is_lit(PageButton::Main) && !is_form;
                let line = if is_bright { TEXT } else { OUTLINE };
                canvas.draw_outline(MAIN_BUTTON, fade(line, solid))?;
                if is_form {
                    color = MUTED;
                }
            }
            draw_label(canvas, label, MAIN_BUTTON, fade(color, solid))?;
        }
        if let Some(label) = &words.copy {
            let line = if is_lit(PageButton::Copy) {
                TEXT
            } else {
                OUTLINE
            };
            canvas.draw_outline(COPY_BUTTON, fade(line, solid))?;
            draw_label(canvas, label, COPY_BUTTON, fade(TEXT, solid))?;
        }
        if let Some(back) = &words.back {
            let color = if is_lit(PageButton::Back) {
                TEXT
            } else {
                MUTED
            };
            canvas.draw_paragraph(back, LEFT, FOOTER_TOP, fade(color, solid))?;
        }
        if let Some(delete) = &words.delete {
            let is_bright = is_lit(PageButton::Delete) || playlists::is_deleting();
            let color = if is_bright { TEXT } else { MUTED };
            let left = (RIGHT - delete.width).round();
            canvas.draw_paragraph(delete, left, FOOTER_TOP, fade(color, solid))?;
        }
        Ok(())
    }

    fn draw_anchor(&self, canvas: &Canvas, solid: f32) -> Result<()> {
        let Some((x, y)) = self.anchor else {
            return Ok(());
        };
        // Keep it off the edges, where part of it would be hidden.
        let half = ANCHOR_SIZE / 2.0;
        let left = (x - half).clamp(LEFT, RIGHT - ANCHOR_SIZE).round();
        let top = (y - half).round();
        let block = area(left, top, ANCHOR_SIZE, ANCHOR_SIZE);
        canvas.fill(block, fade(BACKGROUND, solid))?;
        canvas.draw_outline(block, fade(TEXT, solid))?;
        let edge = (ANCHOR_SIZE - ICON_SIZE) / 2.0;
        canvas.draw_icon(ANCHOR_ICON, left + edge, top + edge, fade(TEXT, solid))
    }

    fn draw_row(
        &self,
        canvas: &Canvas,
        page: Page,
        row: &Row,
        pointed: Option<Pointed>,
        solid: f32,
    ) -> Result<()> {
        // Stay on whole pixels, or the text would shimmer while it moves.
        let top = (row.top * canvas.scale).round() / canvas.scale;
        let text_top = top + (ROW_HEIGHT - LINE_HEIGHT) / 2.0;
        let (mut color, mut back) = (TEXT, BACKGROUND);
        if row.is_playing {
            back = PLAYING;
        } else if pointed.is_some() || row.is_selected || row.is_dragged {
            back = RAISED;
        }
        canvas.fill(area(LEFT, top, ROOM, ROW_HEIGHT), fade(back, solid))?;

        match row.item {
            Item::Playlist(index) => {
                let color = fade(color, solid);
                self.draw_playlist(canvas, index, row.is_inside, top, color, solid)?;
            }
            Item::Folder(index) => {
                if let Some(folder) = self.folders.get(&index) {
                    // On the page for moving, they don't open.
                    let mut left = LEFT + EDGE;
                    if page == Page::List {
                        // It's closed for as long as you drag it.
                        let icon = if folder.is_open && !row.is_dragged {
                            OPEN_ICON
                        } else {
                            CLOSED_ICON
                        };
                        canvas.draw_icon(icon, left, top + END_GAP, fade(TEXT, solid))?;
                        left = FOLDER_NAME_LEFT;
                        let count = &folder.count;
                        let count_left = (RIGHT - EDGE - count.width).round();
                        canvas.draw_paragraph(count, count_left, text_top, fade(MUTED, solid))?;
                    }
                    canvas.draw_paragraph(&folder.name, left, text_top, fade(TEXT, solid))?;
                }
            }
            Item::NoFolder => {
                if let Some(text) = &self.no_folder {
                    canvas.draw_paragraph(text, LEFT + EDGE, text_top, fade(MUTED, solid))?;
                }
            }
        }

        if row.is_dragged {
            canvas.draw_outline(area(LEFT, top, ROOM, ROW_HEIGHT), fade(TEXT, solid))?;
        }

        // The right end: a tick, or a play button.
        if page != Page::List {
            // This covers the end of a long name.
            let end = area(END_LEFT, top, ROW_HEIGHT, ROW_HEIGHT);
            canvas.fill(end, fade(back, solid))?;
            let gap = (ROW_HEIGHT - TICK_SIZE) / 2.0;
            let tick = area(END_LEFT + gap, top + gap, TICK_SIZE, TICK_SIZE);
            if row.is_ticked {
                canvas.fill(tick, fade(TEXT, solid))?;
            } else {
                canvas.draw_outline(tick, fade(OUTLINE, solid))?;
            }
        } else if matches!(row.item, Item::Playlist(_))
            && !row.is_dragged
            && row.is_playing
            && pointed.is_none()
        {
            // The mouse swaps the wave for the play button.
            let left = WAVE_LEFT - WAVE_GAP;
            canvas.fill(area(left, top, RIGHT - left, ROW_HEIGHT), fade(back, solid))?;
            let middle = top + ROW_HEIGHT / 2.0;
            self.wave
                .draw(canvas, WAVE_LEFT, middle, fade(TEXT, solid))?;
        } else if matches!(row.item, Item::Playlist(_))
            && !row.is_dragged
            && (pointed.is_some() || row.is_selected)
        {
            // It swaps its colours when the mouse is on it.
            if pointed.is_some_and(|pointed| pointed.on_play) {
                (color, back) = (back, color);
            }
            let end = area(END_LEFT, top, ROW_HEIGHT, ROW_HEIGHT);
            canvas.fill(end, fade(back, solid))?;
            let (left, top) = (END_LEFT + END_GAP, top + END_GAP);
            canvas.draw_icon(PLAY_ICON, left, top, fade(color, solid))?;
        }
        // Last, so that the play button doesn't cover them.
        if row.is_playing {
            let space = area(LEFT, top, ROOM, ROW_HEIGHT);
            canvas.draw_brackets(space, BRACKET_LENGTH, fade(TEXT, solid))?;
        }
        Ok(())
    }

    /// Draws a playlist's cover and name.
    fn draw_playlist(
        &self,
        canvas: &Canvas,
        index: usize,
        is_inside: bool,
        top: f32,
        color: D2D1_COLOR_F,
        solid: f32,
    ) -> Result<()> {
        let left = if is_inside { LEFT + INDENT } else { LEFT };
        let cover_top = top + (ROW_HEIGHT - COVER_SIZE) / 2.0;
        let square = area(left + EDGE, cover_top, COVER_SIZE, COVER_SIZE);
        match self.covers.get(&index) {
            Some(cover) => canvas.draw_bitmap(cover, square, solid),
            None => canvas.draw_outline(square, fade(OUTLINE, solid))?,
        }
        if let Some(name) = self.names.get(&(index, name_room(is_inside) as u32)) {
            let text_top = top + (ROW_HEIGHT - LINE_HEIGHT) / 2.0;
            canvas.draw_paragraph(name, left + EDGE + COVER_SIZE + COVER_GAP, text_top, color)?;
        }
        Ok(())
    }
}

/// Draws a button's text in the middle of it.
fn draw_label(
    canvas: &Canvas,
    label: &Paragraph,
    button: D2D_RECT_F,
    color: D2D1_COLOR_F,
) -> Result<()> {
    let left = (LEFT + (ROOM - label.width) / 2.0).round();
    let top = button.top + (BUTTON_HEIGHT - LINE_HEIGHT) / 2.0;
    canvas.draw_paragraph(label, left, top, color)
}

/// How much room there is for a playlist's name.
fn name_room(is_inside: bool) -> f32 {
    let end = if playlists::page() == Page::List {
        EDGE
    } else {
        ROW_HEIGHT
    };
    let indent = if is_inside { INDENT } else { 0.0 };
    ROOM - indent - EDGE - COVER_SIZE - COVER_GAP - end
}

fn message_space(message: &Paragraph) -> D2D_RECT_F {
    let height = message.height + MESSAGE_GAP * 2.0;
    let top = LIST_TOP + playlists::list_height() - height;
    area(LEFT, top, ROOM, height)
}

fn prepare_folder(canvas: &Canvas, index: usize) -> Result<FolderWords> {
    let (name, count, is_open) = playlists::folder(index);
    let count = canvas.prepare_row(&count.to_string(), ROOM)?;
    let room = RIGHT - EDGE - ROW_HEIGHT - FOLDER_NAME_LEFT;
    Ok(FolderWords {
        name: canvas.prepare_row(&name, room)?,
        count,
        is_open,
    })
}

fn prepare_words(canvas: &Canvas) -> Result<Words> {
    let page = playlists::page();
    let row = |text: &str| canvas.prepare_row(text, ROOM);
    let (heading, hint, main_button) = match page {
        Page::List => ("Playlists", "Click to filter", None),
        Page::Move(_) => ("Move to folder", "", Some("New folder")),
        Page::NewFolder => ("New folder", "Click to name it", Some("Create")),
        Page::EditFolder(_) => ("Edit folder", "Click to name it", Some("Save")),
    };
    let is_form = matches!(page, Page::NewFolder | Page::EditFolder(_));

    let typed = playlists::typed();
    let hidden = typed.chars().count().saturating_sub(TEXT_LETTERS);
    let end: String = typed.chars().skip(hidden).collect();
    let has_typed = !typed.is_empty();

    // `transpose` turns "maybe a result" into "a result of maybe something", so
    // that `?` works on it.
    let maybe = |shows: bool, text: &str| shows.then(|| row(text)).transpose();
    let delete = if playlists::is_deleting() {
        "Really?"
    } else {
        "Delete"
    };
    let message = playlists::message();
    let message = (!message.is_empty())
        .then(|| canvas.prepare_paragraph(&message, ROOM - MESSAGE_GAP * 2.0, true));
    Ok(Words {
        heading: row(heading)?,
        count: maybe(is_form, &playlists::tick_count().to_string())?,
        typed: row(if has_typed { &end } else { hint })?,
        has_typed,
        no_matches: maybe(playlists::has_no_matches(), "No matches")?,
        main_button: main_button.map(row).transpose()?,
        copy: maybe(page == Page::NewFolder, "Copy Spotify folders")?,
        back: maybe(page != Page::List, "Back")?,
        delete: maybe(matches!(page, Page::EditFolder(_)), delete)?,
        message: message.transpose()?,
    })
}
