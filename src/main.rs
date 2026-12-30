// A small remote control for the Spotify app.
//
//   cargo run              opens the bar (quit from its icon by the clock)
//   cargo run -- song      prints the current song
//   cargo run -- pause     pauses it
//   cargo run -- watch     stays open and prints each new song
//
// The other commands are play, toggle, next, previous, repeat and shuffle.
//
// This file reads the command. The other files are:
//
//   What stays open
//   app.rs              keeps the app running: the icon by the clock and its menu
//   window.rs           the bar on the taskbar
//   panel.rs            the panel that opens above it
//   glass.rs            the blur behind the panel, for the Acrylic theme
//
//   Drawing
//   paint.rs            draws the bar
//   panel_paint.rs      draws the panel
//   playlists_paint.rs  draws your playlists, in the panel
//   setup_paint.rs      draws the steps for connecting to Spotify, in the panel
//   buttons.rs          the buttons on both the bar and the panel
//   wave.rs             the moving bars on the playlist that's playing
//   canvas.rs           the drawing tools they all share
//   colors.rs           the colours, and the themes
//   pixels.rs           changes a picture pixel by pixel
//   cover.rs            gets the album cover ready to draw
//
//   Spotify
//   media.rs            controls Spotify and reads the current song
//   source.rs           which album and playlist the song comes from
//   volume.rs           Spotify's own volume
//   playlists.rs        your playlists, and playing one
//   folders.rs          your own folders, and saving them
//   account.rs          signs in to your Spotify account, for playlists
//   setup.rs            the steps for connecting to it
//   spotify_app.rs      finds and opens the Spotify app
//
//   Everything else
//   worker.rs           waits for Spotify, so the bar doesn't have to
//   text_box.rs         what you type, with a cursor and a selection
//   clipboard.rs        copies and pastes text
//   settings.rs         small choices we remember
//   startup.rs          the "Start with Windows" setting
//   update.rs           finds and installs new versions

// Makes this a desktop app, so Windows doesn't open a terminal window for it.
#![windows_subsystem = "windows"]

// Tells Rust to include our other files.
mod account;
mod app;
mod buttons;
mod canvas;
mod clipboard;
mod colors;
mod cover;
mod folders;
mod glass;
mod media;
mod paint;
mod panel;
mod panel_paint;
mod pixels;
mod playlists;
mod playlists_paint;
mod settings;
mod setup;
mod setup_paint;
mod source;
mod spotify_app;
mod startup;
mod text_box;
mod update;
mod volume;
mod wave;
mod window;
mod worker;

use media::{Action, send, show_now_playing, watch};
use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};

fn main() {
    // Desktop apps can't print. If we were started from a terminal, borrow it.
    // This fails when there isn't one, and then there's nowhere to print anyway.
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };

    // The word typed after `cargo run --`, or empty text if there wasn't one.
    let command = std::env::args().nth(1).unwrap_or_default();

    let result = match command.as_str() {
        "" | "bar" | update::FAILED => app::run(),
        "song" => show_now_playing(),
        "watch" => watch(),
        "play" => send(Action::Play),
        "pause" => send(Action::Pause),
        "toggle" => send(Action::Toggle),
        "next" => send(Action::Next),
        "previous" => send(Action::Previous),
        "repeat" => send(Action::Repeat),
        "shuffle" => send(Action::Shuffle),
        // We run this one ourselves, while Offbeat is being replaced.
        update::INSTALL => update::help(),
        // The installer runs this one just before it removes the app.
        "tidy-up" => startup::tidy_up(),
        // `_` matches anything not listed above.
        _ => {
            println!("I don't know the command: {command}");
            Ok(())
        }
    };

    // Every command can fail, so we handle errors once, here.
    app::report(result);
}
