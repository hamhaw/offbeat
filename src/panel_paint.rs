// Draws the panel's contents. The tools it uses are in canvas.rs.
//
// The picture always has two parts: playlists on the left, and the player on the
// right. The left one stays cut off until you slide it out.

use std::cell::Cell;

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::core::Result;

use crate::buttons::{
    BLOCK_SIZE, Button, CLOSE_LIST_ICON, FADE_SECONDS, OPEN_LIST_ICON, draw_button, update_icon,
};
use crate::canvas::{
    BIG_COVER_RADIUS, Canvas, Corners, DIGIT_HEIGHT, LINE_HEIGHT, PreparedLine, Shape, area,
};
use crate::colors::{ACRYLIC, BACKGROUND, CLASSIC, DIVIDER, MUTED, OUTLINE, TEXT, fade, mix};
use crate::media::{NowPlaying, Played};
use crate::paint::{Motion, ease};
use crate::pixels::Pixel;
use crate::playlists::{self, PageButton};
use crate::playlists_paint::{ListPainter, Pointed};
use crate::setup::{self, Press};
use crate::setup_paint::SetupPainter;
use crate::source::{LINK_WORDS, Link};
use crate::update;
use crate::volume;
use crate::window::BAR_WIDTH;

// Sizes at 100% display scaling. "Top" is counted from the top of the panel.
/// With the playlists out, the panel is exactly as wide as the bar.
pub const PANEL_WIDTH: i32 = BAR_WIDTH;
pub const PANEL_HEIGHT: i32 = 396;
const PADDING: f32 = 16.0;
const PLAYER_WIDTH: f32 = 232.0;
/// The playlists get the space that the player leaves.
const SIDE_WIDTH: f32 = PANEL_WIDTH as f32 - PLAYER_WIDTH;
// The edges of the player's contents, and the space between them.
const LEFT: f32 = SIDE_WIDTH + PADDING;
const RIGHT: f32 = PANEL_WIDTH as f32 - PADDING;
const ROOM: f32 = RIGHT - LEFT;
/// The brackets in the corners. There's nothing else in the rows that they're in at
/// the top, and `Canvas::grow` counts on that.
const CORNERS: Corners = Corners {
    gap: 4.0,
    length: 12.0,
};

const TITLE_SIZE: f32 = 14.0;
const TEXT_SIZE: f32 = 11.0;

const LIST_BUTTON_TOP: f32 = 16.0;
const HEADING_TOP: f32 = 23.0;
/// The button for updating goes right next to the one for the playlists.
const UPDATE_LEFT: f32 = LEFT + BLOCK_SIZE + 2.0;

/// Spotify's own icon, which their rules want next to anything that comes from
/// them. It has to stay as it is: at least 21 pixels wide, with half of that
/// empty around it, and never stretched, turned or in another colour.
static LOGO: &[u8] = include_bytes!("../assets/spotify-icon.png");
/// This leaves a bit more than 21, as the file has a thin empty edge.
const LOGO_SIZE: f32 = 22.0;
const LOGO_TOP: f32 = 19.0;
/// How far the heading moves over to make room for it.
const LOGO_ROOM: f32 = LOGO_SIZE + 11.0;
/// How much room the words of the link take.
const LINK_WIDTH: f32 = 90.0;
/// The part of the panel that both of them move in.
const HEADING_LEFT: f32 = UPDATE_LEFT + BLOCK_SIZE;
const HEADING_SPACE: D2D_RECT_F = area(HEADING_LEFT, 17.0, PANEL_WIDTH as f32 - HEADING_LEFT, 26.0);
const COVER_TOP: f32 = 52.0;

// The volume: a line as tall as the cover, to the right of it, with a small
// number underneath.
const VOLUME_LEFT: f32 = RIGHT + 7.0;
const VOLUME_WIDTH: f32 = 2.0;
const VOLUME_TOP: f32 = COVER_TOP;
const VOLUME_BOTTOM: f32 = COVER_TOP + ROOM;
/// How far above and below the line still counts as being on it.
const VOLUME_REACH: f32 = 6.0;
const NUMBER_TOP: f32 = VOLUME_BOTTOM + 4.0;

const TITLE_TOP: f32 = 262.0;
const ARTIST_TOP: f32 = 284.0;
const ALBUM_TOP: f32 = 302.0;
const PROGRESS_TOP: f32 = 328.0;
/// How far above and below the line still counts as being on it.
const PROGRESS_REACH: f32 = 8.0;
/// The marker that shows where you are on the line.
const MARKER_WIDTH: f32 = 3.0;
const MARKER_HEIGHT: f32 = 9.0;
const TIMES_TOP: f32 = 334.0;
const BUTTONS_TOP: f32 = 352.0;

/// From the left of one button to the left of the next, so that the first and
/// last line up with the edges of the cover.
const BUTTON_STEP: f32 = 43.0;

/// The button that opens Spotify, which shows while nothing is playing.
const OPEN_TOP: f32 = 124.0;

/// The panel's buttons: a row from left to right, then the two at the top.
pub const PANEL_BUTTONS: [Button; 7] = [
    Button::Shuffle,
    Button::Previous,
    Button::PlayPause,
    Button::Next,
    Button::Repeat,
    Button::Update,
    Button::Playlists,
];
/// Where the button for updating is in there.
const UPDATE_INDEX: usize = 5;

/// The song's names, from top to bottom.
const NAMES: [Link; 3] = [Link::Song, Link::Artist, Link::Album];
/// How bright they are while the mouse is somewhere else. 0 is dimmed, 1 is as
/// bright as they get, and halfway is the usual grey.
const NAMES_AT_REST: [f32; 3] = [1.0, 0.5, 0.5];
/// How long a name takes to go all the way from dimmed to bright, in seconds. The
/// words at the top take as long to change.
const NAME_SECONDS: f32 = 0.25;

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
    on_line: bool,
    on_link: Option<Link>,
    name_light: [f32; 3],
    link_in: f32,
    dragged: Option<f32>,
    side_open: bool,
    setup_version: u32,
    list_version: u32,
    volume: Option<f32>,
    pointed: Option<Press>,
    quit_light: f32,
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
    /// Whether the mouse is on the progress line.
    pub on_line: bool,
    /// The link to Spotify under the mouse, if there is one.
    pub on_link: Option<Link>,
    // How bright each of the song's names is now.
    name_light: [f32; 3],
    // How far the words at the top have changed into a link, from 0 to 1.
    link_in: f32,
    /// Where the line is being dragged to, from 0 to 1.
    pub dragged: Option<f32>,
    /// Whether the playlists are out, or on their way.
    pub side_open: bool,
    /// How far out they are so far, from 0 to 1.
    pub side: f32,
    logo: Option<ID2D1Bitmap>,
    /// How far in Spotify's logo has slid, from 0 to 1.
    pub logo_in: f32,
    /// How far the button for updating has turned, from 0 to 1. It goes round once
    /// each time the panel opens, so that you notice it.
    pub turn: f32,
    setup: SetupPainter,
    /// The setup button under the mouse, if there is one.
    pub pointed: Option<Press>,
    pub list: ListPainter,
    // Whether music is playing, and not paused.
    is_playing: bool,
    /// Where the mouse is in the window, if it's there.
    pub mouse: Option<(i32, i32)>,
    // How many real pixels are cut off the left of the picture, and off the top.
    cut: i32,
    cut_top: i32,
    // For putting each frame together while the panel opens or closes. The real
    // picture stays as it is, so that the song can still change meanwhile.
    opening: Option<Canvas>,
    // The playlists' side, drawn once and kept only while it slides. The numbers
    // are the versions that it shows.
    side_picture: Option<((u32, u32), Vec<Pixel>)>,
    // What the picture shows now, or `None` if it needs drawing again.
    drawn: Option<Look>,
    // The same, for only the playlists' side.
    drawn_side: Option<(u32, u32, Option<Press>, f32)>,
}

thread_local! {
    // Whether you've seen the logo slide in. The panel forgets everything when it
    // closes, so this is kept outside of it.
    static LOGO_ARRIVED: Cell<bool> = const { Cell::new(false) };
}

/// Getting it ready, and which song it's for.
impl PanelPainter {
    pub fn new(window: HWND, has_glass: bool) -> Result<PanelPainter> {
        let canvas = Canvas::new(window, if has_glass { ACRYLIC } else { CLASSIC })?;
        Ok(PanelPainter {
            logo: canvas.prepare_cover(LOGO, LOGO_SIZE, 0.0)?,
            logo_in: first_logo_in(),
            turn: 0.0,
            cut: (SIDE_WIDTH * canvas.scale).round() as i32,
            canvas,
            cut_top: 0,
            opening: None,
            current: None,
            old: None,
            buttons: Vec::new(),
            glow: [0.0; PANEL_BUTTONS.len()],
            on_line: false,
            on_link: None,
            name_light: NAMES_AT_REST,
            link_in: 0.0,
            dragged: None,
            side_open: false,
            side: 0.0,
            setup: SetupPainter::default(),
            pointed: None,
            list: ListPainter::default(),
            is_playing: false,
            mouse: None,
            side_picture: None,
            drawn: None,
            drawn_side: None,
        })
    }

    /// Switches between the colours that go on glass and the solid ones.
    pub fn set_glass(&mut self, has_glass: bool) {
        self.canvas.colors = if has_glass { ACRYLIC } else { CLASSIC };
        // These still have the old ones.
        self.opening = None;
        self.side_picture = None;
        self.drawn = None;
        self.drawn_side = None;
    }

    /// Gets a new song's text, cover and buttons ready. `None` means nothing is
    /// playing, which is also what we hear when Spotify is closed.
    pub fn set_song(&mut self, song: Option<&NowPlaying>) -> Result<()> {
        self.drawn = None;
        self.buttons.clear();
        self.is_playing = song.is_some_and(|song| song.is_playing);
        let Some(song) = song else {
            self.current = None;
            self.dragged = None;
            return Ok(());
        };
        for button in PANEL_BUTTONS {
            self.buttons.push((button.icon(song), button.is_on(song)));
        }
        let line = |text: &str, size| self.canvas.prepare_line(text, size, ROOM);
        let mut prepared = PreparedSong {
            title: line(&song.title, TITLE_SIZE)?,
            artist: line(&song.artist, TEXT_SIZE)?,
            album: line(&song.album, TEXT_SIZE)?,
            cover: None,
        };
        // The cover is a square, as wide as the text.
        let cover = self
            .canvas
            .prepare_cover(&song.cover, ROOM, BIG_COVER_RADIUS);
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
        // You were dragging along a song that has now finished.
        self.dragged = None;
    }

    pub fn forget_old_song(&mut self) {
        self.old = None;
    }

    pub fn has_song(&self) -> bool {
        !self.buttons.is_empty()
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

    /// Whether Spotify's logo belongs at the top. Until we're connected, we don't
    /// use Spotify's service. Everything we show comes from Windows instead.
    pub fn wants_logo(&self) -> bool {
        setup::has_answered()
    }
}

/// Showing it, and drawing the whole of it.
impl PanelPainter {
    /// Shows the picture with its bottom right corner at this spot, so the player
    /// stays still while the playlists slide out. `shown` is how far the panel has
    /// grown upwards from there, from 0 to 1. On glass, `held_back` is how far below the
    /// top that starts.
    pub fn show(
        &mut self,
        right: i32,
        bottom: i32,
        shown: f32,
        held_back: Option<f32>,
    ) -> Result<()> {
        let scale = self.canvas.scale;
        let whole = (
            (self.canvas.width * scale).round() as i32,
            (self.canvas.height * scale).round() as i32,
        );
        // Windows can't show a window with no height at all, so leave a pixel.
        self.cut_top = ((whole.1 as f32 * (1.0 - shown)).round() as i32).min(whole.1 - 1);
        let cut = POINT {
            x: self.cut,
            y: self.cut_top,
        };
        let position = Some(POINT {
            x: right - (whole.0 - cut.x),
            y: bottom - (whole.1 - cut.y),
        });
        if shown == 1.0 {
            self.opening = None; // only needed on the way
            return self.canvas.show(position, 1.0, cut);
        }

        let mut frame = match self.opening.take() {
            Some(frame) => frame,
            None => self.canvas.another()?,
        };
        // On glass, everything is there from the start. Fading it in would leave the
        // glass empty at first.
        let solid = if held_back.is_some() { 1.0 } else { shown };
        let held_back = held_back.unwrap_or_default();
        frame.grow(&self.canvas, cut, solid, held_back, CORNERS);
        // That last pixel shouldn't be seen.
        let solid = if shown == 0.0 { 0.0 } else { 1.0 };
        frame.show(position, solid, cut)?;
        self.opening = Some(frame);
        Ok(())
    }

    /// Draws the picture again, but only if something on it has changed. Says
    /// whether it did.
    pub fn draw(&mut self, motion: &Motion) -> Result<bool> {
        let look = Look {
            scroll: motion.scroll,
            seconds: motion.progress.as_ref().map(|played| played.seconds),
            glow: self.glow,
            on_line: self.on_line,
            on_link: self.on_link,
            name_light: self.name_light,
            link_in: self.link_in,
            dragged: self.dragged,
            side_open: self.side_open,
            setup_version: setup::version(),
            list_version: playlists::version(),
            volume: volume::level(),
            pointed: self.pointed,
            quit_light: self.setup.quit_light,
        };
        if motion.change.is_none() && self.drawn.as_ref() == Some(&look) {
            return Ok(false);
        }

        // The player changes much more often than the playlists, for example while
        // a long title moves. So leave the playlists alone if we can.
        let light = self.setup.quit_light;
        let side_look = (setup::version(), playlists::version(), self.pointed, light);
        // While it slides, `slide_to` draws it.
        let is_sliding = self.is_sliding() && self.side_picture.is_some();
        let is_side_drawn = is_sliding || self.drawn_side == Some(side_look);
        let mut part = area(0.0, 0.0, self.canvas.width, self.canvas.height);
        if is_side_drawn {
            part.left = LEFT;
        } else if self.side > 0.0 {
            self.prepare_side()?;
        }
        self.canvas.draw_part(part, || {
            if is_side_drawn {
                self.draw_corners()?;
            } else {
                self.draw_side()?;
            }
            self.draw_heading()?;
            self.draw_volume()?;
            self.draw_list_button()?;
            self.draw_update_button()?;
            if !self.has_song() {
                return self.draw_no_song();
            }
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
        self.drawn_side = (!is_sliding).then_some(side_look);
        Ok(true)
    }

    fn draw_corners(&self) -> Result<()> {
        let start = (self.cut as f32 / self.canvas.scale, 0.0);
        self.canvas.draw_corners(start, CORNERS.gap, CORNERS.length)
    }
}

/// Drawing the top: the buttons there, and the heading with Spotify's logo.
impl PanelPainter {
    /// Draws the button that slides the playlists out. It's always there.
    fn draw_list_button(&self) -> Result<()> {
        let index = PANEL_BUTTONS.len() - 1;
        let (left, top) = place_of(index);
        let block = area(left, top, BLOCK_SIZE, BLOCK_SIZE);
        self.canvas.draw_outline(block, OUTLINE)?;
        // It stays fully lit while they're out.
        let (icon, glow) = if self.side_open {
            (CLOSE_LIST_ICON, 1.0)
        } else {
            (OPEN_LIST_ICON, self.glow[index])
        };
        draw_button(&self.canvas, icon, left, top, glow)
    }

    /// Draws the button for updating, if there's a new version.
    fn draw_update_button(&self) -> Result<()> {
        if !update::is_ready() {
            return Ok(());
        }
        let (left, top) = place_of(UPDATE_INDEX);
        // Starts and stops gently.
        let eased = self.turn * self.turn * (3.0 - 2.0 * self.turn);
        let (circle, tip) = update_icon(eased);
        let glow = self.glow[UPDATE_INDEX];
        draw_button(&self.canvas, &[&circle, &tip], left, top, glow)
    }

    /// Whether the button for updating still has to go round.
    pub fn has_to_turn(&self) -> bool {
        update::is_ready() && self.turn < 1.0
    }

    /// Turns the button for updating to here, from 0 to 1 (all the way round).
    pub fn turn_to(&mut self, turn: f32) -> Result<()> {
        self.turn = turn;
        let space = area(UPDATE_LEFT, LIST_BUTTON_TOP, BLOCK_SIZE, BLOCK_SIZE);
        self.canvas.draw_part(space, || self.draw_update_button())
    }

    /// Draws the heading. As Spotify's logo slides in from the edge, the words
    /// move over to make room.
    fn draw_heading(&self) -> Result<()> {
        let eased = ease(self.logo_in);
        let right = RIGHT - LOGO_ROOM * eased;
        // The words say what a click does while the mouse is there. The usual ones
        // fade out first, and then the others fade in.
        let on_update = self.glow[UPDATE_INDEX];
        let (other, change) = if on_update > self.link_in {
            ("Update ready", on_update)
        } else {
            (LINK_WORDS, self.link_in)
        };
        let (words, color) = if change > 0.5 {
            (other, fade(TEXT, change * 2.0 - 1.0))
        } else {
            ("Now playing", fade(MUTED, 1.0 - change * 2.0))
        };
        self.canvas
            .draw_text_right(words, TEXT_SIZE, right, HEADING_TOP, color)?;
        if let Some(logo) = &self.logo
            && eased > 0.0
        {
            // It starts just outside the panel, where it can't be seen.
            let start = PANEL_WIDTH as f32;
            let left = start + (RIGHT - LOGO_SIZE - start) * eased;
            let place = area(left, LOGO_TOP, LOGO_SIZE, LOGO_SIZE);
            self.canvas.draw_bitmap(logo, place, 1.0);
        }
        Ok(())
    }

    /// Draws only the heading again, for while the logo slides in or out.
    fn redraw_heading(&self) -> Result<()> {
        self.canvas.draw_part(HEADING_SPACE, || self.draw_heading())
    }

    /// Moves Spotify's logo to here, from 0 (outside) to 1 (in its place).
    pub fn slide_logo_to(&mut self, logo_in: f32) -> Result<()> {
        self.logo_in = logo_in;
        LOGO_ARRIVED.set(logo_in == 1.0);
        self.redraw_heading()
    }
}

/// Drawing the song and everything around it.
impl PanelPainter {
    /// Draws a song's cover, title, artist and album. `offset` moves the text
    /// sideways, and `solid` fades it, from 0 (invisible) to 1.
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
        let square = area(LEFT, COVER_TOP, ROOM, ROOM);
        canvas.draw_cover(song.cover.as_ref(), square, BIG_COVER_RADIUS)?;
        let left = LEFT + offset;
        let lines = [
            (&song.title, TITLE_TOP),
            (&song.artist, ARTIST_TOP),
            (&song.album, ALBUM_TOP),
        ];
        canvas.inside(area(LEFT, 0.0, ROOM, canvas.height), || {
            for ((line, top), light) in lines.into_iter().zip(self.name_light) {
                let color = fade(name_color(light), solid);
                canvas.draw_prepared(line, left, top, color, scroll)?;
            }
            Ok(())
        })
    }

    /// Draws the progress line, with the times underneath.
    fn draw_progress(&self, played: &Played) -> Result<()> {
        let canvas = &self.canvas;
        // While you drag, show where you'd end up instead of where the song is.
        let (share, seconds) = match self.dragged {
            Some(share) => (share, (played.length as f32 * share) as i64),
            None => (played.share, played.seconds),
        };
        canvas.draw_progress(LEFT, RIGHT, PROGRESS_TOP, share)?;
        if self.on_line || self.dragged.is_some() {
            self.draw_marker(LEFT, RIGHT, PROGRESS_TOP, share)?;
        }
        let (now, end) = (clock(seconds), clock(played.length));
        canvas.draw_text(&now, TEXT_SIZE, LEFT, TIMES_TOP, MUTED)?;
        canvas.draw_text_right(&end, TEXT_SIZE, RIGHT, TIMES_TOP, MUTED)
    }

    /// Draws the marker on a line. Its middle goes at the end of the bright part,
    /// on a whole pixel.
    fn draw_marker(&self, left: f32, right: f32, top: f32, share: f32) -> Result<()> {
        let middle = (left + (right - left) * share).round();
        let left = middle - (MARKER_WIDTH - 1.0) / 2.0;
        let top = top - (MARKER_HEIGHT - 1.0) / 2.0;
        self.canvas
            .fill(area(left, top, MARKER_WIDTH, MARKER_HEIGHT), TEXT)
    }

    fn draw_buttons(&self) -> Result<()> {
        for (index, (icon, is_on)) in self.buttons.iter().enumerate() {
            if matches!(PANEL_BUTTONS[index], Button::Update | Button::Playlists) {
                continue; // already drawn
            }
            let (left, top) = place_of(index);
            // One that's switched on stays fully lit.
            let glow = if *is_on { 1.0 } else { self.glow[index] };
            draw_button(&self.canvas, icon, left, top, glow)?;
        }
        Ok(())
    }

    /// Draws the volume, unless we can't change it. That could be because you
    /// haven't signed in, for example.
    fn draw_volume(&self) -> Result<()> {
        let canvas = &self.canvas;
        let Some(level) = volume::level().filter(|_| self.has_song()) else {
            return Ok(());
        };
        // It fills up from the bottom.
        let height = VOLUME_BOTTOM - VOLUME_TOP;
        let shown = volume::shown();
        let mut end = VOLUME_BOTTOM - height * shown / 100.0;
        // Whole pixels are sharpest, but parts of them make it glide smoothly.
        if shown == level {
            end = end.round();
        }
        let line = area(VOLUME_LEFT, VOLUME_TOP, VOLUME_WIDTH, height);
        canvas.fill(line, DIVIDER)?;
        canvas.fill(
            area(VOLUME_LEFT, end, VOLUME_WIDTH, VOLUME_BOTTOM - end),
            TEXT,
        )?;
        // The same marker as on the progress line, but lying down.
        let left = VOLUME_LEFT + (VOLUME_WIDTH - MARKER_HEIGHT + 1.0) / 2.0;
        let top = end - (MARKER_WIDTH - 1.0) / 2.0;
        canvas.fill(area(left, top, MARKER_HEIGHT - 1.0, MARKER_WIDTH), TEXT)?;
        let middle = VOLUME_LEFT + VOLUME_WIDTH / 2.0;
        let number = format!("{level:.0}"); // no digits after the point
        canvas.draw_tiny_number(&number, middle, NUMBER_TOP, TEXT)
    }

    /// Draws only the volume again, for while its line glides.
    pub fn redraw_volume(&self) -> Result<()> {
        let top = VOLUME_TOP - VOLUME_REACH;
        let height = NUMBER_TOP + DIGIT_HEIGHT + 2.0 - top;
        let strip = area(RIGHT, top, self.canvas.width - RIGHT, height);
        self.canvas.draw_part(strip, || self.draw_volume())
    }

    /// Whether there's a volume to change.
    fn has_volume(&self) -> bool {
        self.has_song() && volume::level().is_some()
    }

    /// Draws what goes in the song's place while nothing is playing.
    fn draw_no_song(&self) -> Result<()> {
        let canvas = &self.canvas;
        let words = if setup::is_connected() {
            "Open Spotify, or pick a playlist to start it"
        } else {
            "Open Spotify and play a song to see it here"
        };
        let title = canvas.prepare_paragraph("Nothing playing", ROOM, true)?;
        canvas.draw_paragraph(&title, LEFT, COVER_TOP, TEXT)?;
        let words = canvas.prepare_paragraph(words, ROOM, true)?;
        canvas.draw_paragraph(&words, LEFT, COVER_TOP + LINE_HEIGHT, MUTED)?;

        canvas.fill(area(LEFT, OPEN_TOP, ROOM, BLOCK_SIZE), TEXT)?;
        let label = canvas.prepare_paragraph("Open Spotify", ROOM, true)?;
        let left = (LEFT + (ROOM - label.width) / 2.0).round();
        let top = OPEN_TOP + (BLOCK_SIZE - LINE_HEIGHT) / 2.0;
        canvas.draw_paragraph(&label, left, top, BACKGROUND)
    }
}

/// Drawing the playlists' side, which slides in and out.
impl PanelPainter {
    /// Draws the corners and the playlists' side, which are what move when it
    /// slides.
    fn draw_side(&self) -> Result<()> {
        let solid = self.eased_side();
        if solid > 0.0 {
            self.draw_page(solid)?;
        }
        self.draw_corners()
    }

    /// Draws what's on the playlists' side: the list, or a setup page.
    fn draw_page(&self, solid: f32) -> Result<()> {
        if setup::shows_list() {
            let row = self.row_under_mouse();
            return self.list.draw(&self.canvas, row, solid);
        }
        self.setup.draw(&self.canvas, self.pointed, solid)
    }

    /// Draws only the playlists' side again, and leaves the player as it is.
    pub fn redraw_side(&mut self) -> Result<()> {
        self.prepare_side()?;
        let strip = area(0.0, 0.0, LEFT, self.canvas.height);
        self.canvas.draw_part(strip, || self.draw_side())
    }

    fn prepare_side(&mut self) -> Result<()> {
        if setup::shows_list() {
            self.list.prepare(&self.canvas)
        } else {
            self.setup.prepare(&self.canvas)
        }
    }

    /// Slides the playlists to `side`, from 0 (put away) to 1. This happens on
    /// every frame, so it only draws the strip that changes.
    pub fn slide_to(&mut self, side: f32) -> Result<()> {
        self.list.stop_fading();
        self.side = side;
        if self.is_sliding() {
            self.keep_side_picture()?;
        } else {
            self.side_picture = None; // it has arrived
        }
        let solid = self.eased_side();
        let hidden = SIDE_WIDTH * (1.0 - solid);
        self.cut = (hidden * self.canvas.scale).round() as i32;
        let Some((_, picture)) = &self.side_picture else {
            return self.redraw_side();
        };
        self.canvas.slide_left(picture, self.cut, solid, CORNERS);
        Ok(())
    }

    /// Whether the playlists are on their way in or out.
    fn is_sliding(&self) -> bool {
        self.side > 0.0 && self.side < 1.0
    }

    /// How much of the playlists' side is out, from 0 to 1.
    fn eased_side(&self) -> f32 {
        ease(self.side)
    }

    /// Draws the playlists' side once and keeps the result, unless we already have
    /// it. Drawing every row takes too long to do for each frame of a slide.
    pub fn keep_side_picture(&mut self) -> Result<()> {
        let versions = (setup::version(), playlists::version());
        if self
            .side_picture
            .as_ref()
            .is_some_and(|(kept, _)| *kept == versions)
        {
            return Ok(());
        }
        self.prepare_side()?;
        self.list.stop_fading();
        // This uses the real picture as scrap paper, so that needs drawing again.
        self.drawn_side = None;
        self.drawn = None;
        let strip = area(0.0, 0.0, LEFT, self.canvas.height);
        self.canvas.draw_part(strip, || self.draw_page(1.0))?;
        self.side_picture = Some((versions, self.canvas.copy_left(LEFT)));
        Ok(())
    }
}

/// What moves by itself, or fades as the mouse goes past.
impl PanelPainter {
    /// Whether anything in the list moves by itself.
    pub fn has_moving_list(&self) -> bool {
        self.has_moving_wave()
            || (self.row_under_mouse().is_some() && self.list.has_long_name())
            || self.has_fading_rows()
    }

    /// Whether the sound wave has to move: it's in sight, and the music is playing
    /// or only just stopped.
    fn has_moving_wave(&self) -> bool {
        self.side == 1.0
            && setup::shows_list()
            && self.list.wave.is_moving(self.is_playing)
            && ListPainter::wave_space().is_some()
    }

    /// Does the next step of the sound wave, and draws only that.
    pub fn move_wave(&mut self) -> Result<()> {
        if !self.has_moving_wave() {
            return Ok(());
        }
        self.list.wave.step(self.is_playing);
        let Some(space) = ListPainter::wave_space() else {
            return Ok(());
        };
        self.canvas.draw_part(space, || {
            if self.list.draw_wave(&self.canvas, self.row_under_mouse())? {
                return Ok(());
            }
            self.draw_side()
        })
    }

    fn has_fading_rows(&self) -> bool {
        self.side == 1.0 && setup::shows_list() && self.list.is_fading(self.row_under_mouse())
    }

    /// Lights up the row under the mouse a bit more. `seconds` is how long the last
    /// step took.
    pub fn fade_rows(&mut self, seconds: f32) -> Result<()> {
        if !self.has_fading_rows() {
            return Ok(());
        }
        let pointed = self.row_under_mouse();
        self.list.fade_rows(pointed, seconds);
        self.redraw_side()
    }

    /// Follows the mouse, in case it's on a name that's too long.
    pub fn follow_mouse(&mut self) -> Result<()> {
        let pointed = self.row_under_mouse();
        self.list.follow_mouse(&self.canvas, pointed)
    }

    /// Does the next step of the name under the mouse, and draws only its row. Says
    /// whether it moved.
    pub fn scroll_name(&mut self) -> Result<bool> {
        let Some(space) = self.list.scroll_name() else {
            return Ok(false);
        };
        self.canvas.draw_part(space, || {
            if self
                .list
                .draw_pointed(&self.canvas, self.row_under_mouse())?
            {
                return Ok(());
            }
            self.draw_side()
        })?;
        Ok(true)
    }

    /// Lights up the link under the mouse a bit more, and dims the other names. Says
    /// whether they've all arrived. `seconds` is how long the last step took.
    pub fn fade_links(&mut self, seconds: f32) -> bool {
        let step = seconds / NAME_SECONDS;
        self.name_light = next_light(self.name_light, self.on_link, step);
        let link_in = (self.on_link == Some(Link::Playing)) as u8 as f32;
        self.link_in = link_in.clamp(self.link_in - step, self.link_in + step);
        self.name_light == light_for(self.on_link) && self.link_in == link_in
    }

    /// Lights up the quit button a bit more or less. Says whether it's there yet.
    pub fn fade_quit(&mut self, seconds: f32) -> bool {
        let step = seconds / FADE_SECONDS;
        let light = (self.pointed == Some(Press::Quit)) as u8 as f32;
        let now = self.setup.quit_light;
        self.setup.quit_light = light.clamp(now - step, now + step);
        self.setup.quit_light == light
    }
}

/// Working out what's under the mouse, in the player.
impl PanelPainter {
    /// Turns a spot in the window into a place on the picture. The window counts
    /// in real pixels, and doesn't know about the part that's cut off.
    fn on_picture(&self, x: i32, y: i32) -> (f32, f32) {
        let scale = self.canvas.scale;
        let real = (x + self.cut, y + self.cut_top);
        (real.0 as f32 / scale, real.1 as f32 / scale)
    }

    /// How far down the picture this is. It can be past the ends.
    pub fn height_at(&self, y: i32) -> f32 {
        self.on_picture(0, y).1
    }

    /// Works out which button is at this spot, if any. The space around each block
    /// counts too, so they're easy to hit.
    pub fn button_at(&self, x: i32, y: i32) -> Option<Button> {
        let (x, y) = self.on_picture(x, y);
        let extra = (BUTTON_STEP - BLOCK_SIZE) / 2.0;
        let reach = -extra..BLOCK_SIZE + extra;
        for (index, button) in PANEL_BUTTONS.iter().enumerate() {
            let (left, top) = place_of(index);
            let is_there = match button {
                Button::Update => update::is_ready(),
                Button::Playlists => true,
                // Without a song, there's nothing for the others to do.
                _ => self.has_song(),
            };
            // These two are so close together that they have to share the space.
            let is_past_other = *button != Button::Update || x >= left - 1.0;
            if !is_there || !is_past_other {
                continue;
            }
            if reach.contains(&(x - left)) && reach.contains(&(y - top)) {
                return Some(*button);
            }
        }
        None
    }

    /// Checks whether this spot is on the button that opens Spotify.
    pub fn is_on_open(&self, x: i32, y: i32) -> bool {
        let (x, y) = self.on_picture(x, y);
        let is_inside = (LEFT..=RIGHT).contains(&x) && (0.0..BLOCK_SIZE).contains(&(y - OPEN_TOP));
        is_inside && !self.has_song()
    }

    /// Works out which link to Spotify is at this spot, if any. The logo and the
    /// words next to it are one, and so are the song's title, artist and album.
    pub fn link_at(&self, x: i32, y: i32) -> Option<Link> {
        if self.logo_in < 1.0 {
            return None; // we aren't connected, so we don't know where they go
        }
        let (x, y) = self.on_picture(x, y);
        let across = RIGHT - LOGO_ROOM - LINK_WIDTH..=RIGHT;
        if across.contains(&x) && (LOGO_TOP..=LOGO_TOP + LOGO_SIZE).contains(&y) {
            return Some(Link::Playing);
        }
        let song = self.current.as_ref()?;
        let (link, line) = if (TITLE_TOP - 2.0..ARTIST_TOP - 1.0).contains(&y) {
            (Link::Song, &song.title)
        } else if (ARTIST_TOP - 1.0..ALBUM_TOP - 1.0).contains(&y) {
            (Link::Artist, &song.artist)
        } else if (ALBUM_TOP - 1.0..ALBUM_TOP + LINE_HEIGHT - 1.0).contains(&y) {
            (Link::Album, &song.album)
        } else {
            return None;
        };
        (LEFT..LEFT + line.width).contains(&x).then_some(link)
    }

    /// Checks whether this spot, in real pixels, is on the progress line.
    pub fn is_on_line(&self, x: i32, y: i32) -> bool {
        let (x, y) = self.on_picture(x, y);
        self.has_song() && (LEFT..=RIGHT).contains(&x) && (y - PROGRESS_TOP).abs() <= PROGRESS_REACH
    }

    /// How far along the line this is, from 0 to 1. Going past an end counts as
    /// being at that end.
    pub fn share_at(&self, x: i32) -> f32 {
        let (x, _) = self.on_picture(x, 0);
        ((x - LEFT) / ROOM).clamp(0.0, 1.0)
    }

    /// Checks whether this spot is on the volume line.
    pub fn is_on_volume(&self, x: i32, y: i32) -> bool {
        let (x, y) = self.on_picture(x, y);
        self.has_volume() && is_by_cover(x, y)
    }

    /// Checks whether turning the mouse wheel here is for the volume. The number
    /// counts too, as it's part of the same thing.
    pub fn is_wheel_for_volume(&self, x: i32, y: i32) -> bool {
        let (x, y) = self.on_picture(x, y);
        let on_number = x > RIGHT && (NUMBER_TOP..=NUMBER_TOP + DIGIT_HEIGHT).contains(&y);
        self.has_volume() && (on_number || is_by_cover(x, y))
    }

    /// The volume that this place on the line is for, from 0 to 100.
    pub fn volume_at(&self, y: i32) -> f32 {
        let y = self.height_at(y);
        ((VOLUME_BOTTOM - y) / (VOLUME_BOTTOM - VOLUME_TOP)).clamp(0.0, 1.0) * 100.0
    }
}

/// The same, for the playlists' side.
impl PanelPainter {
    /// Works out which playlist is under the mouse, if any.
    pub fn row_under_mouse(&self) -> Option<Pointed> {
        let (x, y) = self.mouse?;
        let (x, y) = self.on_list(x, y)?;
        self.list.at(x, y)
    }

    /// Turns a spot in the window into a place on the list, or `None` if it's
    /// somewhere else or the list isn't showing.
    pub fn on_list(&self, x: i32, y: i32) -> Option<(f32, f32)> {
        let (x, y) = self.on_picture(x, y);
        let is_showing = self.side == 1.0 && setup::shows_list();
        (is_showing && ListPainter::is_on_list(x, y)).then_some((x, y))
    }

    /// Checks whether this spot is on the list's text box.
    pub fn is_on_text(&self, x: i32, y: i32) -> bool {
        let (x, y) = self.on_picture(x, y);
        self.side == 1.0 && setup::shows_list() && ListPainter::is_on_text(x, y)
    }

    /// Checks whether this spot is on the folder that you're renaming.
    pub fn is_on_name(&self, x: i32, y: i32) -> bool {
        let place = self.on_list(x, y);
        place.is_some_and(|(x, y)| ListPainter::is_on_name(x, y))
    }

    /// Which place in the text you're typing is closest to the mouse.
    pub fn letter_at(&self, x: i32) -> usize {
        self.list.letter_at(self.on_picture(x, 0).0)
    }

    /// Works out which of the buttons around the list is at this spot, if any.
    pub fn page_button_at(&self, x: i32, y: i32) -> Option<PageButton> {
        if self.side < 1.0 || !setup::shows_list() {
            return None;
        }
        let (x, y) = self.on_picture(x, y);
        ListPainter::button_at(x, y)
    }

    /// Checks whether this spot is on the list's scrollbar.
    pub fn is_on_bar(&self, x: i32, y: i32) -> bool {
        self.on_list(x, y)
            .is_some_and(|(x, y)| ListPainter::is_on_bar(x, y))
    }

    /// Works out which setup button is at this spot, once they've stopped moving.
    pub fn press_at(&self, x: i32, y: i32) -> Option<Press> {
        if self.side < 1.0 || setup::shows_list() {
            return None;
        }
        let (x, y) = self.on_picture(x, y);
        self.setup.press_at(x, y)
    }
}

/// Where Spotify's logo is when the panel opens. It slides in once, the first time
/// you see the panel after we've connected, and from then on it's just there.
fn first_logo_in() -> f32 {
    let has_arrived = setup::has_answered() && LOGO_ARRIVED.get();
    LOGO_ARRIVED.set(has_arrived);
    has_arrived as u8 as f32
}

/// Checks whether this place is on the volume line. The whole edge of the panel
/// counts, as the line is thin.
fn is_by_cover(x: f32, y: f32) -> bool {
    let down = VOLUME_TOP - VOLUME_REACH..=VOLUME_BOTTOM + VOLUME_REACH;
    x > RIGHT && x < PANEL_WIDTH as f32 && down.contains(&y)
}

/// Where a button's block goes, from its number in `PANEL_BUTTONS`.
fn place_of(index: usize) -> (f32, f32) {
    match PANEL_BUTTONS[index] {
        Button::Update => (UPDATE_LEFT, LIST_BUTTON_TOP),
        Button::Playlists => (LEFT, LIST_BUTTON_TOP),
        _ => (LEFT + BUTTON_STEP * index as f32, BUTTONS_TOP),
    }
}

/// How bright the song's names should be with the mouse on this link.
fn light_for(link: Option<Link>) -> [f32; 3] {
    match link {
        Some(link) if NAMES.contains(&link) => {
            NAMES.map(|name| if name == link { 1.0 } else { 0.0 })
        }
        _ => NAMES_AT_REST,
    }
}

/// Moves each name's light one `step` closer to where it should be.
fn next_light(light: [f32; 3], link: Option<Link>, step: f32) -> [f32; 3] {
    let mut next = light_for(link);
    for (next, now) in next.iter_mut().zip(light) {
        *next = next.clamp(now - step, now + step);
    }
    next
}

/// The colour of a name with this much light.
fn name_color(light: f32) -> D2D1_COLOR_F {
    if light < 0.5 {
        mix(OUTLINE, MUTED, light * 2.0)
    } else {
        mix(MUTED, TEXT, light * 2.0 - 1.0)
    }
}

/// Writes a number of seconds like a clock, so 92 becomes "1:32".
fn clock(seconds: i64) -> String {
    // `:02` means "at least two digits", so 5 seconds is "0:05".
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_which_button_is_for_updating() {
        assert!(PANEL_BUTTONS[UPDATE_INDEX] == Button::Update);
        assert!(PANEL_BUTTONS.last() == Some(&Button::Playlists));
    }

    #[test]
    fn names_fade_there_and_back() {
        let artist = Some(Link::Artist);
        let half = next_light(NAMES_AT_REST, artist, 0.25);
        assert_eq!(half, [0.75, 0.75, 0.25]);
        // However big the step is, it never goes past the end.
        assert_eq!(next_light(half, artist, 9.0), [0.0, 1.0, 0.0]);
        // The link at the top leaves them alone.
        assert_eq!(next_light(half, Some(Link::Playing), 9.0), NAMES_AT_REST);
        assert_eq!(next_light(half, None, 9.0), NAMES_AT_REST);
    }
}
