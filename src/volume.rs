// Spotify's own volume, which is separate from the volume in Windows.
//
// Only Spotify's website can change it, so this needs you to be signed in, and to
// have Premium. Without those there's no volume, and the panel doesn't show one.
//
// Asking a website takes a moment, so a thread of its own does that. The line in
// the panel moves straight away, and Spotify catches up.

use std::cell::RefCell;
use std::iter::once;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;
use windows::core::Result;

use crate::account::{self, Change, Speaker};
use crate::setup;
use crate::window::{ACCOUNT_NEWS, notifier};

/// How much one notch of the mouse wheel changes it.
const NOTCH: f32 = 5.0;
/// How quickly the line glides there. Higher is faster, and this takes a bit over
/// a tenth of a second.
const GLIDE_PULL: f32 = 30.0;
/// This close counts as being there.
const CLOSE_ENOUGH: f32 = 0.1;

/// The space between two changes. Dragging makes a lot of them, and Spotify stops
/// answering apps that ask too often.
const SEND_EVERY: Duration = Duration::from_millis(250);
/// How long we leave Spotify alone after it refuses one.
const REST: Duration = Duration::from_secs(3);
/// Spotify can still give the old volume just after a change, so don't ask yet.
const SETTLE_TIME: Duration = Duration::from_secs(5);

/// How often we look for Spotify on this PC, in case it's still starting.
const TRIES: u32 = 4;
const TRY_AGAIN_AFTER: Duration = Duration::from_secs(2);

/// What we ask the thread to do.
enum Wanted {
    Read,
    Set(u32),
}

/// What the thread tells us.
enum News {
    /// The volume now, or `None` if we can't control it.
    Is(Option<u32>),
    /// Spotify didn't answer, so there's no volume to show.
    NoAnswer,
    /// Spotify wouldn't change it to `tried`, so it's still at `now`.
    Refused { tried: u32, now: Option<u32> },
    /// You have to sign in again.
    Ended(String),
}

#[derive(Default)]
struct Volume {
    // From 0 to 100, or `None` while there's nothing to show.
    level: Option<f32>,
    // Where the line is. After turning the wheel, it's on its way to `level`.
    shown: f32,
    // Whether we've asked Spotify since the panel opened.
    has_asked: bool,
    // When you last changed it here.
    changed: Option<Instant>,
    // The way to the thread and back. Dropping these ends it.
    work: Option<(Sender<Wanted>, Receiver<News>)>,
}

thread_local! {
    static VOLUME: RefCell<Volume> = RefCell::default();
}

/// The volume from 0 to 100, or `None` if there shouldn't be a volume line.
pub fn level() -> Option<f32> {
    if !setup::is_connected() {
        return None;
    }
    VOLUME.with_borrow(|volume| volume.level)
}

/// Where the volume line is now. It's a bit behind `level` while it glides.
pub fn shown() -> f32 {
    VOLUME.with_borrow(|volume| volume.shown)
}

/// Glides a little further. Says whether the line moved.
pub fn glide_step(seconds: f32) -> bool {
    VOLUME.with_borrow_mut(|volume| volume.glide(seconds))
}

/// Makes `keep_ready` ask again, as you may have changed it in Spotify.
pub fn start_over() {
    VOLUME.with_borrow_mut(|volume| volume.has_asked = false);
}

/// Forgets everything, for when you disconnect.
pub fn clear() {
    VOLUME.take();
}

/// Asks Spotify for the volume, unless we already have. `bar` hears about it when
/// there's news.
pub fn keep_ready(bar: HWND) {
    if !setup::is_connected() {
        return;
    }
    VOLUME.with_borrow_mut(|volume| {
        let is_settling = (volume.changed).is_some_and(|when| when.elapsed() < SETTLE_TIME);
        if volume.has_asked || is_settling {
            return;
        }
        volume.has_asked = true;
        let (wanted, _) = volume.work.get_or_insert_with(|| {
            let (wanted, inbox) = mpsc::channel();
            let (outbox, news) = mpsc::channel();
            let notify = notifier(bar, ACCOUNT_NEWS);
            thread::spawn(move || {
                work(&inbox, |news| {
                    let _ = outbox.send(news);
                    notify();
                });
            });
            (wanted, news)
        });
        let _ = wanted.send(Wanted::Read);
    });
}

/// Changes the volume to this, from 0 to 100. The line goes there straight away,
/// so that it stays under the mouse.
pub fn set(level: f32) {
    VOLUME.with_borrow_mut(|volume| {
        volume.set(level);
        volume.arrive();
    });
}

/// Changes the volume by this many notches. The line glides there, as long as
/// `glide_step` gets called.
pub fn turn_wheel(notches: f32) {
    VOLUME.with_borrow_mut(|volume| {
        if let Some(level) = volume.level {
            volume.set(level + notches * NOTCH);
        }
    });
}

/// Deals with what the thread has found out. The bar calls this.
pub fn receive() {
    let mut has_answered = false;
    let ended = VOLUME.with_borrow_mut(|volume| {
        let news: Vec<News> = match &volume.work {
            Some((_, news)) => news.try_iter().collect(),
            None => Vec::new(),
        };
        has_answered = news.iter().any(|news| matches!(news, News::Is(_)));
        news.into_iter().filter_map(|news| volume.hear(news)).last()
    });
    if has_answered {
        setup::note_answer();
    }
    if let Some(message) = ended {
        clear();
        setup::sign_in_again(message);
    }
}

impl Volume {
    fn set(&mut self, level: f32) {
        let Some(before) = self.level else {
            return;
        };
        let level = level.clamp(0.0, 100.0);
        self.level = Some(level);
        // Spotify only knows whole numbers, so smaller changes can wait.
        if level.round() == before.round() {
            return;
        }
        self.changed = Some(Instant::now());
        if let Some((wanted, _)) = &self.work {
            let _ = wanted.send(Wanted::Set(level.round() as u32));
        }
    }

    /// Moves the line to where it should be.
    fn arrive(&mut self) {
        self.shown = self.level.unwrap_or_default();
    }

    fn glide(&mut self, seconds: f32) -> bool {
        let Some(level) = self.level.filter(|level| *level != self.shown) else {
            return false;
        };
        // Go a part of the way that's left, so that it slows down as it arrives.
        self.shown += (level - self.shown) * (1.0 - (-GLIDE_PULL * seconds).exp());
        if (level - self.shown).abs() < CLOSE_ENOUGH {
            self.arrive();
        }
        true
    }

    /// Takes in some news. Gives back a message if you have to sign in again.
    fn hear(&mut self, news: News) -> Option<String> {
        match news {
            News::NoAnswer => {
                self.level = None;
                self.arrive();
            }
            News::Is(now) => {
                // If you changed it while we were asking, this is out of date.
                let is_old = (self.changed).is_some_and(|when| when.elapsed() < SETTLE_TIME);
                if !is_old {
                    self.level = now.map(|now| now as f32);
                    self.arrive();
                }
            }
            News::Refused { tried, now } => {
                // Only if you haven't moved it somewhere else since.
                if self
                    .level
                    .is_some_and(|level| level.round() as u32 == tried)
                {
                    self.level = now.map(|now| now as f32);
                    self.arrive();
                }
            }
            News::Ended(message) => return Some(message),
        }
        None
    }
}

/// What the thread does until the app has no more use for it.
fn work(inbox: &Receiver<Wanted>, tell: impl Fn(News)) {
    let mut speaker: Option<Speaker> = None;
    while let Ok(first) = inbox.recv() {
        // While we were busy, more may have come in. Only the newest one counts.
        let Some(level) = newest(once(first).chain(inbox.try_iter())) else {
            match find() {
                Ok(found) => {
                    tell(News::Is(found.as_ref().map(|speaker| speaker.volume)));
                    speaker = found;
                }
                // Nobody asked for this, so go without instead of complaining.
                Err(_) => tell(News::NoAnswer),
            }
            continue;
        };
        let now = speaker.as_ref().map(|speaker| speaker.volume);
        match change(&mut speaker, level) {
            Ok(Change::Done) => thread::sleep(SEND_EVERY),
            Ok(Change::NotAllowed) => tell(News::Refused {
                tried: level,
                now: None,
            }),
            Err(error) if error.code() == account::ENDED => tell(News::Ended(error.message())),
            Ok(Change::NotReady) | Err(_) => {
                tell(News::Refused { tried: level, now });
                thread::sleep(REST);
            }
        }
    }
}

/// The last volume in here, or `None` if we only have to read it.
fn newest(wanted: impl Iterator<Item = Wanted>) -> Option<u32> {
    let levels = wanted.filter_map(|wanted| match wanted {
        Wanted::Set(level) => Some(level),
        Wanted::Read => None,
    });
    levels.last()
}

/// Looks for Spotify on this PC. It can take a moment to show up.
fn find() -> Result<Option<Speaker>> {
    for _ in 1..TRIES {
        if let Some(speaker) = account::find_speaker()? {
            return Ok(Some(speaker));
        }
        thread::sleep(TRY_AGAIN_AFTER);
    }
    account::find_speaker()
}

fn change(speaker: &mut Option<Speaker>, level: u32) -> Result<Change> {
    let mut answer = Change::NotReady;
    if let Some(speaker) = speaker {
        answer = account::set_volume(&speaker.id, level)?;
    }
    if answer == Change::NotReady {
        // Spotify gets a new number each time it starts, so ours may be an old one.
        *speaker = account::find_speaker()?;
        if let Some(speaker) = speaker {
            answer = account::set_volume(&speaker.id, level)?;
        }
    }
    if answer == Change::Done
        && let Some(speaker) = speaker
    {
        speaker.volume = level;
    }
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A volume with a thread that never answers, so that we can see what it's told.
    fn at(level: f32) -> (Volume, Receiver<Wanted>) {
        let (wanted, inbox) = mpsc::channel();
        let (_, news) = mpsc::channel();
        let volume = Volume {
            level: Some(level),
            work: Some((wanted, news)),
            ..Volume::default()
        };
        (volume, inbox)
    }

    #[test]
    fn only_the_newest_change_is_sent() {
        let (mut volume, inbox) = at(50.0);
        for level in [55.0, 60.0, 130.0] {
            volume.set(level);
        }
        assert_eq!(volume.level, Some(100.0));
        assert_eq!(newest(inbox.try_iter()), Some(100));
        volume.set(99.8); // still 100 to Spotify
        assert_eq!(newest(inbox.try_iter()), None);
    }

    #[test]
    fn glides_there_without_going_past() {
        let (mut volume, _inbox) = at(50.0);
        volume.arrive();
        assert!(!volume.glide(0.003));
        volume.set(55.0);
        let mut steps = 0;
        while volume.glide(0.003) {
            assert!(volume.shown > 50.0 && volume.shown <= 55.0);
            steps += 1;
        }
        assert_eq!(volume.shown, 55.0);
        assert!((30..70).contains(&steps)); // about 0.1 to 0.2 seconds
    }

    #[test]
    fn old_news_does_not_undo_a_change() {
        let (mut volume, _inbox) = at(50.0);
        volume.set(70.0);
        volume.hear(News::Is(Some(50)));
        let now = Some(50);
        volume.hear(News::Refused { tried: 60, now });
        assert_eq!(volume.level, Some(70.0));
        volume.hear(News::Refused { tried: 70, now });
        assert_eq!(volume.level, Some(50.0));
    }

    #[test]
    fn stays_hidden_without_a_volume() {
        let mut volume = Volume::default();
        volume.set(40.0);
        assert_eq!(volume.level, None);
        volume.hear(News::Is(Some(40)));
        assert_eq!(volume.level, Some(40.0));
        volume.hear(News::Is(None));
        assert_eq!(volume.level, None);
    }
}
