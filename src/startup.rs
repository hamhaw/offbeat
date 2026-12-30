// The "Start with Windows" setting.
//
// Windows keeps a list of apps to open when you sign in. It's stored in the
// registry, which is Windows' own settings store. Each entry has a name and the
// location of a program. This list is only for your account, so changing it
// doesn't need admin rights.
//
// Task Manager can also switch these apps off. It leaves them on the list, and
// keeps its on/off switches in a second list.

use std::path::Path;

use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW,
    RegSetKeyValueW,
};
use windows::core::{HSTRING, PCWSTR, Result, w};

const LIST: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const SWITCHES: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");
const NAME: PCWSTR = w!("Offbeat");

/// Checks whether Windows will really open us when you sign in.
pub fn is_on() -> bool {
    is_listed() && !is_switched_off()
}

fn is_listed() -> bool {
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

/// Checks whether we've been switched off in Task Manager.
fn is_switched_off() -> bool {
    // The switch is stored as 12 bytes. If the first one is odd, it's off.
    let mut switch = [0u8; 12];
    let mut size = switch.len() as u32;
    unsafe {
        let found = RegGetValueW(
            HKEY_CURRENT_USER,
            SWITCHES,
            NAME,
            RRF_RT_REG_BINARY,
            None,
            Some(switch.as_mut_ptr().cast()),
            Some(&mut size),
        );
        // There's no switch at all until Task Manager has been used on us.
        found.is_ok() && switch[0] % 2 == 1
    }
}

/// Adds this program to the list, and undoes Task Manager's switch if it's off.
pub fn turn_on() -> Result<()> {
    if is_switched_off() {
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, SWITCHES, NAME).ok()? };
    }
    list_this_program()
}

/// If the list opens a copy of Offbeat that's gone, makes it open this one. That
/// happens when you choose another folder while updating.
pub fn follow_move() -> Result<()> {
    let listed = listed_program();
    if listed.is_empty() || Path::new(listed.trim_matches('"')).exists() {
        return Ok(());
    }
    list_this_program()
}

fn list_this_program() -> Result<()> {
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

/// Takes us off the list when we're being uninstalled. If the list opens a copy
/// of Offbeat in another folder, that one isn't being removed, so leave it.
pub fn tidy_up() -> Result<()> {
    let program = std::env::current_exe()?;
    if is_same_program(&listed_program(), &program.to_string_lossy()) {
        turn_off()?;
    }
    Ok(())
}

/// The program that the list opens, or empty text if we're not on it.
fn listed_program() -> String {
    let mut text = [0u16; 1024];
    let mut size = size_of_val(&text) as u32;
    unsafe {
        let found = RegGetValueW(
            HKEY_CURRENT_USER,
            LIST,
            NAME,
            RRF_RT_REG_SZ,
            None,
            Some(text.as_mut_ptr().cast()),
            Some(&mut size),
        );
        if found.is_err() {
            return String::new();
        }
    }
    // Windows marks the end of the text with a 0.
    let end = text.iter().position(|letter| *letter == 0).unwrap_or(0);
    String::from_utf16_lossy(&text[..end])
}

/// Compares an entry on the list with a program. The entry has quotes around
/// it, and Windows treats big and small letters in file names as the same.
fn is_same_program(entry: &str, program: &str) -> bool {
    entry.trim_matches('"').to_lowercase() == program.to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_matches_the_same_program() {
        let program = r"C:\Apps\Offbeat\offbeat.exe";
        assert!(is_same_program(
            "\"C:\\apps\\Offbeat\\offbeat.exe\"",
            program
        ));
        assert!(!is_same_program("\"C:\\Other\\offbeat.exe\"", program));
        assert!(!is_same_program("", program));
    }
}
