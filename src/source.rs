// Where the song that's playing comes from: its page on Spotify, its artist and
// album, and the playlist if it's in one. Windows tells us their names, but only
// Spotify knows where to find them.
//
// We ask once when the panel opens, and once for each new song while it's open.
// Asking takes a moment, so a thread of its own does that.

use std::cell::RefCell;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;

use crate::account::{self, Playing};
use crate::app::report;
use crate::playlists;
use crate::setup;
use crate::spotify_app;
use crate::window::{ACCOUNT_NEWS, notifier};

/// What a link to Spotify says.
pub const LINK_WORDS: &str = "Open Spotify";

/// Spotify's website can be a bit behind the Spotify app, so if it still names
/// another song, we ask again after a while.
const TRIES: u32 = 4;
const TRY_AGAIN_AFTER: Duration = Duration::from_millis(1000);
/// After this long, you no longer expect your click to do anything.
const CLICK_LASTS: Duration = Duration::from_secs(10);

/// Something in the panel that opens in Spotify when you click it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Link {
    /// The playlist you're playing from, or else the album.
    Playing,
    Song,
    Artist,
    Album,
}

/// A song's title, and what Spotify says about it. That's `None` if it didn't
/// know the song.
type Answer = (String, Option<Playing>);

#[derive(Default)]
struct Source {
    // The song that's playing, by its title.
    title: Option<String>,
    has_asked: bool,
    // Whether the answer is still on its way.
    is_waiting: bool,
    playing: Option<Playing>,
    // What you clicked before the answer was here, and when.
    clicked: Option<(Link, Instant)>,
    // The way to the thread and back. Dropping these ends it.
    work: Option<(Sender<String>, Receiver<Answer>)>,
}

thread_local! {
    static SOURCE: RefCell<Source> = RefCell::default();
}

/// Notes which song is playing.
pub fn set_title(title: Option<&str>) {
    SOURCE.with_borrow_mut(|source| {
        if source.title.as_deref() != title {
            source.title = title.map(str::to_string);
            source.playing = None;
            source.has_asked = false;
        }
    });
}

/// Makes `keep_ready` ask again, as you may have picked another playlist.
pub fn start_over() {
    SOURCE.with_borrow_mut(|source| source.has_asked = false);
}

/// Forgets what Spotify told us, for when you disconnect. The title came from
/// Windows, so that stays.
pub fn clear() {
    SOURCE.with_borrow_mut(|source| {
        *source = Source {
            title: source.title.take(),
            ..Source::default()
        }
    });
}

/// Spotify's own name for the playlist that's playing, if the song is from one.
pub fn playlist() -> Option<String> {
    SOURCE.with_borrow(|source| source.playing.as_ref()?.playlist.clone())
}

/// Opens a link in Spotify. If we're still finding out where it goes, that happens
/// as soon as we know.
pub fn open(link: Link, bar: HWND) {
    let can_ask = setup::is_connected();
    let uri = SOURCE.with_borrow_mut(|source| {
        if !can_ask || source.title.is_none() {
            return Some(None); // there's nothing to find out
        }
        if let Some(playing) = &source.playing
            && !source.is_waiting
        {
            return Some(playing.find(link));
        }
        source.clicked = Some((link, Instant::now()));
        if !source.is_waiting {
            source.has_asked = false; // it didn't work before, so try again
        }
        None
    });
    match uri {
        Some(uri) => launch(uri),
        None => keep_ready(bar),
    }
}

/// Shows this in Spotify, or only opens Spotify if we don't know where to go.
fn launch(uri: Option<String>) {
    // This can take a moment, so don't make the panel wait.
    thread::spawn(move || {
        report(match uri {
            Some(uri) => spotify_app::open_at(&uri),
            None => spotify_app::open(),
        });
    });
}

/// Asks Spotify about this song, unless we already have. `bar` hears about it when
/// there's an answer.
pub fn keep_ready(bar: HWND) {
    if !setup::is_connected() {
        return;
    }
    SOURCE.with_borrow_mut(|source| {
        let Some(title) = source.title.clone().filter(|_| !source.has_asked) else {
            return;
        };
        source.has_asked = true;
        source.is_waiting = true;
        let (wanted, _) = source.work.get_or_insert_with(|| {
            let (wanted, inbox) = mpsc::channel();
            let (outbox, news) = mpsc::channel();
            let notify = notifier(bar, ACCOUNT_NEWS);
            thread::spawn(move || {
                work(&inbox, account::get_playing, TRY_AGAIN_AFTER, |answer| {
                    let _ = outbox.send(answer);
                    notify();
                });
            });
            (wanted, news)
        });
        let _ = wanted.send(title);
    });
}

/// Deals with what the thread has found out. The bar calls this.
pub fn receive() {
    let Some((playing, clicked)) = SOURCE.with_borrow_mut(Source::take_news) else {
        return;
    };
    if let Some(link) = clicked {
        launch(playing.as_ref().and_then(|playing| playing.find(link)));
    }
    if let Some(playing) = playing {
        playlists::show_playing(playing.playlist.as_deref());
        setup::note_answer();
    }
}

impl Source {
    /// Gives back the newest answer, and the link that was waiting for it.
    fn take_news(&mut self) -> Option<(Option<Playing>, Option<Link>)> {
        let (_, news) = self.work.as_ref()?;
        // An answer about the song before is no use any more.
        let (_, playing) = news
            .try_iter()
            .filter(|(title, _)| self.title.as_ref() == Some(title))
            .last()?;
        self.is_waiting = false;
        if playing.is_some() {
            self.playing = playing.clone();
        }
        let clicked = self.clicked.take();
        let clicked = clicked.filter(|(_, when)| when.elapsed() < CLICK_LASTS);
        Some((playing, clicked.map(|(link, _)| link)))
    }
}

impl Playing {
    /// Where a link goes, as Spotify's own name for it.
    fn find(&self, link: Link) -> Option<String> {
        let uri = match link {
            Link::Playing => self.playlist.as_ref().or(self.album.as_ref()),
            Link::Song => self.song.as_ref(),
            Link::Artist => self.artist.as_ref(),
            Link::Album => self.album.as_ref(),
        };
        uri.cloned()
    }
}

/// What the thread does until the app has no more use for it. If it fails, we go
/// without instead of complaining.
fn work(
    inbox: &Receiver<String>,
    ask: impl Fn() -> windows::core::Result<Option<Playing>>,
    try_again_after: Duration,
    tell: impl Fn(Answer),
) {
    while let Ok(mut title) = inbox.recv() {
        let mut tries = 0;
        let playing = loop {
            // While we were busy, you may have skipped to another song.
            if let Some(newer) = inbox.try_iter().last() {
                title = newer;
                tries = 0;
            }
            tries += 1;
            match ask() {
                Ok(Some(playing)) if playing.title == title => break Some(playing),
                Ok(_) if tries < TRIES => thread::sleep(try_again_after),
                _ => break None,
            }
        };
        tell((title, playing));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn playing(title: &str) -> Playing {
        Playing {
            title: title.to_string(),
            song: Some("song".to_string()),
            artist: None,
            album: Some("album".to_string()),
            playlist: None,
        }
    }

    /// Asks about "New", while Spotify names these songs one after another.
    fn ask_about_new(titles: &[&str]) -> (usize, Vec<Answer>) {
        let (wanted, inbox) = mpsc::channel();
        wanted.send("Old".to_string()).unwrap();
        wanted.send("New".to_string()).unwrap();
        drop(wanted);
        let (asked, told) = (Cell::new(0), RefCell::new(Vec::new()));
        let ask = || {
            asked.set(asked.get() + 1);
            Ok(titles.get(asked.get() - 1).map(|title| playing(title)))
        };
        work(&inbox, ask, Duration::ZERO, |answer| {
            told.borrow_mut().push(answer)
        });
        (asked.get(), told.take())
    }

    #[test]
    fn asks_again_until_it_is_the_right_song() {
        let answer = ("New".to_string(), Some(playing("New")));
        assert_eq!(ask_about_new(&["Old", "New"]), (2, vec![answer]));
        // It says so when it gives up, as a click may be waiting.
        let nothing = ("New".to_string(), None);
        assert_eq!(ask_about_new(&["Old"]), (4, vec![nothing]));
    }

    #[test]
    fn a_click_waits_for_the_answer() {
        let (wanted, _inbox) = mpsc::channel();
        let (outbox, news) = mpsc::channel();
        let mut source = Source {
            title: Some("New".to_string()),
            is_waiting: true,
            clicked: Some((Link::Playing, Instant::now())),
            work: Some((wanted, news)),
            ..Source::default()
        };
        outbox
            .send(("Old".to_string(), Some(playing("Old"))))
            .unwrap();
        assert_eq!(source.take_news(), None);
        assert!(source.is_waiting && source.clicked.is_some());

        let answer = Some(playing("New"));
        outbox.send(("New".to_string(), answer.clone())).unwrap();
        assert_eq!(source.take_news(), Some((answer, Some(Link::Playing))));
        assert!(!source.is_waiting && source.clicked.is_none());
    }

    #[test]
    fn links_go_to_the_right_place() {
        let mut playing = playing("A");
        let find = |playing: &Playing, link| playing.find(link).unwrap_or_default();
        assert_eq!(find(&playing, Link::Song), "song");
        assert_eq!(find(&playing, Link::Artist), "");
        assert_eq!(find(&playing, Link::Album), "album");
        assert_eq!(find(&playing, Link::Playing), "album");
        playing.playlist = Some("playlist".to_string());
        assert_eq!(find(&playing, Link::Playing), "playlist");
    }
}
