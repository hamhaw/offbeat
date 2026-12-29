// Copies text to the clipboard, and reads it back. The app only does either one
// when you click a button or press Ctrl+C, X or V for it.

use std::thread;
use std::time::Duration;

use windows::Win32::Foundation::{E_FAIL, HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::core::{Error, Result};

const TRIES: u32 = 10;
const TRY_AGAIN: Duration = Duration::from_millis(20);

/// We never need more than this many letters.
const LONGEST: usize = 200;

pub fn copy(text: &str) -> Result<()> {
    // Windows wants text as 16-bit numbers, ending with a zero.
    let letters: Vec<u16> = text.encode_utf16().chain([0]).collect();
    with_clipboard(|| unsafe {
        EmptyClipboard()?;
        let memory = GlobalAlloc(GMEM_MOVEABLE, letters.len() * size_of::<u16>())?;
        let space = GlobalLock(memory).cast::<u16>();
        if space.is_null() {
            return Err(Error::from_thread());
        }
        space.copy_from_nonoverlapping(letters.as_ptr(), letters.len());
        let _ = GlobalUnlock(memory);
        // The memory belongs to the clipboard from here on.
        SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(memory.0)))?;
        Ok(())
    })
}

pub fn paste() -> Result<String> {
    with_clipboard(|| unsafe {
        let Ok(found) = GetClipboardData(CF_UNICODETEXT.0 as u32) else {
            return Err(Error::new(
                E_FAIL,
                "There's no text to paste. Copy some first.",
            ));
        };
        let memory = HGLOBAL(found.0);
        let space = GlobalLock(memory).cast::<u16>();
        if space.is_null() {
            return Err(Error::from_thread());
        }
        let length = (GlobalSize(memory) / size_of::<u16>()).min(LONGEST);
        let letters = std::slice::from_raw_parts(space, length);
        // The text stops at the first zero.
        let text = letters.split(|letter| *letter == 0).next();
        let text = String::from_utf16_lossy(text.unwrap_or_default());
        let _ = GlobalUnlock(memory);
        Ok(text)
    })
}

/// Opens the clipboard, does `action`, and always closes it again. Only one app
/// can have it open at a time, so this tries a few times.
fn with_clipboard<T>(action: impl FnOnce() -> Result<T>) -> Result<T> {
    let mut tries = 1;
    while let Err(error) = unsafe { OpenClipboard(None) } {
        if tries == TRIES {
            return Err(error);
        }
        tries += 1;
        thread::sleep(TRY_AGAIN);
    }
    let result = action();
    let _ = unsafe { CloseClipboard() };
    result
}
