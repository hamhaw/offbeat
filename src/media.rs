// Everything that talks to Spotify through Windows.
//
// Windows keeps a list of "media sessions": one for each app that is playing
// something (Spotify, a browser, and so on). We find Spotify's and use it.
//
// `pub` means other files can use it. Anything without it is private to this file.

use std::sync::mpsc;
use std::time::Duration;

use windows::Foundation::{
    AsyncOperationCompletedHandler, DateTime, IAsyncOperation, TimeSpan, TypedEventHandler,
};
use windows::Media::Control::GlobalSystemMediaTransportControlsSessionMediaProperties as SongDetails;
pub use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as SessionManager,
};
use windows::Media::Control::{
    // These Windows names are very long, so we give them shorter ones.
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
};
use windows::Media::MediaPlaybackAutoRepeatMode as RepeatMode;
use windows::Storage::Streams::DataReader;
use windows::Win32::Foundation::ERROR_TIMEOUT;
use windows::core::{Error, Result, RuntimeType};

/// The longest we'll wait for an answer from Windows or Spotify.
const TIME_LIMIT: Duration = Duration::from_secs(2);

/// The details we care about for one song.
#[derive(Clone, PartialEq)] // lets us copy songs, and compare them with ==
pub struct NowPlaying {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub is_playing: bool,
    pub shuffle: bool,
    pub repeat: Repeat,
    /// The cover, as the bytes of an image file. Empty if there isn't one.
    pub cover: Vec<u8>,
}

/// What Spotify does when it gets to the end.
#[derive(Clone, Copy, PartialEq)]
pub enum Repeat {
    Off,
    /// Starts the playlist or album again.
    All,
    /// Plays the same song again.
    One,
}

/// How far through the song we were, the last time Spotify told us.
#[derive(Clone, Copy, PartialEq)]
pub struct Progress {
    pub position: TimeSpan,
    length: TimeSpan,
    updated: DateTime,
}

/// How much of the song has played by now.
pub struct Played {
    /// From 0 to 1.
    pub share: f32,
    pub seconds: i64,
    /// How long the whole song is, in seconds.
    pub length: i64,
}

impl Progress {
    /// The same song, but as if we'd just jumped to this `share` of it.
    pub fn jump(&self, share: f32) -> Progress {
        let ticks = self.length.ticks() as f64 * share as f64;
        Progress {
            position: TimeSpan::from_ticks(ticks as i64),
            updated: DateTime::now(),
            ..*self // the rest stays the same
        }
    }

    /// Works out how far through the song we are right now.
    ///
    /// Spotify only tells us every few seconds, so while it's playing we add on
    /// the time that has passed since then.
    pub fn now(&self, is_playing: bool) -> Played {
        let mut position = self.position;
        if is_playing {
            position += DateTime::now() - self.updated;
        }
        let position = position.clamp(TimeSpan::from_ticks(0), self.length);
        Played {
            share: position.ticks() as f32 / self.length.ticks() as f32,
            seconds: position.whole_seconds(),
            length: self.length.whole_seconds(),
        }
    }
}

/// Everything we can ask Spotify to do.
#[derive(Clone, Copy)]
pub enum Action {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    Repeat,
    Shuffle,
    /// Go to this point in the song.
    JumpTo(TimeSpan),
}

/// Prints the current song.
pub fn show_now_playing() -> Result<()> {
    match get_now_playing()? {
        Some(song) => println!("{}", describe(&song)),
        None => println!("Spotify isn't open, or hasn't played anything yet."),
    }
    Ok(())
}

/// Turns a song into one line of text.
fn describe(song: &NowPlaying) -> String {
    let status = if song.is_playing { "Playing" } else { "Paused" };
    format!(
        "{status}: {} by {} from {}",
        song.title, song.artist, song.album
    )
}

/// Stays open and prints each new song. Press Ctrl+C to stop it.
pub fn watch() -> Result<()> {
    let Some(session) = find_spotify()? else {
        println!("Spotify isn't open, or hasn't played anything yet.");
        return Ok(());
    };

    // A channel works like a letterbox: `sender` posts a note into it, and
    // `receiver` waits for one to arrive.
    let (sender, receiver) = mpsc::channel();

    // Ask Windows to post a note whenever something changes. Sending only fails
    // if we've stopped listening, so ignore that.
    on_song_change(&session, move || {
        let _ = sender.send(());
    })?;

    let mut last_line = String::new();
    loop {
        if let Some(song) = get_now_playing()? {
            let line = describe(&song);
            // Windows can tell us about the same song twice, so skip repeats.
            if line != last_line {
                println!("{line}");
                last_line = line;
            }
        }

        // Sleep here, using no CPU, until the next note arrives.
        if receiver.recv().is_err() {
            return Ok(());
        }
    }
}

/// Runs `notify` whenever the song changes, or it's paused or played.
///
/// This only works for as long as `session` is kept, so hold on to it.
pub fn on_song_change<F>(session: &Session, notify: F) -> Result<()>
where
    F: Fn() + Clone + Send + Sync + 'static,
{
    let song_notify = notify.clone();
    session.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
        song_notify();
        Ok(())
    }))?;

    session.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
        notify();
        Ok(())
    }))?;
    Ok(())
}

/// Runs `notify` whenever Spotify tells Windows how far through the song it is.
pub fn on_progress_change<F>(session: &Session, notify: F) -> Result<()>
where
    F: Fn() + Send + Sync + 'static,
{
    session.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| {
        notify();
        Ok(())
    }))?;
    Ok(())
}

/// Reads how far through the song we are, or `None` if Spotify hasn't said.
pub fn get_progress(session: &Session) -> Result<Option<Progress>> {
    let timeline = session.GetTimelineProperties()?;
    let progress = Progress {
        position: timeline.Position()?,
        length: timeline.EndTime()?,
        updated: timeline.LastUpdatedTime()?,
    };
    Ok(progress.length.is_positive().then_some(progress))
}

/// Runs `notify` whenever an app starts or stops showing media, which is how we
/// find out that Spotify was opened or closed. Hold on to the result, as above.
pub fn on_apps_change<F>(notify: F) -> Result<SessionManager>
where
    F: Fn() + Send + Sync + 'static,
{
    let manager = wait(SessionManager::RequestAsync()?)?;
    manager.SessionsChanged(&TypedEventHandler::new(move |_, _| {
        notify();
        Ok(())
    }))?;
    Ok(manager)
}

/// Sends one action to Spotify and prints what happened.
pub fn send(action: Action) -> Result<()> {
    let Some(session) = find_spotify()? else {
        println!("Spotify isn't open, or hasn't played anything yet.");
        return Ok(());
    };

    // The only parts that differ: which Windows call to make, and what to print.
    let (request, message) = match action {
        Action::Play => (session.TryPlayAsync()?, "Playing."),
        Action::Pause => (session.TryPauseAsync()?, "Paused."),
        Action::Toggle => (
            session.TryTogglePlayPauseAsync()?,
            "Switched between play and pause.",
        ),
        Action::Next => (session.TrySkipNextAsync()?, "Skipping to next song."),
        Action::Previous => (session.TrySkipPreviousAsync()?, "Going back."),
        Action::JumpTo(position) => (
            session.TryChangePlaybackPositionAsync(position.ticks())?,
            "Jumping to another part of the song.",
        ),
        Action::Repeat => {
            // Repeat has three modes, so read the current one and pick the next.
            let current = session.GetPlaybackInfo()?.AutoRepeatMode()?.Value()?;
            let (new_mode, message) = match current {
                RepeatMode::None => (RepeatMode::List, "Repeating the whole playlist."),
                RepeatMode::List => (RepeatMode::Track, "Repeating this song."),
                _ => (RepeatMode::None, "Repeat is off."),
            };
            (session.TryChangeAutoRepeatModeAsync(new_mode)?, message)
        }
        Action::Shuffle => {
            let is_on = session.GetPlaybackInfo()?.IsShuffleActive()?.Value()?;
            let turn_on = !is_on;
            let message = if turn_on {
                "Shuffle is on"
            } else {
                "Shuffle is off"
            };
            (session.TryChangeShuffleActiveAsync(turn_on)?, message)
        }
    };

    // Windows passes our request to Spotify and tells us if it was accepted.
    let accepted = wait(request)?;
    if accepted {
        println!("{message}");
    } else {
        println!("Spotify didn't accept that.");
    }
    Ok(())
}

/// Waits for Windows to answer a request, but gives up after `TIME_LIMIT`.
///
/// Some answers never come. For example, Spotify can move to another song while
/// we're still reading the last one's cover.
///
/// `T` stands for whatever kind of answer the request gives.
fn wait<T: RuntimeType + 'static>(request: IAsyncOperation<T>) -> Result<T> {
    // The same letterbox idea as in `watch`: Windows posts a note when it's done.
    let (sender, receiver) = mpsc::channel();
    request.SetCompleted(&AsyncOperationCompletedHandler::new(move |_, _| {
        let _ = sender.send(());
        Ok(())
    }))?;

    if receiver.recv_timeout(TIME_LIMIT).is_err() {
        return Err(Error::new(
            ERROR_TIMEOUT.to_hresult(),
            "Spotify took too long to answer",
        ));
    }
    request.GetResults()
}

/// Reads the current song from Spotify, or `None` if Spotify wasn't found.
pub fn get_now_playing() -> Result<Option<NowPlaying>> {
    // If Spotify wasn't found, there is no song to read, so stop here.
    let Some(session) = find_spotify()? else {
        return Ok(None);
    };

    let details = wait(session.TryGetMediaPropertiesAsync()?)?;
    let playback = session.GetPlaybackInfo()?;
    // Spotify doesn't always say, for example during an ad. Treat that as off.
    let shuffle = playback.IsShuffleActive().and_then(|answer| answer.Value());
    let repeat = playback.AutoRepeatMode().and_then(|answer| answer.Value());

    Ok(Some(NowPlaying {
        title: details.Title()?.to_string_lossy(),
        artist: details.Artist()?.to_string_lossy(),
        album: details.AlbumTitle()?.to_string_lossy(),
        is_playing: playback.PlaybackStatus()? == PlaybackStatus::Playing,
        shuffle: shuffle.unwrap_or(false),
        repeat: match repeat {
            Ok(RepeatMode::List) => Repeat::All,
            Ok(RepeatMode::Track) => Repeat::One,
            _ => Repeat::Off,
        },
        // A missing cover isn't worth stopping for, so use an empty one.
        cover: read_cover(&details).unwrap_or_default(),
    }))
}

/// Reads the album cover. `u8` is one byte, so `Vec<u8>` is a list of bytes.
fn read_cover(details: &SongDetails) -> Result<Vec<u8>> {
    let file = wait(details.Thumbnail()?.OpenReadAsync()?)?;
    let size = file.Size()? as u32;
    let reader = DataReader::CreateDataReader(&file)?;
    wait(reader.LoadAsync(size)?)?;

    let mut bytes = vec![0; size as usize];
    reader.ReadBytes(&mut bytes)?;
    Ok(bytes)
}

/// Looks through the apps playing media and returns Spotify's session.
///
/// - `Ok(Some(session))`: Spotify was found
/// - `Ok(None)`: nothing went wrong, but Spotify wasn't in the list
/// - `Err(error)`: Windows reported a problem
pub fn find_spotify() -> Result<Option<Session>> {
    // `?` means: if this failed, stop here and return the error.
    let manager = wait(SessionManager::RequestAsync()?)?;

    for session in manager.GetSessions()? {
        // Windows stores text differently from Rust. `to_string_lossy` converts it,
        // swapping any character it can't convert for a placeholder.
        let app_name = session.SourceAppUserModelId()?.to_string_lossy();

        if app_name.to_lowercase().contains("spotify") {
            return Ok(Some(session));
        }
    }

    // We checked every app and none of them was Spotify.
    Ok(None)
}

// Only built when you run `cargo test`, so it isn't part of the app.
#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// The bar once froze because it waited forever for an answer.
    #[test]
    fn gives_up_on_an_answer_that_never_comes() {
        let start = Instant::now();
        let stuck = IAsyncOperation::<bool>::spawn(|| {
            std::thread::sleep(TIME_LIMIT * 5);
            Ok(true)
        });
        assert!(wait(stuck).is_err());
        assert!(start.elapsed() < TIME_LIMIT * 2);
    }

    #[test]
    fn returns_an_answer_that_does_come() {
        let quick = IAsyncOperation::<bool>::spawn(|| Ok(true));
        assert_eq!(wait(quick), Ok(true));
    }
}
