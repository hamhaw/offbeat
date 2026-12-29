// Your playlists: which ones there are, which folders they're in, how far you've
// scrolled, and playing one.
//
// It remembers them until you quit, so opening the panel again is quick.
// playlists_paint.rs draws them, and folders.rs saves the folders.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;

use crate::account::{self, Playlist};
use crate::app::report;
use crate::cover;
use crate::folders::{self, Folder, Saved};
use crate::setup;
use crate::source;
use crate::spotify_app;
use crate::text_box::{Step, TextBox};
use crate::window::{ACCOUNT_NEWS, notifier};

// Sizes at 100% display scaling.
pub const LIST_TOP: f32 = 88.0;
pub const ROW_HEIGHT: f32 = 24.0;
const FULL_HEIGHT: f32 = 288.0;
/// Pages with buttons at the bottom have a shorter list.
const SHORT_HEIGHT: f32 = 216.0;

/// How far one notch of the mouse wheel goes.
const NOTCH: f32 = ROW_HEIGHT * 3.0;
/// How strongly the list is pulled to where it's scrolling to. Higher is quicker.
const SCROLL_PULL: f32 = 28.0;

/// How quickly rows slide out of the way of a folder you're dragging.
const SLIDE_SPEED: f32 = 18.0;

/// Spotify can still name the old playlist just after you pick another one.
const SETTLE_TIME: Duration = Duration::from_secs(5);

/// What the playlists' side is showing. Each page is a list of something.
#[derive(Clone, Copy, Default, PartialEq)]
pub enum Page {
    /// Your folders and playlists.
    #[default]
    List,
    /// The folders that this playlist can go in.
    Move(usize),
    /// All your playlists, to tick the ones that go in the folder.
    NewFolder,
    EditFolder(usize),
}

/// What one row of the list is. The numbers are places in `playlists` or
/// `folders`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Item {
    Folder(usize),
    Playlist(usize),
    /// For taking a playlist out of its folder.
    NoFolder,
}

/// The buttons around the list. Which ones there are depends on the page.
#[derive(Clone, Copy, PartialEq)]
pub enum PageButton {
    /// In a folder's menu: types its name right there in the list.
    Rename,
    /// In a folder's menu: opens the page for changing it.
    Edit,
    /// The plus at the top.
    Add,
    /// Next to the plus. The panel deals with this one.
    Settings,
    /// The wide one under the list.
    Main,
    Back,
    Delete,
    /// Shows the playlist in Spotify.
    Open,
}

/// A playlist's small cover.
#[derive(Clone)]
enum Cover {
    NotAsked,
    /// On its way, or there isn't one.
    Missing,
    /// The colours of its pixels, already the right size.
    Ready(Rc<Vec<u8>>),
}

/// A cover to fetch: which playlist it's for, where it is, and its size and how
/// round its corners are, in pixels.
type Wanted = (usize, String, u32, f32);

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

/// The small menu that opens when you right-click a folder.
#[derive(Clone, Copy)]
pub struct Menu {
    pub folder: usize,
    /// Where the mouse was, counted from the top left of the panel.
    pub place: (f32, f32),
}

/// Somewhere you can drop what you're dragging.
#[derive(Clone, Copy, PartialEq)]
enum Spot {
    /// For a folder: how many of the other folders are above it.
    Folder(usize),
    /// For a playlist: which folder it's in, if any, and how many of the other
    /// playlists there are above it.
    Playlist(Option<usize>, usize),
}

/// The folder or playlist you're dragging. The list already shows it in its new
/// spot, but draws it at the mouse instead. Folders are closed until you let go.
struct Dragged {
    item: Item,
    from: Spot,
    spot: Spot,
    // How far down the panel its top is, and how far below that you hold it.
    top: f32,
    hold: f32,
    // How many playlists are hidden because it's closed for now.
    hidden: usize,
}

#[derive(Default)]
struct List {
    playlists: Vec<Playlist>,
    covers: Vec<Cover>,
    folders: Vec<Folder>,
    // The order of the playlists outside folders, if you changed it.
    loose: Vec<String>,
    page: Page,
    // The rows on this page, from top to bottom.
    shown: Vec<Item>,
    // What you've typed to filter the list.
    filter: TextBox,
    // The folder you're making or changing: its name, and which playlists are
    // ticked.
    folder_name: TextBox,
    ticked: Vec<bool>,
    // The playlists that were in it when you started changing it. They're at the
    // top of that page, where you can drag them into another order.
    members: Vec<usize>,
    menu: Option<Menu>,
    // The folder you're renaming in the list. Its new name is in `folder_name`.
    renaming: Option<usize>,
    dragged: Option<Dragged>,
    // The rows that are still sliding, and how far they are from their place.
    sliding: HashMap<Item, f32>,
    // What you're dragging, or just dropped. It goes on top of the others.
    lifted: Option<Item>,
    // Whether you've clicked Delete once.
    is_deleting: bool,
    // The letterboxes to and from the thread that fetches covers.
    wanted: Option<Sender<Wanted>>,
    outbox: Option<Sender<News>>,
    news: Option<Receiver<News>>,
    // Where the list is, where it's scrolling to, and how fast it's going.
    scroll: f32,
    target: f32,
    speed: f32,
    // Where the main list was before you went to another page.
    list_scroll: f32,
    playing: Option<usize>,
    // When you last picked a playlist here.
    picked: Option<Instant>,
    // The row you clicked last, and when.
    selected: Option<Item>,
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
    pub item: Item,
    /// How far down the panel its top is.
    pub top: f32,
    pub is_playing: bool,
    pub is_selected: bool,
    /// Whether it's under an open folder.
    pub is_inside: bool,
    pub is_ticked: bool,
    pub is_dragged: bool,
    /// Whether its menu is open, or you're renaming it.
    pub is_held: bool,
}

/// Swaps in a new list, and gets ready to fetch its covers.
pub fn fill(playlists: Vec<Playlist>, bar: HWND) {
    let (wanted, inbox) = mpsc::channel::<Wanted>();
    let (outbox, news) = mpsc::channel();
    let cover_outbox = outbox.clone();
    let notify = notifier(bar, ACCOUNT_NEWS);
    // Ends by itself when the list goes, because `wanted` goes with it.
    thread::spawn(move || {
        for (index, address, size, radius) in inbox {
            let pixels =
                account::download(&address).and_then(|file| cover::shrink(&file, size, radius));
            // A missing cover isn't worth a message. Its square stays plain.
            if let Ok(pixels) = pixels {
                let _ = cover_outbox.send(News::Cover(index, pixels));
                notify();
            }
        }
    });
    let saved = folders::load();
    LIST.with_borrow_mut(|list| {
        // You may be renaming a folder right now, so carry on with that.
        let count = saved.folders.len();
        let renaming = list.renaming.filter(|folder| *folder < count);
        let folder_name = std::mem::take(&mut list.folder_name);
        *list = List {
            renaming,
            folder_name,
            covers: vec![Cover::NotAsked; playlists.len()],
            ticked: vec![false; playlists.len()],
            playlists,
            folders: saved.folders,
            loose: saved.loose,
            wanted: Some(wanted),
            outbox: Some(outbox),
            news: Some(news),
            version: list.version + 1,
            edition: list.edition + 1,
            ..List::default()
        };
        list.playing = source::playlist().and_then(|uri| list.find(&uri));
        list.arrange();
    });
}

/// Forgets all of them, for when you disconnect. Your folders stay saved.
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

pub fn page() -> Page {
    LIST.with_borrow(|list| list.page)
}

/// How tall the list is on this page.
pub fn list_height() -> f32 {
    LIST.with_borrow(List::height)
}

/// The rows that are at least partly in sight, in the order to draw them.
pub fn rows() -> Vec<Row> {
    LIST.with_borrow(|list| {
        let mut rows = Vec::new();
        for (place, &item) in list.shown.iter().enumerate() {
            let top = LIST_TOP + list.top_of(place, item);
            if top <= LIST_TOP - ROW_HEIGHT || top >= LIST_TOP + list.height() {
                continue;
            }
            let is_list = list.page == Page::List;
            let has_folder = match item {
                Item::Playlist(index) => list.is_inside(index),
                _ => false,
            };
            rows.push(Row {
                item,
                top,
                is_playing: is_list && list.playing.map(Item::Playlist) == Some(item),
                is_selected: is_list && list.selected == Some(item),
                is_inside: is_list && has_folder && !list.is_filtered(),
                is_ticked: list.is_ticked(item),
                is_dragged: list.dragged.is_some() && list.lifted == Some(item),
                is_held: list.held_folder().map(Item::Folder) == Some(item),
            });
        }
        // Rows that slide go over the ones that don't, and what you're dragging
        // goes over everything.
        rows.sort_by_key(|row| {
            let is_lifted = list.lifted == Some(row.item);
            (is_lifted, list.sliding.contains_key(&row.item))
        });
        rows
    })
}

/// Which row is this far down the panel, if any.
pub fn row_at(y: f32) -> Option<Item> {
    LIST.with_borrow(|list| {
        if !(LIST_TOP..LIST_TOP + list.height()).contains(&y) {
            return None;
        }
        let place = ((y - LIST_TOP + list.scroll) / ROW_HEIGHT) as usize;
        list.shown.get(place).copied()
    })
}

/// Where the scrollbar goes: its top and its height. `None` if everything fits.
pub fn scrollbar() -> Option<(f32, f32)> {
    LIST.with_borrow(|list| {
        let (furthest, whole) = (list.furthest(), list.height());
        if furthest == 0.0 {
            return None;
        }
        let share = whole / (whole + furthest);
        let height = (whole * share).max(ROW_HEIGHT);
        let top = LIST_TOP + (whole - height) * (list.scroll / furthest);
        Some((top, height))
    })
}

/// A playlist's name. Some people leave it blank on purpose, so that stays blank.
pub fn name(index: usize) -> String {
    LIST.with_borrow(|list| shown_name(&list.playlists[index]).to_string())
}

fn shown_name(playlist: &Playlist) -> &str {
    let name = playlist.name.trim();
    if name.chars().all(is_blank) {
        "" // our font might show a box for some of these
    } else {
        name
    }
}

/// A folder's name, how many playlists are in it, and whether it's open.
pub fn folder(index: usize) -> (String, usize, bool) {
    LIST.with_borrow(|list| {
        let folder = &list.folders[index];
        // It can also hold ones you've since deleted in Spotify.
        let is_here = |playlist: &&Playlist| folder.uris.contains(&playlist.uri);
        let count = list.playlists.iter().filter(is_here).count();
        (folder.name.clone(), count, folder.is_open)
    })
}

/// The folder's menu, if it's open.
pub fn menu() -> Option<Menu> {
    LIST.with_borrow(|list| list.menu)
}

/// Closes the folder's menu. Says whether it was open.
pub fn close_menu() -> bool {
    LIST.with_borrow_mut(|list| {
        let was_open = list.menu.take().is_some();
        if was_open {
            list.version += 1;
        }
        was_open
    })
}

/// Which folder you're renaming in the list, if any.
pub fn renaming() -> Option<usize> {
    LIST.with_borrow(|list| list.renaming)
}

/// What you've typed as that folder's new name.
pub fn new_name() -> TextBox {
    LIST.with_borrow(|list| list.folder_name.clone())
}

/// Stops renaming, and keeps the new name if `keeps`. Says whether you were.
pub fn stop_renaming(keeps: bool) -> bool {
    LIST.with_borrow_mut(|list| list.stop_renaming(keeps))
}

/// Where the line goes between the playlists that are in the folder you're
/// changing and the others.
pub fn divider() -> Option<f32> {
    LIST.with_borrow(|list| {
        let count = list.members.len();
        let has_both = count > 0 && count < list.shown.len();
        let top = LIST_TOP + count as f32 * ROW_HEIGHT - list.scroll;
        has_both.then_some(top)
    })
}

/// How many playlists are ticked for the folder you're making or changing.
pub fn tick_count() -> usize {
    LIST.with_borrow(|list| list.ticked.iter().filter(|ticked| **ticked).count())
}

/// What's in this page's text box: the filter, or the folder's name.
pub fn typed() -> TextBox {
    LIST.with_borrow(|list| match list.page {
        Page::List => list.filter.clone(),
        _ => list.folder_name.clone(),
    })
}

/// Whether the filter leaves nothing to show.
pub fn has_no_matches() -> bool {
    LIST.with_borrow(|list| list.page == Page::List && list.shown.is_empty())
}

/// Whether you've clicked Delete once, and still have to click it again.
pub fn is_deleting() -> bool {
    LIST.with_borrow(|list| list.is_deleting)
}

/// Changes the text box you're typing in, or moves its cursor.
pub fn edit_text(change: impl FnOnce(&mut TextBox)) {
    LIST.with_borrow_mut(|list| {
        let text = list.text_box();
        let before = text.text();
        change(text);
        if text.text() == before {
            list.version += 1; // only the cursor moved
        } else {
            list.has_typed();
        }
    });
}

/// Puts text at the cursor.
pub fn insert(text: &str) {
    edit_text(|text_box| text_box.insert(text));
}

/// Deletes the selection, or everything from the cursor to this step.
pub fn delete(step: Step) {
    edit_text(|text| text.delete(step));
}

/// What you've selected in the text box you're typing in.
pub fn selected_text() -> String {
    LIST.with_borrow_mut(|list| list.text_box().selected_text())
}

/// Empties the text box. Says whether there was anything in it.
pub fn clear_text() -> bool {
    LIST.with_borrow_mut(|list| {
        let text = list.text_box();
        let had_text = !text.is_empty();
        if had_text {
            *text = TextBox::default();
            list.has_typed();
        }
        had_text
    })
}

/// Goes back to the whole list, without a filter.
pub fn start_over() {
    stop_dragging();
    close_menu();
    stop_renaming(true);
    LIST.with_borrow_mut(|list| list.sliding.clear());
    go_back();
    clear_text();
}

/// Goes back to the list from another page. Says whether you were on one.
pub fn go_back() -> bool {
    LIST.with_borrow_mut(|list| {
        let was_away = list.page != Page::List;
        if was_away {
            list.go_to(Page::List);
        }
        was_away
    })
}

/// Does what Enter is for on this page. If that's playing a playlist, this gives
/// back which one.
pub fn press_enter() -> Option<usize> {
    LIST.with_borrow_mut(|list| {
        if list.stop_renaming(true) {
            return None;
        }
        if list.page != Page::List {
            list.keep_folder();
            return None;
        }
        let selected = list.selected.filter(|item| list.shown.contains(item))?;
        match selected {
            Item::Playlist(index) => Some(index),
            Item::Folder(index) => {
                list.open_or_close(index);
                None
            }
            Item::NoFolder => None,
        }
    })
}

/// Selects the next row, or the one before, and scrolls to it if needed.
pub fn select_next(forwards: bool) {
    LIST.with_borrow_mut(|list| {
        if list.page != Page::List || list.shown.is_empty() || list.renaming.is_some() {
            return;
        }
        let last = list.shown.len() - 1;
        let now = list
            .shown
            .iter()
            .position(|item| list.selected == Some(*item));
        let place = match now {
            None => 0,
            Some(place) if forwards => (place + 1).min(last),
            Some(place) => place.saturating_sub(1),
        };
        list.selected = Some(list.shown[place]);
        list.clicked = None;
        list.version += 1;
        // Move as little as possible to bring the whole row into sight.
        let top = place as f32 * ROW_HEIGHT;
        let lowest = (top + ROW_HEIGHT - list.height()).max(0.0);
        list.target = list.target.clamp(lowest, top.max(lowest));
    });
}

/// A playlist's cover, if it's here. Asks for it if nobody has yet.
pub fn cover(index: usize, size: u32, radius: f32) -> Option<Rc<Vec<u8>>> {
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
            let _ = wanted.send((index, address, size, radius));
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
    LIST.with_borrow_mut(|list| {
        let share = (top - LIST_TOP) / (list.height() - height);
        list.jump(share * list.furthest())
    })
}

/// Scrolls a little further. Says whether the list moved.
pub fn scroll_step(seconds: f32) -> bool {
    LIST.with_borrow_mut(|list| {
        let away = list.scroll - list.target;
        if away == 0.0 && list.speed == 0.0 {
            return false;
        }
        // This moves like something on a spring that never swings past the end.
        // It keeps its speed when you turn the wheel again, so several notches
        // make one smooth movement instead of a jerk for each.
        let push = (list.speed + SCROLL_PULL * away) * seconds;
        let faded = (-SCROLL_PULL * seconds).exp();
        list.speed = (list.speed - SCROLL_PULL * push) * faded;
        list.scroll = list.target + (away + push) * faded;
        if (list.scroll - list.target).abs() < 0.3 && list.speed.abs() < 10.0 {
            list.scroll = list.target;
            list.speed = 0.0;
        }
        true
    })
}

/// Does what clicking this row is for. On the main list, that selects a playlist,
/// and this says whether it was the second click of a double-click, going by the
/// speed that's set in Windows.
pub fn click(item: Item) -> bool {
    let limit = unsafe { GetDoubleClickTime() } as u128;
    LIST.with_borrow_mut(|list| {
        list.version += 1;
        match (list.page, item) {
            (Page::List, Item::Playlist(_)) => {
                let is_quick = list
                    .clicked
                    .is_some_and(|when| when.elapsed().as_millis() <= limit);
                let is_double = is_quick && list.selected == Some(item);
                list.selected = Some(item);
                // A third quick click shouldn't count as another double-click.
                list.clicked = (!is_double).then(Instant::now);
                return is_double;
            }
            (Page::List, Item::Folder(index)) => list.open_or_close(index),
            (Page::Move(playlist), Item::Folder(index)) => list.move_to(playlist, Some(index)),
            (Page::Move(playlist), Item::NoFolder) => list.move_to(playlist, None),
            (_, Item::Playlist(index)) => list.ticked[index] = !list.ticked[index],
            _ => {}
        }
        false
    })
}

/// Whether you can drag this row. A filtered list has no order of its own. While you
/// change a folder, only the playlists that are in it have one.
pub fn can_drag(item: Item) -> bool {
    LIST.with_borrow(|list| {
        if let Page::EditFolder(_) = list.page {
            let is_member = |index: &usize| Item::Playlist(*index) == item;
            return list.members.len() > 1 && list.members.iter().any(is_member);
        }
        let is_busy = list.is_filtered() || list.held_folder().is_some();
        list.page == Page::List && !is_busy && list.shown.contains(&item)
    })
}

/// Starts dragging a row, which you're holding at this height.
pub fn lift(item: Item, y: f32) {
    if !can_drag(item) {
        return;
    }
    LIST.with_borrow_mut(|list| {
        let before = list.tops();
        let top = LIST_TOP + before[&item];
        let mut hidden = 0;
        let from = match item {
            Item::Folder(folder) => {
                if list.folders[folder].is_open {
                    hidden = list.playlists_in(Some(folder)).len();
                }
                Spot::Folder(folder)
            }
            Item::Playlist(index) => {
                let folder = list.folder_of(index);
                let others = match list.page {
                    Page::EditFolder(_) => list.members.clone(),
                    _ => list.playlists_in(folder),
                };
                let place = others.iter().position(|other| *other == index);
                Spot::Playlist(folder, place.unwrap_or(0))
            }
            Item::NoFolder => return,
        };
        list.dragged = Some(Dragged {
            item,
            from,
            spot: from,
            top,
            hold: y - top,
            hidden,
        });
        list.lifted = Some(item);
        list.lay_out();
        list.slide_from(before);
    });
}

/// Moves what you're dragging along with the mouse, and the other rows out of its
/// way. Says whether anything moved.
pub fn drag(y: f32) -> bool {
    LIST.with_borrow_mut(|list| {
        let lowest = LIST_TOP + list.height() - ROW_HEIGHT;
        let Some(dragged) = &mut list.dragged else {
            return false;
        };
        let top = (y - dragged.hold).clamp(LIST_TOP, lowest);
        let has_moved = top != dragged.top;
        dragged.top = top;
        // Pick the spot that's closest to it.
        let old_spot = dragged.spot;
        let row = (top - LIST_TOP + list.scroll) / ROW_HEIGHT;
        let away = |spot: &(Spot, f32)| (spot.1 - row).abs();
        let spots = list.spots().into_iter();
        let closest = spots.min_by(|one, other| away(one).total_cmp(&away(other)));
        let spot = closest.map_or(old_spot, |(spot, _)| spot);
        if spot == old_spot {
            return has_moved;
        }
        let before = list.tops();
        if let Some(dragged) = &mut list.dragged {
            dragged.spot = spot;
        }
        list.lay_out();
        list.slide_from(before);
        true
    })
}

/// Scrolls while you drag something, but not past the last spot for it. Says
/// whether the list moved.
pub fn scroll_dragged(distance: f32) -> bool {
    LIST.with_borrow_mut(|list| {
        // What you're dragging needs a row there too.
        let last = list.spots().last().map_or(0.0, |(_, row)| row.floor());
        let end = (last + 1.0) * ROW_HEIGHT;
        let room = (end - list.height() - list.scroll).max(0.0);
        list.jump(list.scroll + distance.min(room))
    })
}

/// Lets go of what you're dragging, so it slides into its new spot.
pub fn drop_dragged() {
    LIST.with_borrow_mut(|list| {
        let mut before = list.tops();
        let order = list.folder_order();
        let members = list.members_now();
        let Some(dragged) = list.dragged.take() else {
            return;
        };
        let is_form = list.page != Page::List;
        match (dragged.item, dragged.spot) {
            // This only counts once you click Save.
            _ if is_form => list.members = members,
            (Item::Folder(old), Spot::Folder(new)) => {
                let folder = list.folders.remove(old);
                list.folders.insert(new, folder);
                list.lifted = Some(Item::Folder(new));
                // The folders have other numbers now, so look up what they were.
                let renumber = |(item, top)| match item {
                    Item::Folder(old) => {
                        let new = order.iter().position(|index| *index == old);
                        (Item::Folder(new.unwrap_or(old)), top)
                    }
                    _ => (item, top),
                };
                before = before.into_iter().map(renumber).collect();
            }
            (Item::Playlist(index), Spot::Playlist(folder, place))
                if dragged.spot != dragged.from =>
            {
                list.put_at(index, folder, place);
            }
            _ => {}
        }
        list.lay_out();
        list.slide_from(before);
        if dragged.spot != dragged.from && !is_form {
            list.save();
        }
    });
}

/// Lets what you were dragging slide back to where it was.
pub fn stop_dragging() {
    LIST.with_borrow_mut(|list| {
        let before = list.tops();
        if list.dragged.take().is_some() {
            list.lay_out();
            list.slide_from(before);
        }
    });
}

/// Slides rows a little closer to their place. Says whether any moved.
pub fn slide_step(seconds: f32) -> bool {
    LIST.with_borrow_mut(|list| {
        if list.sliding.is_empty() {
            return false;
        }
        let left = (-seconds * SLIDE_SPEED).exp();
        list.sliding.retain(|_, away| {
            *away *= left;
            away.abs() >= 0.3
        });
        if list.sliding.is_empty() && list.dragged.is_none() {
            list.lifted = None;
        }
        true
    })
}

/// Right-clicking a playlist lets you move it, and a folder opens its menu at
/// `place`.
pub fn right_click(item: Item, place: (f32, f32)) {
    LIST.with_borrow_mut(|list| {
        if list.page != Page::List {
            return;
        }
        match item {
            Item::Playlist(index) => list.go_to(Page::Move(index)),
            Item::Folder(folder) => {
                list.menu = Some(Menu { folder, place });
                list.version += 1;
            }
            Item::NoFolder => {}
        }
    });
}

pub fn press_button(button: PageButton) {
    LIST.with_borrow_mut(|list| {
        list.version += 1;
        let menu = list.menu.take();
        match (button, list.page) {
            (PageButton::Rename, _) => {
                if let Some(Menu { folder, .. }) = menu {
                    // Select it all, so that you can type a new one straight away.
                    list.folder_name = TextBox::new(&list.folders[folder].name);
                    list.folder_name.select_all();
                    list.renaming = Some(folder);
                }
            }
            (PageButton::Edit, _) => {
                if let Some(Menu { folder, .. }) = menu {
                    list.go_to(Page::EditFolder(folder));
                }
            }
            (PageButton::Add, _) => list.go_to(Page::NewFolder),
            (PageButton::Main, Page::Move(playlist)) => {
                list.go_to(Page::NewFolder);
                list.ticked[playlist] = true;
            }
            (PageButton::Main, _) => list.keep_folder(),
            (PageButton::Back, _) => list.go_to(Page::List),
            (PageButton::Delete, Page::EditFolder(index)) if list.is_deleting => {
                list.folders.remove(index);
                list.save();
                list.go_to(Page::List);
            }
            (PageButton::Open, Page::Move(index)) => {
                let uri = list.playlists[index].uri.clone();
                // This can take a moment, so don't make the panel wait.
                thread::spawn(move || report(spotify_app::open_at(&uri)));
            }
            (PageButton::Open, _) => {}
            // The first click only asks whether you're sure.
            (PageButton::Delete, _) => list.is_deleting = true,
            (PageButton::Settings, _) => {} // the panel opens those
        }
    });
}

/// Plays a playlist, without waiting for it to start.
pub fn play(index: usize, bar: HWND) {
    LIST.with_borrow_mut(|list| {
        list.version += 1;
        list.playing = Some(index);
        list.picked = Some(Instant::now());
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

/// Marks the playlist that Spotify says is playing, even if you started it there.
/// `None` means that the song isn't from a playlist.
pub fn show_playing(uri: Option<&str>) {
    LIST.with_borrow_mut(|list| {
        if (list.picked).is_some_and(|when| when.elapsed() < SETTLE_TIME) {
            return;
        }
        let playing = uri.and_then(|uri| list.find(uri));
        if playing != list.playing {
            list.playing = playing;
            list.version += 1;
        }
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
    /// Finds a playlist by Spotify's own name for it. Only the last part counts, as
    /// there's an older way of writing the rest.
    fn find(&self, uri: &str) -> Option<usize> {
        let last = |uri: &str| uri.rsplit(':').next().map(str::to_string);
        self.playlists
            .iter()
            .position(|playlist| last(&playlist.uri) == last(uri))
    }

    /// Goes to another page. The main list stays where you left it.
    fn go_to(&mut self, page: Page) {
        if self.page == Page::List {
            self.list_scroll = self.scroll;
        }
        self.page = page;
        self.menu = None;
        self.members.clear();
        self.is_deleting = false;
        self.message.clear();
        self.clicked = None;
        if page == Page::NewFolder {
            self.folder_name = TextBox::default();
            self.ticked.fill(false);
        }
        if let Page::EditFolder(folder) = page {
            self.folder_name = TextBox::new(&self.folders[folder].name);
            self.members = self.playlists_in(Some(folder));
            for index in 0..self.playlists.len() {
                self.ticked[index] = self.folder_of(index) == Some(folder);
            }
        }
        self.arrange();
        self.jump(if page == Page::List {
            self.list_scroll
        } else {
            0.0
        });
    }

    /// Works out which rows this page has, and puts them there straight away.
    fn arrange(&mut self) {
        // The folders may have other numbers now.
        self.dragged = None;
        self.lifted = None;
        self.sliding.clear();
        self.lay_out();
    }

    fn lay_out(&mut self) {
        self.version += 1;
        let playlists = 0..self.playlists.len();
        let folders = 0..self.folders.len();
        let mut shown = Vec::new();
        match self.page {
            Page::List if self.is_filtered() => {
                // This looks inside closed folders too.
                let wanted = self.filter.text().trim_end().to_lowercase();
                for index in playlists {
                    let name = shown_name(&self.playlists[index]).to_lowercase();
                    if name.contains(&wanted) {
                        shown.push(Item::Playlist(index));
                    }
                }
            }
            Page::List => {
                // Where the playlist you're dragging goes, if you are.
                let dragged = self.dragged.as_ref();
                let gap = dragged.map(|dragged| (dragged.item, dragged.spot));
                for folder in self.folder_order() {
                    let item = Item::Folder(folder);
                    shown.push(item);
                    let is_held = gap.is_some_and(|(dragged, _)| dragged == item);
                    let start = shown.len();
                    if self.folders[folder].is_open && !is_held {
                        shown.extend(self.others_in(Some(folder)).map(Item::Playlist));
                    }
                    if let Some((item, Spot::Playlist(Some(target), place))) = gap
                        && target == folder
                    {
                        // A closed folder only shows this one.
                        shown.insert((start + place).min(shown.len()), item);
                    }
                }
                let start = shown.len();
                shown.extend(self.others_in(None).map(Item::Playlist));
                if let Some((item, Spot::Playlist(None, place))) = gap {
                    shown.insert(start + place, item);
                }
            }
            Page::Move(_) => {
                shown.extend(folders.map(Item::Folder));
                shown.push(Item::NoFolder);
            }
            Page::NewFolder | Page::EditFolder(_) => {
                // The ones that are in it go first, in their own order.
                let members = self.members_now();
                let others = playlists.filter(|index| !members.contains(index));
                shown.extend(others.map(Item::Playlist));
                shown.splice(0..0, members.iter().copied().map(Item::Playlist));
            }
        }
        self.shown = shown;
        // The list may be shorter now.
        self.jump(self.scroll);
    }

    /// The folder whose menu is open, or that you're renaming.
    fn held_folder(&self) -> Option<usize> {
        self.renaming.or(self.menu.map(|menu| menu.folder))
    }

    fn stop_renaming(&mut self, keeps: bool) -> bool {
        let Some(folder) = self.renaming.take() else {
            return false;
        };
        self.version += 1;
        let name = std::mem::take(&mut self.folder_name).text();
        let name = name.trim().to_string();
        // Without a new name, it keeps the old one.
        if keeps && !name.is_empty() && name != self.folders[folder].name {
            self.folders[folder].name = name;
            self.save();
        }
        true
    }

    /// The playlists in the folder you're changing, with the one you're dragging
    /// already in its new place.
    fn members_now(&self) -> Vec<usize> {
        let mut members = self.members.clone();
        if let Some(dragged) = &self.dragged
            && let (Item::Playlist(index), Spot::Playlist(_, place)) = (dragged.item, dragged.spot)
            && members.contains(&index)
        {
            members.retain(|other| *other != index);
            members.insert(place, index);
        }
        members
    }

    /// The numbers of the folders, from top to bottom.
    fn folder_order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.folders.len()).collect();
        if let Some(dragged) = &self.dragged
            && let (Item::Folder(folder), Spot::Folder(spot)) = (dragged.item, dragged.spot)
        {
            order.remove(folder);
            order.insert(spot, folder);
        }
        order
    }

    /// The playlists in a folder, or outside all of them, in the order you chose.
    fn playlists_in(&self, folder: Option<usize>) -> Vec<usize> {
        let order = match folder {
            Some(folder) => &self.folders[folder].uris,
            None => &self.loose,
        };
        let mut playlists: Vec<usize> = (0..self.playlists.len())
            .filter(|index| self.folder_of(*index) == folder)
            .collect();
        // Ones without a place yet, such as new ones, go first.
        playlists.sort_by_key(|index| {
            let uri = &self.playlists[*index].uri;
            order.iter().position(|other| other == uri)
        });
        playlists
    }

    /// The same, but without the one you're dragging.
    fn others_in(&self, folder: Option<usize>) -> impl Iterator<Item = usize> + use<> {
        let dragged = self.dragged.as_ref().map(|dragged| dragged.item);
        let is_other = move |index: &usize| Some(Item::Playlist(*index)) != dragged;
        self.playlists_in(folder).into_iter().filter(is_other)
    }

    /// Whether a playlist is drawn as part of a folder.
    fn is_inside(&self, playlist: usize) -> bool {
        if let Some(dragged) = &self.dragged
            && dragged.item == Item::Playlist(playlist)
        {
            return matches!(dragged.spot, Spot::Playlist(Some(_), _));
        }
        self.folder_of(playlist).is_some()
    }

    /// Where you could drop what you're dragging, and which row that is. The rows
    /// are counted without the one you're dragging.
    fn spots(&self) -> Vec<(Spot, f32)> {
        let Some(dragged) = &self.dragged else {
            return Vec::new();
        };
        if let Page::EditFolder(folder) = self.page {
            let places = 0..self.members.len();
            return places
                .map(|place| (Spot::Playlist(Some(folder), place), place as f32))
                .collect();
        }
        let is_folder = matches!(dragged.item, Item::Folder(_));
        let mut spots = Vec::new();
        let mut row = 0;
        let mut above = 0;
        for folder in 0..self.folders.len() {
            if dragged.item == Item::Folder(folder) {
                continue;
            }
            if is_folder {
                spots.push((Spot::Folder(above), row as f32));
            }
            above += 1;
            row += 1; // the folder itself
            let count = self.others_in(Some(folder)).count();
            let is_open = self.folders[folder].is_open;
            if !is_folder {
                // The end of a folder is also where the next thing starts. So
                // that you can reach both, the end is a little higher up.
                let first = if is_open { 0 } else { count };
                for place in first..=count {
                    let higher = if place == count { 0.4 } else { 0.0 };
                    let row = (row + place - first) as f32 - higher;
                    spots.push((Spot::Playlist(Some(folder), place), row));
                }
            }
            if is_open {
                row += count;
            }
        }
        if is_folder {
            spots.push((Spot::Folder(above), row as f32));
            return spots;
        }
        for place in 0..=self.others_in(None).count() {
            let lower = if place == 0 && above > 0 { 0.25 } else { 0.0 };
            spots.push((Spot::Playlist(None, place), (row + place) as f32 + lower));
        }
        spots
    }

    /// How far below the top of the list a row is drawn right now.
    fn top_of(&self, place: usize, item: Item) -> f32 {
        if let Some(dragged) = &self.dragged
            && item == dragged.item
        {
            return dragged.top - LIST_TOP;
        }
        let away = self.sliding.get(&item).copied().unwrap_or(0.0);
        place as f32 * ROW_HEIGHT - self.scroll + away
    }

    fn tops(&self) -> HashMap<Item, f32> {
        let rows = self.shown.iter().enumerate();
        rows.map(|(place, &item)| (item, self.top_of(place, item)))
            .collect()
    }

    /// Makes rows start from where they were before, and slide to their new place.
    fn slide_from(&mut self, before: HashMap<Item, f32>) {
        self.sliding.clear();
        for (place, item) in self.shown.iter().enumerate() {
            if let Some(top) = before.get(item) {
                let away = top - (place as f32 * ROW_HEIGHT - self.scroll);
                if away != 0.0 {
                    self.sliding.insert(*item, away);
                }
            }
        }
        if self.sliding.is_empty() && self.dragged.is_none() {
            self.lifted = None; // it's already where it should be
        }
    }

    fn text_box(&mut self) -> &mut TextBox {
        match self.page {
            Page::List if self.renaming.is_none() => &mut self.filter,
            _ => &mut self.folder_name,
        }
    }

    /// Shows what matches, after the text box has changed.
    fn has_typed(&mut self) {
        self.version += 1;
        if self.page != Page::List || self.renaming.is_some() {
            return;
        }
        self.arrange();
        // Select the first one, so that Enter plays it.
        self.selected = if self.is_filtered() {
            self.shown.first().copied()
        } else {
            None
        };
        self.clicked = None;
        self.jump(0.0);
    }

    fn is_filtered(&self) -> bool {
        !self.filter.is_empty()
    }

    fn is_ticked(&self, item: Item) -> bool {
        match (self.page, item) {
            (Page::Move(playlist), Item::Folder(index)) => self.folder_of(playlist) == Some(index),
            (Page::Move(playlist), Item::NoFolder) => self.folder_of(playlist).is_none(),
            (_, Item::Playlist(index)) => self.ticked[index],
            _ => false,
        }
    }

    /// Which folder a playlist is in, if any.
    fn folder_of(&self, playlist: usize) -> Option<usize> {
        let uri = &self.playlists[playlist].uri;
        self.folders
            .iter()
            .position(|folder| folder.uris.contains(uri))
    }

    fn open_or_close(&mut self, folder: usize) {
        self.folders[folder].is_open = !self.folders[folder].is_open;
        self.arrange();
        self.save();
    }

    /// Puts a playlist in a folder, or in none, and goes back to the list.
    fn move_to(&mut self, playlist: usize, folder: Option<usize>) {
        self.put_in(playlist, folder);
        self.save();
        self.go_to(Page::List);
    }

    /// A playlist can only be in one folder, so this takes it out of any other.
    fn put_in(&mut self, playlist: usize, folder: Option<usize>) {
        let uri = self.playlists[playlist].uri.clone();
        for folder in &mut self.folders {
            folder.uris.retain(|other| *other != uri);
        }
        if let Some(folder) = folder {
            self.folders[folder].uris.push(uri);
        }
    }

    /// Puts a playlist at a place in a folder, or outside all of them.
    fn put_at(&mut self, playlist: usize, folder: Option<usize>, place: usize) {
        self.put_in(playlist, None);
        let mut playlists = self.playlists_in(folder);
        playlists.retain(|other| *other != playlist);
        playlists.insert(place.min(playlists.len()), playlist);
        let uris = playlists
            .iter()
            .map(|index| self.playlists[*index].uri.clone())
            .collect();
        match folder {
            Some(folder) => self.folders[folder].uris = uris,
            None => self.loose = uris,
        }
    }

    /// Makes the new folder, or changes the old one, to match the name and ticks.
    fn keep_folder(&mut self) {
        let name = self.folder_name.text().trim().to_string();
        if name.is_empty() {
            return; // it needs a name first
        }
        let is_new = self.page == Page::NewFolder;
        let folder = match self.page {
            Page::EditFolder(folder) => folder,
            _ => {
                self.folders.push(Folder {
                    name: String::new(),
                    is_open: true,
                    uris: Vec::new(),
                });
                self.folders.len() - 1
            }
        };
        self.folders[folder].name = name;
        for index in 0..self.playlists.len() {
            let was_in = self.folder_of(index) == Some(folder);
            if self.ticked[index] != was_in {
                self.put_in(index, self.ticked[index].then_some(folder));
            }
        }
        // Use the order you dragged them into. New ones stay at the end.
        let order: Vec<&String> = (self.members.iter())
            .map(|index| &self.playlists[*index].uri)
            .collect();
        let place = |uri: &String| order.iter().position(|other| *other == uri);
        (self.folders[folder].uris).sort_by_key(|uri| place(uri).unwrap_or(usize::MAX));
        self.save();
        self.go_to(Page::List);
        if is_new && !self.is_filtered() {
            // Show it to you.
            let place = self
                .shown
                .iter()
                .position(|item| *item == Item::Folder(folder));
            self.jump(place.unwrap_or(0) as f32 * ROW_HEIGHT);
        }
    }

    fn save(&mut self) {
        let saved = Saved {
            folders: self.folders.clone(),
            loose: self.loose.clone(),
        };
        if let Err(error) = folders::save(&saved) {
            self.message = format!("Couldn't save your folders. {}", error.message());
        }
    }

    /// Goes straight to a place, without gliding there.
    fn jump(&mut self, place: f32) -> bool {
        let place = place.clamp(0.0, self.furthest());
        let has_moved = place != self.scroll;
        self.scroll = place;
        self.target = place;
        self.speed = 0.0;
        has_moved
    }

    fn height(&self) -> f32 {
        match self.page {
            Page::List => FULL_HEIGHT,
            _ => SHORT_HEIGHT,
        }
    }

    /// How far down it can scroll.
    fn furthest(&self) -> f32 {
        // While you drag an open folder, leave room for what's in it. Otherwise the
        // list could jump.
        let hidden = self.dragged.as_ref().map_or(0, |dragged| dragged.hidden);
        let count = self.shown.len() + hidden;
        (count as f32 * ROW_HEIGHT - self.height()).max(0.0)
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
    use super::Item::{Folder as F, Playlist as P};
    use super::*;

    fn fill_with(names: &[&str]) {
        let mut playlists = Vec::new();
        for (index, name) in names.iter().enumerate() {
            playlists.push(Playlist {
                name: name.to_string(),
                uri: index.to_string(),
                cover: String::new(),
            });
        }
        fill(playlists, HWND::default());
    }

    fn shown() -> Vec<Item> {
        rows().iter().map(|row| row.item).collect()
    }

    fn right_click(item: Item) {
        super::right_click(item, (0.0, 0.0));
    }

    fn type_text(text: &str) {
        clear_text();
        insert(text);
    }

    #[test]
    fn keeps_blank_names_blank() {
        fill_with(&["Gym", "\u{2800}", "", "🌊🌊"]);
        let names: Vec<String> = (0..4).map(name).collect();
        assert_eq!(names, ["Gym", "", "", "🌊🌊"]);
    }

    #[test]
    fn typing_filters_the_list() {
        fill_with(&["Gym", "Good Times", "\u{2800}", "Été", "🌊 waves", "good"]);
        let search = |text: &str| {
            type_text(text);
            shown()
        };
        assert_eq!(search("GOOD"), [P(1), P(5)]);
        assert_eq!(press_enter(), Some(1));
        assert_eq!(row_at(LIST_TOP + ROW_HEIGHT * 1.5), Some(P(5)));
        assert_eq!(search("good t"), [P(1)]);
        delete(Step::Left);
        assert_eq!(shown(), [P(1), P(5)]); // the space at the end doesn't matter
        assert_eq!(search("éTÉ"), [P(3)]);
        assert_eq!(search("🌊"), [P(4)]);
        assert_eq!(search("nothing like this"), []);
        assert!(has_no_matches() && press_enter().is_none());
        select_next(true);
        assert!(clear_text() && !clear_text());
        assert_eq!(shown().len(), 6);
        assert_eq!(press_enter(), None);
    }

    #[test]
    fn makes_changes_and_deletes_folders() {
        fill_with(&["A", "B", "C", "D"]);
        // A new folder with B and D in it. It can't be made without a name.
        press_button(PageButton::Add);
        click(P(1));
        click(P(3));
        press_button(PageButton::Main);
        assert!(page() == Page::NewFolder && tick_count() == 2);
        type_text("Rap");
        press_button(PageButton::Main);
        assert_eq!(shown(), [F(0), P(1), P(3), P(0), P(2)]);
        assert_eq!(folder(0), ("Rap".to_string(), 2, true));
        assert!(rows()[1].is_inside && !rows()[3].is_inside);

        // Closing it hides them, but the filter still finds them.
        click(F(0));
        assert_eq!(shown(), [F(0), P(0), P(2)]);
        type_text("d");
        assert_eq!(shown(), [P(3)]);
        clear_text();

        // Move A to a second folder, made from the page for moving.
        right_click(P(0));
        assert_eq!(shown(), [F(0), Item::NoFolder]);
        press_button(PageButton::Main);
        assert_eq!(tick_count(), 1);
        type_text("Techno");
        assert_eq!(press_enter(), None);
        assert_eq!(shown(), [F(0), F(1), P(0), P(2)]);

        // Then to the first one, and out again.
        right_click(P(0));
        assert!(rows()[1].is_ticked);
        click(F(0));
        assert_eq!((folder(0).1, folder(1).1), (3, 0));
        right_click(P(0));
        click(Item::NoFolder);
        assert_eq!((folder(0).1, folder(1).1), (2, 0));

        // Rename the first one and take D out of it.
        right_click(F(0));
        press_button(PageButton::Edit);
        assert!(typed().text() == "Rap" && tick_count() == 2);
        type_text("Old rap");
        click(P(3));
        press_button(PageButton::Main);
        assert_eq!(folder(0), ("Old rap".to_string(), 1, false));

        // Deleting takes two clicks, and keeps the playlists.
        right_click(F(0));
        press_button(PageButton::Edit);
        press_button(PageButton::Delete);
        assert!(is_deleting());
        press_button(PageButton::Delete);
        assert_eq!(shown(), [F(0), P(0), P(1), P(2), P(3)]);
        assert_eq!(folder(0).0, "Techno");
    }

    #[test]
    fn renames_a_folder_in_the_list() {
        fill_with(&["A", "B"]);
        press_button(PageButton::Add);
        type_text("Rap");
        press_button(PageButton::Main);
        let start = || {
            right_click(F(0));
            assert!(menu().is_some() && rows()[0].is_held && !can_drag(F(0)));
            press_button(PageButton::Rename);
            assert!(menu().is_none() && renaming() == Some(0));
            assert_eq!(selected_text(), "Rap");
        };
        let name = || folder(0).0;

        // Escape leaves the name alone, and so does an empty name.
        start();
        insert("s");
        assert!(stop_renaming(false) && !stop_renaming(false));
        assert!(name() == "Rap" && typed().is_empty());
        start();
        clear_text();
        assert_eq!((press_enter(), name()), (None, "Rap".to_string()));

        // Enter keeps it. None of this touches the filter.
        start();
        edit_text(|text| text.step(Step::End, false));
        insert("s ");
        assert!(typed().is_empty() && shown().len() == 3);
        assert_eq!((press_enter(), renaming()), (None, None));
        assert_eq!(name(), "Raps");

        // The menu closes without doing anything.
        right_click(F(0));
        assert!(close_menu() && !close_menu() && !rows()[0].is_held);
    }

    #[test]
    fn changing_a_folder_can_reorder_it() {
        fill_with(&["A", "B", "C", "D"]);
        press_button(PageButton::Add);
        type_text("Rap");
        click(P(1));
        click(P(3));
        press_button(PageButton::Main);
        let edit = || {
            right_click(F(0));
            press_button(PageButton::Edit);
        };
        let height = |row: f32| LIST_TOP + ROW_HEIGHT * row;
        let drag_to = |from: usize, to: f32| {
            lift(shown()[from], height(from as f32 + 0.5));
            drag(height(to + 0.5));
            drop_dragged();
            while slide_step(0.003) {}
        };

        // The ones in it are at the top, and only those can move.
        edit();
        assert_eq!(shown(), [P(1), P(3), P(0), P(2)]);
        assert_eq!(divider(), Some(height(2.0)));
        assert!(can_drag(P(3)) && !can_drag(P(0)));
        drag_to(0, 9.0);
        assert_eq!(shown(), [P(3), P(1), P(0), P(2)]);

        // Going back without saving changes nothing.
        go_back();
        assert_eq!(shown(), [F(0), P(1), P(3), P(0), P(2)]);

        // Saving keeps the order, and puts new ones at the end.
        edit();
        drag_to(1, 0.0);
        click(P(0));
        press_button(PageButton::Main);
        assert_eq!(shown(), [F(0), P(3), P(1), P(0), P(2)]);
        assert_eq!(divider(), None);
    }

    #[test]
    fn marks_what_spotify_is_playing() {
        fill_with(&["A", "B", "C"]);
        let playing = || rows().iter().position(|row| row.is_playing);
        assert_eq!(playing(), None);
        show_playing(Some("spotify:playlist:1"));
        assert_eq!(playing(), Some(1));
        // The older way of writing it.
        show_playing(Some("spotify:user:me:playlist:2"));
        assert_eq!(playing(), Some(2));
        // One that isn't yours, and then a song from an album.
        show_playing(Some("spotify:playlist:9"));
        assert_eq!(playing(), None);
        show_playing(Some("spotify:playlist:0"));
        show_playing(None);
        assert_eq!(playing(), None);

        // You've only just picked one here, so Spotify may be behind.
        LIST.with_borrow_mut(|list| {
            list.playing = Some(0);
            list.picked = Some(Instant::now());
        });
        show_playing(Some("spotify:playlist:2"));
        assert_eq!(playing(), Some(0));
    }

    #[test]
    fn dragging_moves_a_folder() {
        fill_with(&["A", "B", "C", "D"]);
        for (name, playlists) in [("One", 0..2), ("Two", 2..3), ("Three", 3..3)] {
            press_button(PageButton::Add);
            type_text(name);
            playlists.for_each(|index| _ = click(P(index)));
            press_button(PageButton::Main);
        }
        move_by(-1000.0);
        let order = || (0..3).map(|index| folder(index).0).collect::<Vec<_>>();
        let height = |row: f32| LIST_TOP + ROW_HEIGHT * row;
        assert_eq!(shown(), [F(0), P(0), P(1), F(1), P(2), F(2), P(3)]);

        // It closes while you hold it, and follows the mouse.
        lift(F(0), height(0.5));
        let settle = || while slide_step(0.003) {};
        settle();
        let tops =
            || -> Vec<(Item, f32)> { rows().iter().map(|row| (row.item, row.top)).collect() };
        assert_eq!(tops()[0], (F(1), height(1.0)));
        assert!(drag(height(0.8)) && !drag(height(0.8)));
        let last = rows().pop().unwrap();
        assert!(last.is_dragged && last.item == F(0) && (last.top - height(0.3)).abs() < 0.01);

        // Past the second folder, that one slides up into its place.
        assert!(drag(height(2.6)));
        let second = |tops: Vec<(Item, f32)>| tops.iter().find(|row| row.0 == F(1)).unwrap().1;
        assert_eq!(second(tops()), height(1.0));
        slide_step(0.003);
        assert!(second(tops()) < height(1.0) && second(tops()) > height(0.0));
        settle();
        assert_eq!(second(tops()), height(0.0));

        // Below the last folder. Loose playlists stay under all of them.
        drag(5000.0);
        // They all fit, so there's nothing to scroll to.
        assert!(!scroll_dragged(50.0));
        drop_dragged();
        settle();
        assert_eq!(order(), ["Two", "Three", "One"]);
        assert_eq!(shown(), [F(0), P(2), F(1), F(2), P(0), P(1), P(3)]);
        assert_eq!(rows()[3].top, height(3.0));

        // Back up between the first two.
        lift(F(2), height(3.5));
        drag(height(2.1));
        drop_dragged();
        settle();
        assert_eq!(order(), ["Two", "One", "Three"]);

        // Changing your mind puts everything back.
        let before = tops();
        lift(F(1), height(2.5));
        drag(0.0);
        stop_dragging();
        settle();
        drop_dragged();
        assert!(order() == ["Two", "One", "Three"] && tops() == before);
        lift(F(9), 0.0);
        assert!(!drag(0.0));
    }

    #[test]
    fn dragging_moves_a_playlist() {
        fill_with(&["A", "B", "C", "D", "E", "F"]);
        for (name, playlists) in [("One", 0..3), ("Two", 3..4)] {
            press_button(PageButton::Add);
            type_text(name);
            playlists.for_each(|index| _ = click(P(index)));
            press_button(PageButton::Main);
        }
        click(F(1));
        move_by(-1000.0);
        let height = |row: f32| LIST_TOP + ROW_HEIGHT * row;
        // Holds a row by its middle, and drops it with its top at another row.
        let drag_to = |from: usize, to: f32| {
            lift(shown()[from], height(from as f32 + 0.5));
            drag(height(to + 0.5));
            while slide_step(0.003) {}
        };
        let drop_it = || {
            drop_dragged();
            while slide_step(0.003) {}
        };
        assert_eq!(shown(), [F(0), P(0), P(1), P(2), F(1), P(4), P(5)]);

        // Inside its folder, and outside all of them.
        drag_to(1, 2.0);
        drop_it();
        assert_eq!(shown(), [F(0), P(1), P(0), P(2), F(1), P(4), P(5)]);
        drag_to(6, 5.0);
        drop_it();
        assert_eq!(shown(), [F(0), P(1), P(0), P(2), F(1), P(5), P(4)]);

        // The end of an open folder, and just below the last folder.
        drag_to(5, 3.7);
        assert!(rows().pop().unwrap().is_inside);
        drop_it();
        assert_eq!(shown(), [F(0), P(1), P(0), P(2), P(5), F(1), P(4)]);
        drag_to(1, 5.2);
        assert!(!rows().pop().unwrap().is_inside);
        drop_it();
        assert_eq!(shown(), [F(0), P(0), P(2), P(5), F(1), P(1), P(4)]);

        // Below a closed folder it goes in there, at the end.
        drag_to(6, 4.8);
        assert!(rows().pop().unwrap().is_inside);
        drop_it();
        assert_eq!(shown(), [F(0), P(0), P(2), P(5), F(1), P(1)]);
        click(F(1));
        assert_eq!(shown()[4..], [F(1), P(3), P(4), P(1)]);

        // You can't go above the first folder, and Escape puts it back.
        drag_to(1, -5.0);
        assert!(rows().pop().unwrap().is_inside);
        stop_dragging();
        drop_it();
        assert_eq!(shown()[..3], [F(0), P(0), P(2)]);

        // A filtered list has no order to change.
        type_text("a");
        assert!(!can_drag(P(0)) && shown() == [P(0)]);
    }

    #[test]
    fn keeps_your_place_in_the_list() {
        fill_with(&["Song"; 84]);
        move_by(500.0);
        right_click(P(30));
        assert_eq!(shown(), [Item::NoFolder]);
        assert!(go_back() && !go_back());
        assert!(!move_by(0.0) && row_at(LIST_TOP) == Some(P(20)));
    }

    #[test]
    fn arrow_keys_stay_in_sight() {
        fill_with(&["Song"; 84]);
        for _ in 0..100 {
            select_next(true);
        }
        while scroll_step(0.003) {}
        assert_eq!(press_enter(), Some(83));
        assert_eq!(shown().last(), Some(&P(83)));
        for _ in 0..100 {
            select_next(false);
        }
        while scroll_step(0.003) {}
        assert_eq!((press_enter(), shown()[0]), (Some(0), P(0)));
    }

    #[test]
    fn scrolls_and_stops_at_the_ends() {
        fill_with(&["Song"; 84]);
        assert_eq!(row_at(LIST_TOP + 1.0), Some(P(0)));
        turn_wheel(-1.0);
        while scroll_step(0.003) {}
        assert_eq!(row_at(LIST_TOP + 1.0), Some(P(3)));
        turn_wheel(-1000.0);
        while scroll_step(0.003) {}
        assert_eq!(row_at(LIST_TOP + list_height() - 1.0), Some(P(83)));
        assert_eq!(shown().last(), Some(&P(83)));
        turn_wheel(1000.0);
        while scroll_step(0.003) {}
        assert_eq!(shown()[0], P(0));
    }

    #[test]
    fn wheel_keeps_its_speed_and_never_goes_too_far() {
        fill_with(&["Song"; 84]);
        let place = || LIST.with_borrow(|list| list.scroll);
        // How far it moves in each step, for three notches one after another.
        let mut steps = Vec::new();
        for _ in 0..3 {
            turn_wheel(-1.0);
            for _ in 0..22 {
                let before = place();
                scroll_step(0.003);
                steps.push(place() - before);
            }
        }
        // It may speed up or slow down, but only a little at a time.
        assert!(steps.windows(2).all(|two| (two[1] - two[0]).abs() < 0.8));
        while scroll_step(0.003) {
            assert!(place() <= NOTCH * 3.0 + 0.01);
        }
        assert_eq!(place(), NOTCH * 3.0);

        // Turning back at the very end doesn't go past it either.
        turn_wheel(-1000.0);
        scroll_step(0.1);
        turn_wheel(1000.0);
        while scroll_step(0.003) {
            assert!(place() >= -0.01);
        }
        assert_eq!(place(), 0.0);
        // Neither does one very long frame.
        turn_wheel(-1.0);
        scroll_step(1.0);
        assert_eq!(place(), NOTCH);
    }

    #[test]
    fn plays_on_a_double_click_only() {
        fill_with(&["One", "Two"]);
        assert!(!click(P(0)));
        assert!(!click(P(1))); // a different row
        assert!(click(P(1)));
        assert!(!click(P(1))); // the third click of three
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
        let bottom = scrollbar().unwrap().0 + height;
        assert!((bottom - (LIST_TOP + list_height())).abs() < 0.01);
        assert_eq!(shown().last(), Some(&P(83)));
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
