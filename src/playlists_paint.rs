// Draws your playlists, and the pages for folders. The list itself is in
// playlists.rs.
//
// Only the rows in sight get their text and cover ready, the first time they
// come into view. After that, scrolling past them again is quick.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::ops::Range;
use std::time::Instant;

use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::core::Result;

use crate::buttons::PLAY_ICON;
use crate::canvas::{
    Canvas, LINE_HEIGHT, Paragraph, SCROLL_GAP, SMALL_COVER_RADIUS, Shape, TextPicture, area,
};
use crate::colors::{BACKGROUND, DIVIDER, MUTED, OUTLINE, RAISED, TEXT, fade, mix};
use crate::playlists::{self, Item, LIST_TOP, Menu, Page, PageButton, ROW_HEIGHT, Row};
use crate::source::LINK_WORDS;
use crate::text_box::TextBox;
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
/// How far a row's text is below its top.
const TEXT_DOWN: f32 = (ROW_HEIGHT - LINE_HEIGHT) / 2.0;
/// Where a folder's name starts, after its arrow.
const FOLDER_NAME_LEFT: f32 = LEFT + EDGE + ICON_SIZE + 4.0;
/// How many names to keep ready, which is several times what fits in sight.
const MOST_NAMES: usize = 60;

// The buttons around the list.
const BUTTON_HEIGHT: f32 = 28.0;
const ADD_BUTTON: D2D_RECT_F = area(END_LEFT, 18.0, ROW_HEIGHT, ROW_HEIGHT);
const SETTINGS_BUTTON: D2D_RECT_F = area(END_LEFT - ROW_HEIGHT, 18.0, ROW_HEIGHT, ROW_HEIGHT);
const MAIN_BUTTON: D2D_RECT_F = area(LEFT, 316.0, ROOM, BUTTON_HEIGHT);
const FOOTER_TOP: f32 = 358.0;
const BACK_BUTTON: D2D_RECT_F = area(LEFT, FOOTER_TOP - 4.0, 48.0, LINE_HEIGHT + 8.0);
/// Delete or the link to Spotify, depending on the page.
const RIGHT_BUTTON: D2D_RECT_F = area(RIGHT - 114.0, FOOTER_TOP - 4.0, 114.0, LINE_HEIGHT + 8.0);

const SCROLLBAR_LEFT: f32 = RIGHT + 4.0;
const SCROLLBAR_WIDTH: f32 = 2.0;
/// It gets thicker while the mouse is on it.
const LIT_WIDTH: f32 = 4.0;
/// Where the scrollbar's space ends. All of it counts as being on the scrollbar,
/// as the bar itself is too thin to hit easily.
const SCROLLBAR_END: f32 = RIGHT + 12.0;

const PLUS_ICON: &[Shape] = &[&[[6.0, 1.5], [6.0, 10.5]], &[[1.5, 6.0], [10.5, 6.0]]];
/// Two sliders.
const SETTINGS_ICON: &[Shape] = &[
    &[[0.5, 3.5], [11.5, 3.5]],
    &[[8.5, 1.0], [8.5, 6.0]],
    &[[0.5, 8.5], [11.5, 8.5]],
    &[[3.5, 6.0], [3.5, 11.0]],
];
const CLOSED_ICON: &[Shape] = &[&[[4.5, 2.5], [8.0, 6.0], [4.5, 9.5]]];
const OPEN_ICON: &[Shape] = &[&[[2.5, 4.5], [6.0, 8.0], [9.5, 4.5]]];
/// Marks where you clicked the middle button: an arrow up and an arrow down.
const ANCHOR_ICON: &[Shape] = &[
    &[[3.5, 4.0], [6.0, 1.5], [8.5, 4.0]],
    &[[3.5, 8.0], [6.0, 10.5], [8.5, 8.0]],
];
const ANCHOR_SIZE: f32 = 20.0;

/// How fast a long name scrolls while the mouse is on it, in pixels per second.
const NAME_SPEED: f32 = 40.0;
/// How long it rests before each time round, in seconds.
const NAME_REST: f32 = 0.6;

/// How long a row takes to light up under the mouse, in seconds.
const ROW_SECONDS: f32 = 0.15;

/// The space around the text of a message.
const MESSAGE_GAP: f32 = 7.0;

// A folder's menu: two choices, as tall as rows, with a thin edge around them.
const MENU_WIDTH: f32 = 126.0;
const MENU_EDGE: f32 = 4.0;
const MENU_HEIGHT: f32 = ROW_HEIGHT * 2.0 + MENU_EDGE * 2.0;
/// From the edge of a choice to its words.
const MENU_INDENT: f32 = 8.0;

/// What the mouse is on: a row, and maybe its play button.
#[derive(Clone, Copy, PartialEq)]
pub struct Pointed {
    pub item: Item,
    pub on_play: bool,
}

/// A text box, ready to draw.
struct Field {
    text: Paragraph,
    // Where the cursor goes for each place it can be, counted from the start of
    // the text.
    places: Vec<f32>,
    cursor: usize,
    selection: Range<usize>,
    // How much of a long text is hidden on the left.
    scroll: f32,
}

impl Field {
    /// `before` is what this text box looked like until now.
    fn new(canvas: &Canvas, typed: &TextBox, room: f32, before: Option<&Field>) -> Result<Self> {
        let letters = typed.text();
        // Far more room than it needs, so that all of it is there.
        let text = canvas.prepare_row(&letters, 10_000.0)?;
        let mut places = Vec::new();
        // We show capitals, and those can take up more letters: ß becomes SS.
        let mut letter = 0;
        for small in letters.chars() {
            places.push(text.cursor_at(letter)?);
            letter += small.to_uppercase().map(char::len_utf16).sum::<usize>();
        }
        places.push(text.width);
        let cursor = typed.cursor();
        let before = before.map_or(0.0, |before| before.scroll);
        Ok(Self {
            scroll: scroll_to(places[cursor], text.width, room, before),
            text,
            places,
            cursor,
            selection: typed.selection(),
        })
    }

    fn is_empty(&self) -> bool {
        self.places.len() == 1
    }
}

/// The texts around the list, which change along with the page.
struct Words {
    heading: Paragraph,
    /// How many playlists are ticked.
    count: Option<Paragraph>,
    /// What you've typed, and what shows when you haven't.
    typed: Field,
    hint: Paragraph,
    /// The new name of the folder you're renaming.
    new_name: Option<Field>,
    no_matches: Option<Paragraph>,
    main_button: Option<Paragraph>,
    back: Option<Paragraph>,
    delete: Option<Paragraph>,
    open: Option<Paragraph>,
    message: Option<Paragraph>,
    /// The choices in a folder's menu.
    menu: Option<[(PageButton, Paragraph); 2]>,
}

/// A folder's name, how many playlists it has, and whether it's open.
struct FolderWords {
    name: TextPicture,
    count: Paragraph,
    is_open: bool,
}

/// Which playlist a name belongs to, how much room it has, and whether it's in a
/// folder.
type NameKey = (usize, u32, bool);

/// How lit up a row and its play button are by the mouse, from 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Glow {
    row: f32,
    play: f32,
}

/// The name under the mouse, which scrolls if it doesn't fit.
struct PointedName {
    // Which list and playlist it is, and how much room it has.
    key: (u32, usize, u32),
    // All of it, or `None` if it fits.
    full: Option<Paragraph>,
    since: Instant,
    // How far it has moved to the left.
    scroll: f32,
}

#[derive(Default)]
pub struct ListPainter {
    words: Option<Words>,
    folders: HashMap<usize, FolderWords>,
    no_folder: Option<Paragraph>,
    names: HashMap<NameKey, TextPicture>,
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
    pointed_name: Option<PointedName>,
    // Only the rows that are lit up, or on their way.
    glow: HashMap<Item, Glow>,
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
            self.glow.clear();
        }
        if self.version != playlists::version() || self.words.is_none() {
            self.version = playlists::version();
            self.folders.clear();
            self.words = Some(prepare_words(canvas, self.words.as_ref())?);
        }
        let rows = playlists::rows();
        if self.names.len() > MOST_NAMES {
            // Keep only the ones in sight, so that a long list doesn't fill the memory.
            let is_in_sight = |index| rows.iter().any(|row| row.item == Item::Playlist(index));
            self.names.retain(|(index, ..), _| is_in_sight(*index));
        }
        for row in rows {
            match row.item {
                Item::Playlist(index) => {
                    self.prepare_playlist(canvas, index, row.is_inside)?;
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
            self.prepare_playlist(canvas, index, false)?;
        }
        Ok(())
    }

    fn prepare_playlist(&mut self, canvas: &Canvas, index: usize, is_inside: bool) -> Result<()> {
        if let Entry::Vacant(place) = self.names.entry(name_key(index, is_inside)) {
            let name = canvas.prepare_row(&playlists::name(index), name_room(is_inside))?;
            place.insert(canvas.picture_of(&name, name_left(is_inside), TEXT_DOWN)?);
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
        let has_box = !matches!(playlists::page(), Page::Move(_)) && playlists::menu().is_none();
        has_box && (LEFT..RIGHT).contains(&x) && TEXT_BOX.contains(&y)
    }

    /// Whether this spot is on the folder that you're renaming.
    pub fn is_on_name(x: f32, y: f32) -> bool {
        let folder = playlists::renaming().map(Item::Folder);
        folder.is_some() && (LEFT..RIGHT).contains(&x) && playlists::row_at(y) == folder
    }

    /// Which place in the text you're typing is closest to the mouse.
    pub fn letter_at(&self, x: f32) -> usize {
        let Some(words) = &self.words else {
            return 0;
        };
        let (field, left) = match &words.new_name {
            Some(name) if playlists::renaming().is_some() => (name, FOLDER_NAME_LEFT),
            _ => (&words.typed, LEFT),
        };
        let away = |place: &f32| (left - field.scroll + place - x).abs();
        let places = field.places.iter().enumerate();
        let closest = places.min_by(|one, other| away(one.1).total_cmp(&away(other.1)));
        closest.map_or(0, |(letter, _)| letter)
    }

    /// Whether this spot is anywhere on the list, including its scrollbar.
    pub fn is_on_list(x: f32, y: f32) -> bool {
        let bottom = LIST_TOP + playlists::list_height();
        (LEFT..SCROLLBAR_END).contains(&x) && (LIST_TOP..bottom).contains(&y)
    }

    /// Whether this spot is on the scrollbar, or above or below it.
    pub fn is_on_bar(x: f32, y: f32) -> bool {
        let has_bar = playlists::scrollbar().is_some() && playlists::menu().is_none();
        x >= RIGHT && Self::is_on_list(x, y) && has_bar
    }

    /// Works out which of this page's buttons is at this spot, if any.
    pub fn button_at(x: f32, y: f32) -> Option<PageButton> {
        let is_on = |space: D2D_RECT_F| {
            (space.left..space.right).contains(&x) && (space.top..space.bottom).contains(&y)
        };
        // While a menu is open, only its own choices work.
        if let Some(menu) = playlists::menu() {
            let choices = menu_choices(menu).into_iter();
            let mut on = choices.filter(|(_, space)| is_on(*space));
            return on.next().map(|(button, _)| button);
        }
        let page = playlists::page();
        if page == Page::List {
            let add = is_on(ADD_BUTTON).then_some(PageButton::Add);
            return add.or(is_on(SETTINGS_BUTTON).then_some(PageButton::Settings));
        }
        if is_on(MAIN_BUTTON) {
            return Some(PageButton::Main);
        }
        if is_on(BACK_BUTTON) {
            return Some(PageButton::Back);
        }
        let button = match page {
            Page::EditFolder(_) => PageButton::Delete,
            Page::Move(_) => PageButton::Open,
            _ => return None,
        };
        is_on(RIGHT_BUTTON).then_some(button)
    }

    /// Works out which row is at this spot, if any.
    pub fn at(&self, x: f32, y: f32) -> Option<Pointed> {
        if x >= RIGHT || playlists::menu().is_some() {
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

    /// Gets the name under the mouse ready to scroll, if that's a new one.
    pub fn follow_mouse(&mut self, canvas: &Canvas, pointed: Option<Pointed>) -> Result<()> {
        let row = pointed.and_then(|pointed| {
            let rows = playlists::rows();
            rows.into_iter().find(|row| row.item == pointed.item)
        });
        let Some((Item::Playlist(index), is_inside)) = row.map(|row| (row.item, row.is_inside))
        else {
            self.pointed_name = None;
            return Ok(());
        };
        let room = pointed_room(is_inside);
        let key = (playlists::edition(), index, room as u32);
        if (self.pointed_name.as_ref()).is_some_and(|name| name.key == key) {
            return Ok(());
        }
        // Give it far more room than it needs, to find out its full width.
        let full = canvas.prepare_row(&playlists::name(index), 10_000.0)?;
        self.pointed_name = Some(PointedName {
            key,
            full: (full.width > room).then_some(full),
            since: Instant::now(),
            scroll: 0.0,
        });
        Ok(())
    }

    /// Whether any row still has to light up or go dark.
    pub fn is_fading(&self, pointed: Option<Pointed>) -> bool {
        let is_new = pointed.is_some_and(|pointed| !self.glow.contains_key(&pointed.item));
        let mut rows = self.glow.iter();
        is_new || rows.any(|(item, glow)| *glow != glow_for(*item, pointed))
    }

    /// Lights up the row under the mouse a bit more, and the others a bit less.
    /// `seconds` is how long the last step took.
    pub fn fade_rows(&mut self, pointed: Option<Pointed>, seconds: f32) {
        let step = seconds / ROW_SECONDS;
        if let Some(pointed) = pointed {
            self.glow.entry(pointed.item).or_default();
        }
        self.glow.retain(|item, glow| {
            let end = glow_for(*item, pointed);
            glow.row = end.row.clamp(glow.row - step, glow.row + step);
            glow.play = end.play.clamp(glow.play - step, glow.play + step);
            end.row > 0.0 || *glow != end
        });
    }

    /// Makes all rows dark at once, for when the list goes out of sight.
    pub fn stop_fading(&mut self) {
        self.glow.clear();
    }

    /// Whether the name under the mouse is too long, so that it has to scroll.
    pub fn has_long_name(&self) -> bool {
        (self.pointed_name.as_ref()).is_some_and(|name| name.full.is_some())
    }

    /// Moves the name under the mouse along. Gives back the part of the picture to
    /// draw again, or `None` if it's resting.
    pub fn scroll_name(&mut self) -> Option<D2D_RECT_F> {
        let name = self.pointed_name.as_mut()?;
        let distance = name.full.as_ref()?.width + SCROLL_GAP;
        let scroll = name_scroll(name.since.elapsed().as_secs_f32(), distance);
        if scroll == name.scroll {
            return None;
        }
        name.scroll = scroll;
        let item = Item::Playlist(name.key.1);
        let row = playlists::rows().into_iter().find(|row| row.item == item)?;
        Some(part_in_sight(&row, LEFT, ROOM))
    }

    /// Whether something may be on top of the rows, so that they can't be drawn on
    /// their own.
    fn is_covered(&self, rows: &[Row]) -> bool {
        let has_message = (self.words.as_ref()).is_some_and(|words| words.message.is_some());
        has_message
            || playlists::menu().is_some()
            || self.anchor.is_some()
            || rows.iter().any(|row| row.is_dragged)
    }

    /// Draws only the row under the mouse again. Like `draw_wave`, it says no if
    /// something may be on top of it.
    pub fn draw_pointed(&self, canvas: &Canvas, pointed: Option<Pointed>) -> Result<bool> {
        let rows = playlists::rows();
        if self.is_covered(&rows) {
            return Ok(false);
        }
        let row = pointed.and_then(|pointed| rows.into_iter().find(|row| row.item == pointed.item));
        let Some(row) = row else {
            return Ok(false);
        };
        self.draw_row(canvas, playlists::page(), &row, pointed, 1.0)?;
        Ok(true)
    }

    /// Where the sound wave is, if it's in sight.
    pub fn wave_space() -> Option<D2D_RECT_F> {
        if playlists::page() != Page::List {
            return None;
        }
        let row = playlists::rows().into_iter().find(|row| row.is_playing)?;
        Some(part_in_sight(&row, WAVE_LEFT, WAVE_WIDTH))
    }

    /// Draws only the sound wave again, because it moves all the time and drawing
    /// the whole list takes much longer. Says no if something is on top of it, as
    /// then the whole list has to be drawn.
    pub fn draw_wave(&self, canvas: &Canvas, pointed: Option<Pointed>) -> Result<bool> {
        let rows = playlists::rows();
        if self.is_covered(&rows) {
            return Ok(false);
        }
        let Some(row) = rows.into_iter().find(|row| row.is_playing) else {
            return Ok(false);
        };
        let is_pointed = pointed.is_some_and(|pointed| pointed.item == row.item);
        if is_pointed || self.glow.contains_key(&row.item) {
            return Ok(false); // the play button is there, or still fading
        }
        // On a whole pixel, like the row itself.
        let top = (row.top * canvas.scale).round() / canvas.scale;
        canvas.fill(
            area(WAVE_LEFT, top, WAVE_WIDTH, ROW_HEIGHT),
            canvas.colors.playing_row,
        )?;
        let middle = top + ROW_HEIGHT / 2.0;
        self.wave.draw(canvas, WAVE_LEFT, middle, TEXT)?;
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
            self.draw_playlist(canvas, index, false, MOVING_TOP, solid, false)?;
            canvas.fill(area(LEFT, TEXT_LINE_TOP, ROOM, 1.0), fade(OUTLINE, solid))?;
        } else {
            self.draw_text_box(canvas, words, solid)?;
        }

        canvas.inside(area(LEFT, LIST_TOP, ROOM, playlists::list_height()), || {
            for row in playlists::rows() {
                let pointed = pointed.filter(|pointed| pointed.item == row.item);
                self.draw_row(canvas, page, &row, pointed, solid)?;
            }
            if let Some(top) = playlists::divider() {
                canvas.fill(area(LEFT, top, ROOM, 1.0), fade(DIVIDER, solid))?;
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
        self.draw_menu(canvas, words, solid)?;
        self.draw_anchor(canvas, solid)
    }

    fn draw_menu(&self, canvas: &Canvas, words: &Words, solid: f32) -> Result<()> {
        let (Some(menu), Some(labels)) = (playlists::menu(), &words.menu) else {
            return Ok(());
        };
        let space = menu_space(menu);
        canvas.fill(space, fade(RAISED, solid))?;
        canvas.draw_outline(space, fade(OUTLINE, solid))?;
        for (button, space) in menu_choices(menu) {
            let mut color = TEXT;
            if self.lit_button == Some(button) {
                canvas.fill(space, fade(TEXT, solid))?;
                color = BACKGROUND;
            }
            let top = space.top + TEXT_DOWN;
            for (_, label) in labels.iter().filter(|label| label.0 == button) {
                canvas.draw_paragraph(label, space.left + MENU_INDENT, top, fade(color, solid))?;
            }
        }
        Ok(())
    }

    fn draw_text_box(&self, canvas: &Canvas, words: &Words, solid: f32) -> Result<()> {
        // While you rename a folder, what you type goes there instead.
        let is_typing = self.is_typing && playlists::renaming().is_none();
        // Once you've clicked, "Click to..." makes way for what you type.
        let has_typed = !words.typed.is_empty();
        if !has_typed && !is_typing {
            canvas.draw_paragraph(&words.hint, LEFT, TEXT_TOP, fade(MUTED, solid))?;
        }
        let color = if is_typing || self.is_text_lit {
            TEXT
        } else {
            OUTLINE
        };
        canvas.fill(area(LEFT, TEXT_LINE_TOP, ROOM, 1.0), fade(color, solid))?;
        self.draw_field(canvas, &words.typed, LEFT, TEXT_TOP, is_typing, solid)?;

        if let Some(text) = &words.no_matches {
            canvas.draw_paragraph(text, LEFT, LIST_TOP + 3.0, fade(MUTED, solid))?;
        }
        Ok(())
    }

    /// Draws what's in a text box, with its cursor or selection if you're typing
    /// there.
    fn draw_field(
        &self,
        canvas: &Canvas,
        field: &Field,
        left: f32,
        top: f32,
        is_typing: bool,
        solid: f32,
    ) -> Result<()> {
        let start = left - field.scroll;
        let place = |letter: usize| (start + field.places[letter]).round();
        canvas.inside(area(left, top, RIGHT - left, LINE_HEIGHT), || {
            canvas.draw_paragraph(&field.text, start, top, fade(TEXT, solid))?;
            if !is_typing {
                return Ok(());
            }
            if field.selection.is_empty() {
                if self.is_marker_on {
                    // The marker that shows where your next letter goes.
                    let marker = area(place(field.cursor), top + 3.0, 1.0, LINE_HEIGHT - 6.0);
                    canvas.fill(marker, fade(TEXT, solid))?;
                }
                return Ok(());
            }
            // The selection swaps the colours.
            let from = place(field.selection.start);
            let width = place(field.selection.end) - from;
            let space = area(from, top + 1.0, width, LINE_HEIGHT - 2.0);
            canvas.fill(space, fade(TEXT, solid))?;
            canvas.inside(space, || {
                canvas.draw_paragraph(&field.text, start, top, fade(BACKGROUND, solid))
            })
        })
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
            for (button, space, icon) in [
                (PageButton::Settings, SETTINGS_BUTTON, SETTINGS_ICON),
                (PageButton::Add, ADD_BUTTON, PLUS_ICON),
            ] {
                let mut color = TEXT;
                if is_lit(button) {
                    canvas.fill(space, fade(TEXT, solid))?;
                    color = BACKGROUND;
                }
                let (left, top) = (space.left + END_GAP, space.top + END_GAP);
                canvas.draw_icon(icon, left, top, fade(color, solid))?;
            }
        }
        if let Some(label) = &words.main_button {
            // Saving a folder is the main thing to do on its page, but it needs a
            // name first. For moving, the button is only a side step.
            let is_form = !matches!(page, Page::Move(_));
            let mut color = TEXT;
            if is_form && !words.typed.is_empty() {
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
        if let Some(open) = &words.open {
            let color = if is_lit(PageButton::Open) {
                TEXT
            } else {
                MUTED
            };
            let left = (RIGHT - open.width).round();
            canvas.draw_paragraph(open, left, FOOTER_TOP, fade(color, solid))?;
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
        let glow = self.glow.get(&row.item).copied().unwrap_or_default();
        let is_picked = row.is_selected && !row.is_playing;
        let light = if row.is_dragged || row.is_held || is_picked {
            1.0
        } else {
            glow.row
        };
        let space = area(LEFT, top, ROOM, ROW_HEIGHT);
        if row.is_dragged {
            // It moves over the others, so hide them.
            canvas.fill(space, fade(BACKGROUND, solid))?;
        }
        let (back, strength) = if row.is_playing {
            (canvas.colors.playing_row, 1.0)
        } else {
            (canvas.colors.lit_row, light)
        };
        canvas.fill(space, fade(back, back.a * strength * solid))?;

        // What's at the right end takes the place of a long name.
        // `name_left` is how much of the name you still see there.
        let name_left = if page != Page::List {
            0.0
        } else if !has_end(row) {
            1.0
        } else if row.is_playing {
            light * (1.0 - light) // from the wave to the play button
        } else {
            1.0 - light
        };
        let end_left = if page == Page::List && row.is_playing && light < 1.0 {
            END_LEFT.min(WAVE_LEFT - WAVE_GAP) // the wave needs a bit more
        } else {
            END_LEFT
        };
        if name_left == 1.0 {
            self.draw_name(canvas, page, row, top, solid, pointed.is_some())?;
        } else {
            let before = area(LEFT, top, end_left - LEFT, ROW_HEIGHT);
            canvas.inside(before, || {
                self.draw_name(canvas, page, row, top, solid, pointed.is_some())
            })?;
            if name_left > 0.0 {
                let end = area(end_left, top, RIGHT - end_left, ROW_HEIGHT);
                canvas.inside(end, || {
                    self.draw_name(canvas, page, row, top, solid * name_left, pointed.is_some())
                })?;
            }
        }

        if page != Page::List {
            draw_tick(canvas, row.is_ticked, top, solid)?;
        } else if has_end(row) {
            // The mouse swaps the wave for the play button.
            if row.is_playing && light < 1.0 {
                let color = fade(TEXT, solid * (1.0 - light));
                let middle = top + ROW_HEIGHT / 2.0;
                self.wave.draw(canvas, WAVE_LEFT, middle, color)?;
            }
            if light > 0.0 {
                draw_play_button(canvas, glow.play, top, solid * light)?;
            }
        }
        // Last, so that the right end doesn't cover these.
        if row.is_dragged {
            canvas.draw_outline(space, fade(TEXT, solid))?;
        }
        if row.is_playing {
            canvas.draw_brackets(space, BRACKET_LENGTH, fade(TEXT, solid))?;
        }
        Ok(())
    }

    /// Draws what's on a row, apart from its right end.
    fn draw_name(
        &self,
        canvas: &Canvas,
        page: Page,
        row: &Row,
        top: f32,
        solid: f32,
        is_pointed: bool,
    ) -> Result<()> {
        match row.item {
            Item::Playlist(index) => {
                self.draw_playlist(canvas, index, row.is_inside, top, solid, is_pointed)?;
            }
            Item::Folder(index) => {
                self.draw_folder(canvas, page, index, row.is_dragged, top, solid)?;
            }
            Item::NoFolder => {
                if let Some(text) = &self.no_folder {
                    let top = top + TEXT_DOWN;
                    canvas.draw_paragraph(text, LEFT + EDGE, top, fade(MUTED, solid))?;
                }
            }
        }
        Ok(())
    }

    /// Draws a folder's arrow, its name and how many playlists are in it.
    fn draw_folder(
        &self,
        canvas: &Canvas,
        page: Page,
        index: usize,
        is_dragged: bool,
        top: f32,
        solid: f32,
    ) -> Result<()> {
        let Some(folder) = self.folders.get(&index) else {
            return Ok(());
        };
        // On the pages for moving, folders don't open and there's no count.
        if page != Page::List {
            canvas.draw_text_picture(&folder.name, top, solid);
            return Ok(());
        }
        // It's closed for as long as you drag it.
        let icon = if folder.is_open && !is_dragged {
            OPEN_ICON
        } else {
            CLOSED_ICON
        };
        canvas.draw_icon(icon, LEFT + EDGE, top + END_GAP, fade(TEXT, solid))?;

        let text_top = top + TEXT_DOWN;
        let new_name = (self.words.as_ref())
            .and_then(|words| words.new_name.as_ref())
            .filter(|_| playlists::renaming() == Some(index));
        if let Some(name) = new_name {
            // The name is a text box now, with a line below it.
            let left = FOLDER_NAME_LEFT;
            let line = area(left, top + ROW_HEIGHT - 1.0, RIGHT - left, 1.0);
            canvas.fill(line, fade(TEXT, solid))?;
            return self.draw_field(canvas, name, left, text_top, true, solid);
        }
        let left = (RIGHT - EDGE - folder.count.width).round();
        canvas.draw_paragraph(&folder.count, left, text_top, fade(MUTED, solid))?;
        canvas.draw_text_picture(&folder.name, top, solid);
        Ok(())
    }

    /// Draws a playlist's cover and name.
    fn draw_playlist(
        &self,
        canvas: &Canvas,
        index: usize,
        is_inside: bool,
        top: f32,
        solid: f32,
        is_pointed: bool,
    ) -> Result<()> {
        let left = if is_inside { LEFT + INDENT } else { LEFT };
        let cover_top = top + (ROW_HEIGHT - COVER_SIZE) / 2.0;
        let square = area(left + EDGE, cover_top, COVER_SIZE, COVER_SIZE);
        match self.covers.get(&index) {
            Some(cover) => canvas.draw_bitmap(cover, square, solid),
            None => canvas.draw_outline(square, fade(OUTLINE, solid))?,
        }
        let color = fade(TEXT, solid);
        let left = name_left(is_inside);
        let text_top = top + TEXT_DOWN;
        let pointed = (self.pointed_name.as_ref()).filter(|name| is_pointed && name.key.1 == index);
        if let Some(name) = pointed
            && let Some(full) = &name.full
            && name.scroll > 0.0
        {
            // A second copy follows the first, so it runs smoothly back round.
            let room = area(left, top, pointed_room(is_inside), ROW_HEIGHT);
            let start = left - name.scroll;
            return canvas.inside(room, || {
                canvas.draw_paragraph(full, start, text_top, color)?;
                canvas.draw_paragraph(full, start + full.width + SCROLL_GAP, text_top, color)
            });
        }
        if let Some(name) = self.names.get(&name_key(index, is_inside)) {
            canvas.draw_text_picture(name, top, solid);
        }
        Ok(())
    }
}

/// Draws the small box at a row's right end, which you can tick.
fn draw_tick(canvas: &Canvas, is_ticked: bool, top: f32, solid: f32) -> Result<()> {
    let gap = (ROW_HEIGHT - TICK_SIZE) / 2.0;
    let tick = area(END_LEFT + gap, top + gap, TICK_SIZE, TICK_SIZE);
    if is_ticked {
        canvas.fill(tick, fade(TEXT, solid))
    } else {
        canvas.draw_outline(tick, fade(OUTLINE, solid))
    }
}

/// Draws a row's play button. It swaps its colours when the mouse is on it: `light`
/// is how far that has got, from 0 to 1.
fn draw_play_button(canvas: &Canvas, light: f32, top: f32, solid: f32) -> Result<()> {
    let block = area(END_LEFT, top, ROW_HEIGHT, ROW_HEIGHT);
    canvas.fill(block, fade(TEXT, light * solid))?;
    let color = fade(mix(TEXT, BACKGROUND, light), solid);
    canvas.draw_icon(PLAY_ICON, END_LEFT + END_GAP, top + END_GAP, color)
}

/// How lit up a row should be, when the mouse is on `pointed`.
fn glow_for(item: Item, pointed: Option<Pointed>) -> Glow {
    match pointed {
        Some(pointed) if pointed.item == item => Glow {
            row: 1.0,
            play: pointed.on_play as u8 as f32,
        },
        _ => Glow::default(),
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

/// The extra space in front of the playlists that are inside a folder.
fn indent(is_inside: bool) -> f32 {
    if is_inside { INDENT } else { 0.0 }
}

/// Which picture of a playlist's name to use. It looks different inside a folder,
/// and on the pages where there's less room.
fn name_key(index: usize, is_inside: bool) -> NameKey {
    (index, name_room(is_inside) as u32, is_inside)
}

/// Where a playlist's name starts.
fn name_left(is_inside: bool) -> f32 {
    LEFT + indent(is_inside) + EDGE + COVER_SIZE + COVER_GAP
}

/// How much room there is for a playlist's name.
fn name_room(is_inside: bool) -> f32 {
    let end = if playlists::page() == Page::List {
        EDGE
    } else {
        ROW_HEIGHT
    };
    RIGHT - name_left(is_inside) - end
}

/// The same while the mouse is on it, as the play button takes up the end then.
fn pointed_room(is_inside: bool) -> f32 {
    RIGHT - name_left(is_inside) - ROW_HEIGHT
}

/// The part of a row that's in sight, from `left` and `width` wide.
fn part_in_sight(row: &Row, left: f32, width: f32) -> D2D_RECT_F {
    let top = row.top.max(LIST_TOP);
    let bottom = (row.top + ROW_HEIGHT).min(LIST_TOP + playlists::list_height());
    area(left, top, width, bottom - top)
}

/// Whether a row has something at its right end: the wave or the play button.
fn has_end(row: &Row) -> bool {
    matches!(row.item, Item::Playlist(_)) && !row.is_dragged
}

/// How far a long name has scrolled, this long after the mouse got there. It rests,
/// goes all the way round, and then does that again.
fn name_scroll(seconds: f32, distance: f32) -> f32 {
    let round = NAME_REST + distance / NAME_SPEED;
    (seconds % round - NAME_REST).max(0.0) * NAME_SPEED
}

fn menu_space(menu: Menu) -> D2D_RECT_F {
    // It opens at the mouse, but never sticks out of the list.
    let bottom = LIST_TOP + playlists::list_height();
    let left = menu.place.0.clamp(LEFT, RIGHT - MENU_WIDTH).round();
    let top = menu.place.1.min(bottom - MENU_HEIGHT).round();
    area(left, top, MENU_WIDTH, MENU_HEIGHT)
}

/// The menu's choices, and where each of them is.
fn menu_choices(menu: Menu) -> [(PageButton, D2D_RECT_F); 2] {
    let space = menu_space(menu);
    let (left, top) = (space.left + MENU_EDGE, space.top + MENU_EDGE);
    let width = MENU_WIDTH - MENU_EDGE * 2.0;
    [
        (PageButton::Rename, area(left, top, width, ROW_HEIGHT)),
        (
            PageButton::Edit,
            area(left, top + ROW_HEIGHT, width, ROW_HEIGHT),
        ),
    ]
}

/// How much to hide on the left of a text, so that its cursor is in sight. This
/// moves it as little as possible from where it was.
fn scroll_to(cursor: f32, width: f32, room: f32, before: f32) -> f32 {
    let room = room - 1.0; // the cursor needs a little room too
    let furthest = (width - room).max(0.0);
    before.max(cursor - room).min(cursor).clamp(0.0, furthest)
}

fn message_space(message: &Paragraph) -> D2D_RECT_F {
    let height = message.height + MESSAGE_GAP * 2.0;
    let top = LIST_TOP + playlists::list_height() - height;
    area(LEFT, top, ROOM, height)
}

fn prepare_folder(canvas: &Canvas, index: usize) -> Result<FolderWords> {
    let (name, count, is_open) = playlists::folder(index);
    let room = RIGHT - EDGE - ROW_HEIGHT - FOLDER_NAME_LEFT;
    let count = canvas.prepare_row(&count.to_string(), ROOM)?;
    // On the pages for moving, there's no arrow in front.
    let left = if playlists::page() == Page::List {
        FOLDER_NAME_LEFT
    } else {
        LEFT + EDGE
    };
    let name = canvas.prepare_row(&name, room)?;
    Ok(FolderWords {
        name: canvas.picture_of(&name, left, TEXT_DOWN)?,
        count,
        is_open,
    })
}

/// `before` is what they were until now.
fn prepare_words(canvas: &Canvas, before: Option<&Words>) -> Result<Words> {
    let page = playlists::page();
    let row = |text: &str| canvas.prepare_row(text, ROOM);
    let (heading, hint, main_button) = match page {
        Page::List if playlists::renaming().is_some() => ("Enter to save", "Click to filter", None),
        Page::List => ("Playlists", "Click to filter", None),
        Page::Move(_) => ("Move to folder", "", Some("New folder")),
        Page::NewFolder => ("New folder", "Click to name it", Some("Create")),
        Page::EditFolder(_) => ("Edit folder", "Click to name it", Some("Save")),
    };
    let is_form = matches!(page, Page::NewFolder | Page::EditFolder(_));

    let old = before.map(|words| &words.typed);
    let typed = Field::new(canvas, &playlists::typed(), ROOM, old)?;
    let new_name = match playlists::renaming() {
        Some(_) => {
            let old = before.and_then(|words| words.new_name.as_ref());
            let room = RIGHT - FOLDER_NAME_LEFT;
            Some(Field::new(canvas, &playlists::new_name(), room, old)?)
        }
        None => None,
    };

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
    let menu = match playlists::menu() {
        Some(_) => Some([
            (PageButton::Rename, row("Rename")?),
            (PageButton::Edit, row("Edit playlists")?),
        ]),
        None => None,
    };
    Ok(Words {
        menu,
        heading: row(heading)?,
        count: maybe(is_form, &playlists::tick_count().to_string())?,
        typed,
        hint: row(hint)?,
        new_name,
        no_matches: maybe(playlists::has_no_matches(), "No matches")?,
        main_button: main_button.map(row).transpose()?,
        back: maybe(page != Page::List, "Back")?,
        delete: maybe(matches!(page, Page::EditFolder(_)), delete)?,
        open: maybe(matches!(page, Page::Move(_)), LINK_WORDS)?,
        message: message.transpose()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_cursor_in_sight() {
        // Everything fits, so nothing moves.
        assert_eq!(scroll_to(50.0, 50.0, 101.0, 30.0), 0.0);
        // At the end of a long text, back a little, and then to the start.
        assert_eq!(scroll_to(300.0, 300.0, 101.0, 0.0), 200.0);
        assert_eq!(scroll_to(250.0, 300.0, 101.0, 200.0), 200.0);
        assert_eq!(scroll_to(150.0, 300.0, 101.0, 200.0), 150.0);
        assert_eq!(scroll_to(0.0, 300.0, 101.0, 150.0), 0.0);
        // Deleting letters brings back what was hidden.
        assert_eq!(scroll_to(250.0, 250.0, 101.0, 200.0), 150.0);
    }

    #[test]
    fn rows_light_up_and_go_dark_again() {
        let mut list = ListPainter::default();
        let on = |index, on_play| {
            Some(Pointed {
                item: Item::Playlist(index),
                on_play,
            })
        };
        assert!(!list.is_fading(None) && list.is_fading(on(1, false)));
        list.fade_rows(on(1, true), ROW_SECONDS / 2.0);
        let half = Glow {
            row: 0.5,
            play: 0.5,
        };
        assert_eq!(list.glow[&Item::Playlist(1)], half);
        list.fade_rows(on(1, true), 9.0);
        assert!(!list.is_fading(on(1, true)) && list.is_fading(on(1, false)));
        // On to the next one, and then away.
        list.fade_rows(on(2, false), 9.0);
        assert!(!list.is_fading(on(2, false)) && list.is_fading(None));
        list.fade_rows(None, 9.0);
        assert!(!list.is_fading(None) && list.glow.is_empty());
    }

    #[test]
    fn long_names_rest_and_go_round_again() {
        // 80 pixels takes 2 seconds, after resting.
        let at = |seconds| name_scroll(seconds, 80.0);
        assert_eq!((at(0.0), at(NAME_REST)), (0.0, 0.0));
        assert!((at(NAME_REST + 1.0) - 40.0).abs() < 0.01);
        assert!(at(NAME_REST + 1.99) > 79.0);
        assert_eq!(at(NAME_REST + 2.1), 0.0);
        assert!((at(NAME_REST * 2.0 + 3.0) - 40.0).abs() < 0.01);
    }
}
