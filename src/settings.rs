// Small choices that we remember after the app closes.
//
// They're kept in the registry, which is Windows' own settings store, in a
// folder of our own. Each one is a number: 1 for yes, or 0 for no.

use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_DWORD, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW, RegSetKeyValueW,
};
use windows::core::{PCWSTR, Result, w};

const FOLDER: PCWSTR = w!("Software\\Offbeat");
const REMEMBER_PLAYLISTS: PCWSTR = w!("RememberPlaylists");
const PLAYLISTS_OPEN: PCWSTR = w!("PlaylistsOpen");
const CHECK_FOR_UPDATES: PCWSTR = w!("CheckForUpdates");
const CLASSIC: PCWSTR = w!("Classic");
/// The installer writes this one.
const INSTALL_FOLDER: PCWSTR = w!("InstallFolder");

/// Windows keeps its own colour settings here.
const WINDOWS_COLORS: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");

/// Whether the panel should reopen with the playlists how you left them. This is
/// the one you can change, in the settings or the tray icon's menu.
pub fn remembers_playlists() -> bool {
    read(REMEMBER_PLAYLISTS, true)
}

pub fn set_remember_playlists(yes: bool) -> Result<()> {
    write(REMEMBER_PLAYLISTS, yes)
}

/// Whether the playlists were out the last time you used them.
pub fn were_playlists_open() -> bool {
    read(PLAYLISTS_OPEN, false)
}

pub fn save_playlists_open(yes: bool) -> Result<()> {
    write(PLAYLISTS_OPEN, yes)
}

/// Whether we look for new versions by ourselves.
pub fn checks_for_updates() -> bool {
    read(CHECK_FOR_UPDATES, true)
}

pub fn set_check_for_updates(yes: bool) -> Result<()> {
    write(CHECK_FOR_UPDATES, yes)
}

/// Whether you've picked the Classic theme, which is solid. Otherwise it's Acrylic,
/// which is see-through.
pub fn is_classic() -> bool {
    read(CLASSIC, false)
}

pub fn set_classic(yes: bool) -> Result<()> {
    write(CLASSIC, yes)
}

/// Whether Windows' own "Transparency effects" setting is on.
pub fn allows_transparency() -> bool {
    read_from(WINDOWS_COLORS, w!("EnableTransparency"), true)
}

/// Whether the taskbar is light instead of dark.
pub fn has_light_taskbar() -> bool {
    read_from(WINDOWS_COLORS, w!("SystemUsesLightTheme"), false)
}

/// Where the installer put Offbeat, or empty text if you never used it.
pub fn install_folder() -> String {
    let mut text = [0u16; 1024];
    let mut size = size_of_val(&text) as u32;
    let found = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            FOLDER,
            INSTALL_FOLDER,
            RRF_RT_REG_SZ,
            None,
            Some(text.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if found.is_err() {
        return String::new();
    }
    // Windows marks the end of the text with a 0.
    let end = text.iter().position(|letter| *letter == 0).unwrap_or(0);
    String::from_utf16_lossy(&text[..end])
}

/// Reads a choice, or gives back `usual` if you've never made it.
fn read(name: PCWSTR, usual: bool) -> bool {
    read_from(FOLDER, name, usual)
}

fn read_from(folder: PCWSTR, name: PCWSTR, usual: bool) -> bool {
    let mut number = 0u32;
    let mut size = size_of::<u32>() as u32;
    let found = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            folder,
            name,
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut number).cast()),
            Some(&mut size),
        )
    };
    if found.is_ok() { number != 0 } else { usual }
}

fn write(name: PCWSTR, yes: bool) -> Result<()> {
    let number = yes as u32;
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            FOLDER,
            name,
            REG_DWORD.0,
            Some((&raw const number).cast()),
            size_of::<u32>() as u32,
        )
        .ok()
    }
}
