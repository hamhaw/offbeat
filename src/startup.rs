// The "Start with Windows" setting.
//
// Windows keeps a list of apps to open when you sign in. It's stored in the
// registry, which is Windows' own settings store. Each entry has a name and the
// location of a program. This list is only for your account, so changing it
// doesn't need admin rights.

use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows::core::{HSTRING, PCWSTR, Result, w};

const LIST: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const NAME: PCWSTR = w!("Spotify dash");

/// Checks whether we're on the list.
pub fn is_on() -> bool {
    unsafe {
        let found = RegGetValueW(
            HKEY_CURRENT_USER,
            LIST,
            NAME,
            RRF_RT_REG_SZ,
            None,
            None,
            None,
        );
        found.is_ok()
    }
}

/// Adds this program to the list.
pub fn turn_on() -> Result<()> {
    let program = std::env::current_exe()?;
    // The quotes are needed in case a folder name has a space in it.
    let entry = HSTRING::from(format!("\"{}\"", program.display()));
    // Windows wants the size in bytes. Each letter takes 2, and there's one
    // extra at the end that marks where the text stops.
    let size = (entry.len() + 1) * 2;
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            LIST,
            NAME,
            REG_SZ.0,
            Some(entry.as_ptr().cast()),
            size as u32,
        )
        .ok()
    }
}

/// Takes us off the list.
pub fn turn_off() -> Result<()> {
    unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, LIST, NAME).ok() }
}
