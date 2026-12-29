// Finds and opens the official Spotify app.

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::core::{Error, Result};

use crate::account::open_link;

/// Whether Spotify is open, even if it's hidden or hasn't played anything.
pub fn is_running() -> Result<bool> {
    unsafe {
        // A list of every program that's running at this moment.
        let programs = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?;
        let mut program = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = false;
        let mut more = Process32FirstW(programs, &mut program).is_ok();
        while more && !found {
            // The name is followed by empty space, so stop at the first zero.
            let name = program.szExeFile.split(|letter| *letter == 0).next();
            let name = String::from_utf16_lossy(name.unwrap_or_default());
            found = name.eq_ignore_ascii_case("Spotify.exe");
            more = Process32NextW(programs, &mut program).is_ok();
        }
        CloseHandle(programs)?;
        Ok(found)
    }
}

/// Opens Spotify, or brings it to the front.
pub fn open() -> Result<()> {
    open_at("spotify:")
}

/// Opens Spotify at an album or playlist, by Spotify's own name for it. Windows
/// knows which app belongs to links that start with "spotify:".
pub fn open_at(uri: &str) -> Result<()> {
    // This came from the internet, so make sure it can't open anything else.
    let link = if uri.starts_with("spotify:") {
        uri
    } else {
        "spotify:"
    };
    open_link(link)
        .map_err(|error| Error::new(error.code(), "I couldn't open Spotify. Is it installed?"))
}
