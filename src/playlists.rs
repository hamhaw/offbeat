// Your playlists: which ones there are, how far you've scrolled, and playing one.
//
// It remembers them until you quit, so opening the panel again is quick.
// playlists_paint.rs draws them.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Instant;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;

use crate::account::{self, Playlist};
use crate::cover;
use crate::setup;
use crate::window::{ACCOUNT_NEWS, notifier};

// Sizes at 100% display scaling.
pub const LIST_TOP: f32 = 88.0;
pub const LIST_HEIGHT: f32 = 288.0;
pub const ROW_HEIGHT: f32 = 24.0;

/// How far one notch of the mouse wheel goes.
const NOTCH: f32 = ROW_HEIGHT * 3.0;
/// How quickly scrolling catches up. Higher is quicker.
const SCROLL_SPEED: f32 = 25.0;

/// The most letters you can type in the filter.
const LONGEST_FILTER: usize = 60;

/// A playlist's small cover.
#[derive(Clone)]
enum Cover {
    NotAsked,
    /// On its way, or there isn't one.
    Missing,
    /// The colours of its pixels, already the right size.
    Ready(Rc<Vec<u8>>),
}

/// A cover to fetch: which row it's for, where it is, and its size in pixels.
type Wanted = (usize, String, u32);

enum News {
    Cover(usize, Vec<u8>),
    /// Spotify needs a moment, for example because it was closed.
    Waiting,
    Started,
    /// A playlist didn't start. `ended` means you have to sign in again.
    Failed {
        ended: bool,
        message: String,
    },
}

#[derive(Default)]
struct List {
    playlists: Vec<Playlist>,
    covers: Vec<Cover>,
    // What you've typed, and the numbers of the playlists that match it.
    filter: String,
    matches: Vec<usize>,
    // The letterboxes to and from the thread that fetches covers.
    wanted: Option<Sender<Wanted>>,
    outbox: Option<Sender<News>>,
    news: Option<Receiver<News>>,
    // Where the list is, and where it's scrolling to.
    scroll: f32,
    target: f32,
    playing: Option<usize>,
    // The row you clicked last, and when.
    selected: Option<usize>,
    clicked: Option<Instant>,
    message: String,
    version: u32,
    // Goes up each time there's a whole new list.
    edition: u32,
}

thread_local! {
    static LIST: RefCell<List> = RefCell::default();
}

/// What one row needs for drawing.
pub struct Row {
    pub index: usize,
    /// How far down the panel its top is.
    pub top: f32,
    pub is_playing: bool,
    pub is_selected: bool,
}

/// Swaps in a new list, and gets ready to fetch its covers.
pub fn fill(playlists: Vec<Playlist>, bar: HWND) {
    let (wanted, inbox) = mpsc::channel::<Wanted>();
    let (outbox, news) = mpsc::channel();
    let cover_outbox = outbox.clone();
    let notify = notifier(bar, ACCOUNT_NEWS);
    // Ends by itself when the list goes, because `wanted` goes with it.
    thread::spawn(move || {
        for (index, address, size) in inbox {
            let pixels = account::download(&address).and_then(|file| cover::shrink(&file, size));
            // A missing cover isn't worth a message. Its square stays plain.
            if let Ok(pixels) = pixels {
                let _ = cover_outbox.send(News::Cover(index, pixels));
                notify();
            }
        }
    });
    LIST.with_borrow_mut(|list| {
        *list = List {
            covers: vec![Cover::NotAsked; playlists.len()],
            matches: (0..playlists.len()).collect(),
            playlists,
            wanted: Some(wanted),
            outbox: Some(outbox),
            news: Some(news),
            version: list.version + 1,
            edition: list.edition + 1,
            ..List::default()
        }
    });
}

/// Forgets all of them, for when you disconnect.
pub fn clear() {
    LIST.with_borrow_mut(|list| {
        *list = List {
            version: list.version + 1,
            edition: list.edition + 1,
            ..List::default()
        }
    });
}

/// Goes up each time something other than the scrolling changes.
pub fn version() -> u32 {
    LIST.with_borrow(|list| list.version)
}

/// Goes up each time there's a whole new list.
pub fn edition() -> u32 {
    LIST.with_borrow(|list| list.edition)
}

/// What went wrong last time you picked a playlist, or empty.
pub fn message() -> String {
    LIST.with_borrow(|list| list.message.clone())
}

/// The rows that are at least partly in sight.
pub fn rows() -> Vec<Row> {
    LIST.with_borrow(|list| {
        let first = (list.scroll / ROW_HEIGHT) as usize;
        let mut rows = Vec::new();
        for (place, &index) in list.matches.iter().enumerate().skip(first) {
            let top = LIST_TOP + place as f32 * ROW_HEIGHT - list.scroll;
            if top >= LIST_TOP + LIST_HEIGHT {
                break;
            }
            rows.push(Row {
                index,
                top,
                is_playing: list.playing == Some(index),
                is_selected: list.selected == Some(index),
            });
        }
        rows
    })
}

/// Which playlist is this far down the panel, if any.
pub fn row_at(y: f32) -> Option<usize> {
    if !(LIST_TOP..LIST_TOP + LIST_HEIGHT).contains(&y) {
        return None;
    }
    LIST.with_borrow(|list| {
        let place = ((y - LIST_TOP + list.scroll) / ROW_HEIGHT) as usize;
        list.matches.get(place).copied()
    })
}

/// Where the scrollbar goes: its top and its height. `None` if everything fits.
pub fn scrollbar() -> Option<(f32, f32)> {
    LIST.with_borrow(|list| {
        let furthest = list.furthest();
        if furthest == 0.0 {
            return None;
        }
        let share = LIST_HEIGHT / (LIST_HEIGHT + furthest);
        let height = (LIST_HEIGHT * share).max(ROW_HEIGHT);
        let top = LIST_TOP + (LIST_HEIGHT - height) * (list.scroll / furthest);
        Some((top, height))
    })
}

/// A playlist's name, or "No name" if there's nothing to see in it.
pub fn name(index: usize) -> String {
    LIST.with_borrow(|list| shown_name(&list.playlists[index]).to_string())
}

fn shown_name(playlist: &Playlist) -> &str {
    let name = playlist.name.trim();
    if name.chars().all(is_blank) {
        "No name"
    } else {
        name
    }
}

/// What you've typed to filter the list.
pub fn filter() -> String {
    LIST.with_borrow(|list| list.filter.clone())
}

/// Whether the filter leaves nothing to show.
pub fn has_no_matches() -> bool {
    LIST.with_borrow(|list| list.matches.is_empty())
}

/// Adds a letter to the filter.
pub fn type_letter(letter: char) {
    LIST.with_borrow_mut(|list| {
        // A space at the start wouldn't show, and does nothing useful.
        let is_useless = list.filter.is_empty() && letter.is_whitespace();
        if !is_useless && list.filter.chars().count() < LONGEST_FILTER {
            list.filter.push(letter);
            list.find_matches();
        }
    });
}

/// Removes the last letter from the filter.
pub fn delete_letter() {
    LIST.with_borrow_mut(|list| {
        if list.filter.pop().is_some() {
            list.find_matches();
        }
    });
}

/// Empties the filter. Says whether there was anything in it.
pub fn clear_filter() -> bool {
    LIST.with_borrow_mut(|list| {
        if list.filter.is_empty() {
            return false;
        }
        list.filter.clear();
        list.find_matches();
        true
    })
}

/// Selects the next row, or the one before, and scrolls to it if needed.
pub fn select_next(forwards: bool) {
    LIST.with_borrow_mut(|list| {
        let Some(last) = list.matches.len().checked_sub(1) else {
            return;
        };
        let now = list
            .matches
            .iter()
            .position(|index| list.selected == Some(*index));
        let place = match now {
            None => 0,
            Some(place) if forwards => (place + 1).min(last),
            Some(place) => place.saturating_sub(1),
        };
        list.selected = Some(list.matches[place]);
        list.clicked = None;
        list.version += 1;
        // Move as little as possible to bring the whole row into sight.
        let top = place as f32 * ROW_HEIGHT;
        let lowest = (top + ROW_HEIGHT - LIST_HEIGHT).max(0.0);
        list.target = list.target.clamp(lowest, top.max(lowest));
    });
}

/// The selected playlist, if it's one that the filter shows.
pub fn selected() -> Option<usize> {
    LIST.with_borrow(|list| list.selected.filter(|index| list.matches.contains(index)))
}

/// A playlist's cover, if it's here. Asks for it if nobody has yet.
pub fn cover(index: usize, size: u32) -> Option<Rc<Vec<u8>>> {
    LIST.with_borrow_mut(|list| {
        match &list.covers[index] {
            Cover::Ready(pixels) => return Some(pixels.clone()),
            Cover::Missing => return None,
            Cover::NotAsked => {}
        }
        list.covers[index] = Cover::Missing;
        let address = list.playlists[index].cover.clone();
        if let Some(wanted) = &list.wanted
            && !address.is_empty()
        {
            let _ = wanted.send((index, address, size));
        }
        None
    })
}

/// Puts away the message, as it covers the bottom of the list. Scrolling does
/// this. Says whether there was one.
pub fn put_away_message() -> bool {
    LIST.with_borrow_mut(|list| {
        let had_message = !list.message.is_empty();
        if had_message {
            list.message.clear();
            list.version += 1;
        }
        had_message
    })
}

/// Turns the mouse wheel, by a number of notches. Up is more than 0.
pub fn turn_wheel(notches: f32) {
    LIST.with_borrow_mut(|list| {
        list.target = (list.target - notches * NOTCH).clamp(0.0, list.furthest());
    });
}

/// Moves the list by a distance straight away. Says whether it could.
pub fn move_by(distance: f32) -> bool {
    LIST.with_borrow_mut(|list| list.jump(list.scroll + distance))
}

/// Moves the list to match a scrollbar whose top is at this height. Says whether
/// that changed anything.
pub fn move_scrollbar(top: f32) -> bool {
    let Some((_, height)) = scrollbar() else {
        return false;
    };
    let share = (top - LIST_TOP) / (LIST_HEIGHT - height);
    LIST.with_borrow_mut(|list| list.jump(share * list.furthest()))
}

/// Scrolls a little further. Says whether the list moved.
pub fn scroll_step(seconds: f32) -> bool {
    LIST.with_borrow_mut(|list| {
        let left = list.target - list.scroll;
        if left == 0.0 {
            return false;
        }
        // Go part of the way that's left each time, so it slows down gently.
        list.scroll += left * (1.0 - (-seconds * SCROLL_SPEED).exp());
        if (list.target - list.scroll).abs() < 0.3 {
            list.scroll = list.target;
        }
        true
    })
}

/// Selects a row. Says whether that was the second click of a double-click, going
/// by the speed that's set in Windows.
pub fn click(index: usize) -> bool {
    let limit = unsafe { GetDoubleClickTime() } as u128;
    LIST.with_borrow_mut(|list| {
        list.version += 1;
        let is_quick = list
            .clicked
            .is_some_and(|when| when.elapsed().as_millis() <= limit);
        let is_double = is_quick && list.selected == Some(index);
        list.selected = Some(index);
        // A third quick click shouldn't count as another double-click.
        list.clicked = (!is_double).then(Instant::now);
        is_double
    })
}

/// Plays a playlist, without waiting for it to start.
pub fn play(index: usize, bar: HWND) {
    LIST.with_borrow_mut(|list| {
        list.version += 1;
        list.playing = Some(index);
        list.message.clear();
        let Some(outbox) = list.outbox.clone() else {
            return;
        };
        let uri = list.playlists[index].uri.clone();
        let notify = notifier(bar, ACCOUNT_NEWS);
        thread::spawn(move || {
            let tell = |news| {
                let _ = outbox.send(news);
                notify();
            };
            tell(match account::play(&uri, || tell(News::Waiting)) {
                Ok(()) => News::Started,
                Err(error) => News::Failed {
                    ended: error.code() == account::ENDED,
                    message: error.message(),
                },
            });
        });
    });
}

/// Deals with covers that have arrived, and bad news. The bar calls this.
pub fn receive() {
    let ended = LIST.with_borrow_mut(|list| {
        let news: Vec<News> = match &list.news {
            Some(news) => news.try_iter().collect(),
            None => Vec::new(),
        };
        let mut has_ended = None;
        for news in news {
            list.version += 1;
            match news {
                News::Cover(index, pixels) => list.covers[index] = Cover::Ready(Rc::new(pixels)),
                News::Waiting => list.message = "Waiting for Spotify...".to_string(),
                News::Started => list.message.clear(),
                News::Failed { ended, message } => {
                    list.playing = None;
                    if ended {
                        has_ended = Some(message);
                    } else {
                        list.message = message;
                    }
                }
            }
        }
        has_ended
    });
    if let Some(message) = ended {
        setup::sign_in_again(message);
    }
}

impl List {
    /// Goes straight to a place, without gliding there.
    fn jump(&mut self, place: f32) -> bool {
        let place = place.clamp(0.0, self.furthest());
        let has_moved = place != self.scroll;
        self.scroll = place;
        self.target = place;
        has_moved
    }
    /// Works out which playlists to show, after the filter has changed.
    fn find_matches(&mut self) {
        let wanted = self.filter.trim_end().to_lowercase();
        self.matches.clear();
        for (index, playlist) in self.playlists.iter().enumerate() {
            if shown_name(playlist).to_lowercase().contains(&wanted) {
                self.matches.push(index);
            }
        }
        // Select the first one, so that Enter plays it.
        self.selected = if wanted.is_empty() {
            None
        } else {
            self.matches.first().copied()
        };
        self.clicked = None;
        self.version += 1;
        self.jump(0.0);
    }

    /// How far down it can scroll.
    fn furthest(&self) -> f32 {
        (self.matches.len() as f32 * ROW_HEIGHT - LIST_HEIGHT).max(0.0)
    }
}

/// Some characters take up space but show nothing. People use them for names
/// that look empty.
fn is_blank(letter: char) -> bool {
    letter.is_whitespace()
        || matches!(
            letter,
            '\u{2800}' | '\u{3164}' | '\u{200b}'..='\u{200f}' | '\u{fe0f}'
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill_with(names: &[&str]) {
        let playlist = |name: &&str| Playlist {
            name: name.to_string(),
            uri: String::new(),
            cover: String::new(),
        };
        fill(names.iter().map(playlist).collect(), HWND::default());
    }

    #[test]
    fn gives_blank_names_something_to_show() {
        fill_with(&["Gym", "\u{2800}", "", "🌊🌊"]);
        let names: Vec<String> = (0..4).map(name).collect();
        assert_eq!(names, ["Gym", "No name", "No name", "🌊🌊"]);
    }

    #[test]
    fn typing_filters_the_list() {
        fill_with(&["Gym", "Good Times", "\u{2800}", "Été", "🌊 waves", "good"]);
        let shown = || -> Vec<usize> { rows().iter().map(|row| row.index).collect() };
        let search = |text: &str| {
            clear_filter();
            text.chars().for_each(type_letter);
            shown()
        };
        assert_eq!(search("GOOD"), [1, 5]);
        assert_eq!(selected(), Some(1));
        assert_eq!(row_at(LIST_TOP + ROW_HEIGHT * 1.5), Some(5));
        assert_eq!(search("good t"), [1]);
        delete_letter();
        assert_eq!(shown(), [1, 5]); // the space at the end doesn't matter
        assert_eq!(search("no name"), [2]);
        assert_eq!(search("éTÉ"), [3]);
        assert_eq!(search("🌊"), [4]);
        assert_eq!(search("nothing like this"), []);
        assert!(has_no_matches() && selected().is_none());
        select_next(true);
        assert!(clear_filter() && !clear_filter());
        assert_eq!(shown(), [0, 1, 2, 3, 4, 5]);
        assert_eq!(selected(), None);
    }

    #[test]
    fn arrow_keys_stay_in_sight() {
        fill_with(&["Song"; 84]);
        for _ in 0..100 {
            select_next(true);
        }
        while scroll_step(0.003) {}
        assert_eq!(selected(), Some(83));
        assert_eq!(rows().last().map(|row| row.index), Some(83));
        for _ in 0..100 {
            select_next(false);
        }
        while scroll_step(0.003) {}
        assert_eq!((selected(), rows()[0].index), (Some(0), 0));
    }

    #[test]
    fn scrolls_and_stops_at_the_ends() {
        fill_with(&["Song"; 84]);
        assert_eq!(row_at(LIST_TOP + 1.0), Some(0));
        turn_wheel(-1.0);
        while scroll_step(0.003) {}
        assert_eq!(row_at(LIST_TOP + 1.0), Some(3));
        turn_wheel(-1000.0);
        while scroll_step(0.003) {}
        assert_eq!(row_at(LIST_TOP + LIST_HEIGHT - 1.0), Some(83));
        assert_eq!(rows().last().map(|row| row.index), Some(83));
        turn_wheel(1000.0);
        while scroll_step(0.003) {}
        assert_eq!(rows()[0].index, 0);
    }

    #[test]
    fn plays_on_a_double_click_only() {
        fill_with(&["One", "Two"]);
        assert!(!click(0));
        assert!(!click(1)); // a different row
        assert!(click(1));
        assert!(!click(1)); // the third click of three
    }

    #[test]
    fn scrollbar_moves_the_list() {
        fill_with(&["Song"; 84]);
        let (top, height) = scrollbar().unwrap();
        assert_eq!(top, LIST_TOP);
        assert!(move_scrollbar(LIST_TOP + 100.0));
        assert!((scrollbar().unwrap().0 - (LIST_TOP + 100.0)).abs() < 0.01);
        // Dragging far past an end stops at that end.
        assert!(move_scrollbar(5000.0));
        assert!((scrollbar().unwrap().0 + height - (LIST_TOP + LIST_HEIGHT)).abs() < 0.01);
        assert_eq!(rows().last().map(|row| row.index), Some(83));
        assert!(!move_by(10.0));
        assert!(move_by(-10.0));
        assert!(!scroll_step(0.1)); // nothing left to glide
    }

    #[test]
    fn short_lists_stay_still() {
        assert!(!move_scrollbar(100.0));
        fill_with(&["One", "Two"]);
        turn_wheel(-5.0);
        assert!(!scroll_step(0.1));
        assert!(scrollbar().is_none());
        assert_eq!(row_at(LIST_TOP + ROW_HEIGHT * 2.5), None);
    }
}
