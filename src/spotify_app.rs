// Finds and opens the official Spotify app.

use std::path::Path;
use std::process::Command;

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Registry::{HKEY_CLASSES_ROOT, RRF_RT_REG_SZ, RegGetValueW};
use windows::core::{Error, Result, w};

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
    // Windows counts Spotify as part of whichever app started it, and Task Manager
    // then adds its memory to ours. So if it's closed, let Explorer start it.
    // Explorer gives some characters a meaning of its own, so only for simple links.
    let is_simple = |letter: char| letter.is_ascii_alphanumeric() || letter == ':';
    if link.chars().all(is_simple) && !is_running()? && is_installed() {
        let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let explorer = Path::new(&windows).join("explorer.exe");
        if Command::new(explorer).arg(link).spawn().is_ok() {
            return Ok(());
        }
    }
    open_link(link)
        .map_err(|error| Error::new(error.code(), "I couldn't open Spotify. Is it installed?"))
}

/// Whether Windows knows an app for links that start with "spotify:". Explorer
/// doesn't tell us when it can't open something.
fn is_installed() -> bool {
    let (links, mark) = (w!("spotify"), w!("URL Protocol"));
    let found = unsafe {
        RegGetValueW(
            HKEY_CLASSES_ROOT,
            links,
            mark,
            RRF_RT_REG_SZ,
            None,
            None,
            None,
        )
    };
    found.is_ok()
}
