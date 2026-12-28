// Everything that talks to Spotify through Windows.
//
// Windows keeps a list of "media sessions": one for each app that is playing
// something (Spotify, a browser, and so on). We find Spotify's and use it.
//
// `pub` means other files can use it. Anything without it is private to this file.

use std::sync::mpsc;

use windows::Foundation::TypedEventHandler;
pub use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as SessionManager,
};
use windows::Media::Control::{
    // These Windows names are very long, so we give them shorter ones.
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
};
use windows::Media::MediaPlaybackAutoRepeatMode as RepeatMode;
use windows::core::Result;

/// The details we care about for one song.
#[derive(PartialEq)] // lets us compare two songs with ==
pub struct NowPlaying {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub is_playing: bool,
}

/// Everything we can ask Spotify to do.
pub enum Action {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    Repeat,
    Shuffle,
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

/// Runs `notify` whenever an app starts or stops showing media, which is how we
/// find out that Spotify was opened or closed. Hold on to the result, as above.
pub fn on_apps_change<F>(notify: F) -> Result<SessionManager>
where
    F: Fn() + Send + Sync + 'static,
{
    let manager = SessionManager::RequestAsync()?.join()?;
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
    let accepted = request.join()?;
    if accepted {
        println!("{message}");
    } else {
        println!("Spotify didn't accept that.");
    }
    Ok(())
}

/// Reads the current song from Spotify, or `None` if Spotify wasn't found.
pub fn get_now_playing() -> Result<Option<NowPlaying>> {
    // If Spotify wasn't found, there is no song to read, so stop here.
    let Some(session) = find_spotify()? else {
        return Ok(None);
    };

    let details = session.TryGetMediaPropertiesAsync()?.join()?;
    let playback = session.GetPlaybackInfo()?.PlaybackStatus()?;

    Ok(Some(NowPlaying {
        title: details.Title()?.to_string_lossy(),
        artist: details.Artist()?.to_string_lossy(),
        album: details.AlbumTitle()?.to_string_lossy(),
        is_playing: playback == PlaybackStatus::Playing,
    }))
}

/// Looks through the apps playing media and returns Spotify's session.
///
/// - `Ok(Some(session))`: Spotify was found
/// - `Ok(None)`: nothing went wrong, but Spotify wasn't in the list
/// - `Err(error)`: Windows reported a problem
pub fn find_spotify() -> Result<Option<Session>> {
    // `join` waits for Windows to answer.
    // `?` means: if this failed, stop here and return the error.
    let manager = SessionManager::RequestAsync()?.join()?;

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
