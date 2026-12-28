// A small remote control for the Spotify app.
//
//   cargo run            shows the current song
//   cargo run -- pause   pauses it
//
// Windows keeps a list of "media sessions": one for each app that is playing
// something (Spotify, a browser, and so on). We find Spotify's and use it.

use windows::Media::Control::{
    // These Windows names are very long, so we give them shorter ones.
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as SessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
};
use windows::core::Result;

/// The details we care about for one song.
struct NowPlaying {
    title: String,
    artist: String,
    album: String,
    is_playing: bool,
}

fn main() {
    // The word typed after `cargo run --`, or empty text if there wasn't one.
    let command = std::env::args().nth(1).unwrap_or_default();

    let result = match command.as_str() {
        "" => show_now_playing(),
        "pause" => pause(),
        "play" => play(),
        "next" => next(),
        // `_` matches anything not listed above.
        _ => {
            println!("I don't know the command: {command}");
            Ok(())
        }
    };

    // Every command can fail, so we handle errors once, here.
    if let Err(error) = result {
        eprintln!("Windows returned an error: {error}");
    }
}

/// Prints the current song.
fn show_now_playing() -> Result<()> {
    match get_now_playing()? {
        Some(song) => {
            let status = if song.is_playing { "Playing" } else { "Paused" };
            println!(
                "{status}: {} by {} from {}",
                song.title, song.artist, song.album
            );
        }
        None => println!("Spotify isn't open, or hasn't played anything yet."),
    }
    Ok(())
}

/// Pauses Spotify.
fn pause() -> Result<()> {
    match find_spotify()? {
        Some(session) => {
            // Windows passes our request to Spotify and tells us if it was accepted.
            let accepted = session.TryPauseAsync()?.join()?;
            if accepted {
                println!("Paused.");
            } else {
                println!("Spotify didn't accept that.");
            }
        }
        None => println!("Spotify isn't open, or hasn't played anything yet."),
    }
    Ok(())
}
/// Plays Spotify.
fn play() -> Result<()> {
    match find_spotify()? {
        Some(session) => {
            // Windows passes our request to Spotify and tells us if it was accepted.
            let accepted = session.TryPlayAsync()?.join()?;
            if accepted {
                println!("Playing.");
            } else {
                println!("Spotify didn't accept that.");
            }
        }
        None => println!("Spotify isn't open, or hasn't played anything yet."),
    }
    Ok(())
}
/// Skips to the next song on Spotify.
fn next() -> Result<()> {
    match find_spotify()? {
        Some(session) => {
            // Windows passes our request to Spotify and tells us if it was accepted.
            let accepted = session.TrySkipNextAsync()?.join()?;
            if accepted {
                println!("Skipping to next song.");
            } else {
                println!("Spotify didn't accept that.");
            }
        }
        None => println!("Spotify isn't open, or hasn't played anything yet."),
    }
    Ok(())
}
/// Reads the current song from Spotify, or `None` if Spotify wasn't found.
fn get_now_playing() -> Result<Option<NowPlaying>> {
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
fn find_spotify() -> Result<Option<Session>> {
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
