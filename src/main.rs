// Prints the song Spotify is playing right now, then exits.
//
// Windows keeps a list of "media sessions": one for each app that is playing
// something (Spotify, a browser, and so on). We find Spotify's and read it.

use windows::Media::Control::{
    // This Windows name is very long, so we give it a shorter one.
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
    // There are three possible outcomes, and `match` makes us handle each one.
    match get_now_playing() {
        Ok(Some(song)) => {
            let status = if song.is_playing { "Playing" } else { "Paused" };
            println!("{status}: {} by {} from {}", song.title, song.artist, song.album);
        }
        Ok(None) => println!("Spotify isn't open, or hasn't played anything yet."),
        Err(error) => eprintln!("Windows returned an error: {error}"),
    }
}

/// Asks Windows what Spotify is playing.
///
/// - `Ok(Some(song))`: Spotify was found
/// - `Ok(None)`: nothing went wrong, but Spotify wasn't in the list
/// - `Err(error)`: Windows reported a problem
fn get_now_playing() -> Result<Option<NowPlaying>> {
    // `join` waits for Windows to answer.
    // `?` means: if this failed, stop here and return the error.
    let manager = SessionManager::RequestAsync()?.join()?;

    for session in manager.GetSessions()? {
        // Windows stores text differently from Rust. `to_string_lossy` converts it,
        // swapping any character it can't convert for a placeholder.
        let app_name = session.SourceAppUserModelId()?.to_string_lossy();

        // Skip every app that isn't Spotify.
        if !app_name.to_lowercase().contains("spotify") {
            continue;
        }

        let details = session.TryGetMediaPropertiesAsync()?.join()?;
        let status = session.GetPlaybackInfo()?.PlaybackStatus()?;

        return Ok(Some(NowPlaying {
            title: details.Title()?.to_string_lossy(),
            artist: details.Artist()?.to_string_lossy(),
            album: details.AlbumTitle()?.to_string_lossy(),
            is_playing: status == PlaybackStatus::Playing,
        }));
    }

    // We checked every app and none of them was Spotify.
    Ok(None)
}
