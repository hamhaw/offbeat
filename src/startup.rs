// The "Start with Windows" setting.
//
// Windows keeps a list of apps to open when you sign in. It's stored in the
// registry, which is Windows' own settings store. Each entry has a name and the
// location of a program. This list is only for your account, so changing it
// doesn't need admin rights.
//
// Task Manager can also switch these apps off. It leaves them on the list, and
// keeps its on/off switches in a second list.

use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW,
    RegSetKeyValueW,
};
use windows::core::{HSTRING, PCWSTR, Result, w};

const LIST: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const SWITCHES: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");
const NAME: PCWSTR = w!("Spotify dash");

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
    let program = std::env::current_exe()?;
    // The quotes are needed in case a folder name has a space in it.
    let entry = HSTRING::from(format!("\"{}\"", program.display()));
    // Windows wants the size in bytes. Each letter takes 2, and there's one
    // extra at the end that marks where the text stops.
    let size = (entry.len() + 1) * 2;
    unsafe {
        if is_switched_off() {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, SWITCHES, NAME).ok()?;
        }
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
