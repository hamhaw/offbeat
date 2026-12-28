// A small remote control for the Spotify app.
//
//   cargo run              shows the current song
//   cargo run -- pause     pauses it
//   cargo run -- watch     stays open and prints each new song
//
// The other commands are play, toggle, next, previous, repeat and shuffle.
//
// This file reads the command. The code that talks to Spotify is in media.rs.

// Tells Rust to include the file media.rs.
mod media;

use media::{Action, send, show_now_playing, watch};

fn main() {
    // The word typed after `cargo run --`, or empty text if there wasn't one.
    let command = std::env::args().nth(1).unwrap_or_default();

    let result = match command.as_str() {
        "" => show_now_playing(),
        "watch" => watch(),
        "play" => send(Action::Play),
        "pause" => send(Action::Pause),
        "toggle" => send(Action::Toggle),
        "next" => send(Action::Next),
        "previous" => send(Action::Previous),
        "repeat" => send(Action::Repeat),
        "shuffle" => send(Action::Shuffle),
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
