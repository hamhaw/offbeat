// Keeps the app running: the small icon by the clock, its menu, and quitting.
//
// The bar is part of the taskbar, so it disappears if the taskbar restarts.
// That's why there's a second window here, which is never shown. It stays for as
// long as the app is open, and puts the bar and icon back when they're needed.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, FindWindowW, GetCursorPos,
    GetForegroundWindow, GetMessageW, KillTimer, LR_DEFAULTCOLOR, MF_CHECKED, MF_GRAYED, MF_POPUP,
    MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, PM_QS_INPUT, PM_REMOVE, PeekMessageW, PostMessageW,
    PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow, SetTimer,
    TPM_BOTTOMALIGN, TPM_RETURNCMD, TrackPopupMenu, TranslateMessage, WM_APP, WM_CLOSE, WM_DESTROY,
    WM_LBUTTONUP, WM_QUIT, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW,
    WS_POPUP,
};
use windows::core::{HSTRING, PCWSTR, Result, w};

use crate::account;
use crate::folders;
use crate::panel;
use crate::settings;
use crate::setup;
use crate::startup;
use crate::update;
use crate::window::{close_bar, open_bar, recolor_bar, repaint_bar};

/// Our own message for "the icon was clicked, so open the menu".
const MENU_WANTED: u32 = WM_APP + 2;
/// And for "there's something new about updates".
pub const UPDATE_NEWS: u32 = WM_APP + 3;
/// And for "Windows' colours or our theme may have changed".
const COLORS_CHANGED: u32 = WM_APP + 4;

/// How many pieces of mouse and keyboard news to handle in one go.
const MOST_INPUT: u32 = 100;
/// And how many timers. That's enough for everything that can move at once.
const MOST_TIMERS: usize = 4;

/// Our number for the timer that tries to open the bar again, and how long it
/// waits each time.
const BAR_TIMER: usize = 1;
const BAR_TIMER_MS: u32 = 250;

/// The app's name and version. The version comes from Cargo.toml.
const NAME_AND_VERSION: &str = concat!("Offbeat ", env!("CARGO_PKG_VERSION"));

const CLASS: PCWSTR = w!("OffbeatApp");
static ICON: &[u8] = include_bytes!("../assets/tray.png");

// Numbers we give the menu's choices, so we can tell which was picked.
const START_WITH_WINDOWS: usize = 1;
const QUIT: usize = 2;
const DISCONNECT: usize = 3;
const REMEMBER_PLAYLISTS: usize = 4;
const DISCONNECT_AND_DELETE: usize = 5;
const CLASSIC: usize = 6;

/// Runs the app until you choose Quit.
pub fn run() -> Result<()> {
    unsafe {
        // Only one copy at a time, or there'd be two bars on top of each other.
        if FindWindowW(CLASS, PCWSTR::null()).is_ok() {
            println!("Offbeat is already open.");
            return Ok(());
        }

        // Without this, Windows would stretch the bar and make it blurry.
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)?;

        let instance = GetModuleHandleW(PCWSTR::null())?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(handle_message),
            hInstance: instance,
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassW(&class);
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            CLASS,
            w!("Offbeat"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )?;
        show(window);
        report(startup::follow_move());
        update::start(window);

        // Sleep until Windows has a message for us, such as a click, then pass
        // it to `handle_message`. This ends when you choose Quit.
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            // Turns key presses into letters, whatever your keyboard layout is.
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    Ok(())
}

/// Switches between the Acrylic and Classic themes. The windows change as soon as
/// everything that's busy now is done.
pub fn switch_theme() -> Result<()> {
    settings::set_classic(!settings::is_classic())?;
    unsafe {
        let window = FindWindowW(CLASS, PCWSTR::null())?;
        PostMessageW(Some(window), COLORS_CHANGED, WPARAM(0), LPARAM(0))
    }
}

/// Quits, as soon as everything that's busy now is done.
pub fn quit() -> Result<()> {
    unsafe {
        let window = FindWindowW(CLASS, PCWSTR::null())?;
        // Windows answers this one for us, by destroying the window.
        PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0))
    }
}

/// Deals with any mouse and keyboard news that's waiting, and with timers that have
/// gone off.
///
/// Windows gives us the messages we send ourselves first. An animation sends one
/// for every frame, so without this, the mouse would have to wait until it ends.
/// So would everything that uses a timer, like a long title that's moving.
pub fn handle_waiting_input() {
    let mut message = MSG::default();
    // Don't let a very busy mouse hold up the animation either.
    for _ in 0..MOST_INPUT {
        unsafe {
            if !PeekMessageW(&mut message, None, 0, 0, PM_REMOVE | PM_QS_INPUT).as_bool() {
                break;
            }
            if message.message == WM_QUIT {
                PostQuitMessage(0); // leave it for the main loop
                return;
            }
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    for _ in 0..MOST_TIMERS {
        unsafe {
            // This asks for nothing but timers.
            if !PeekMessageW(&mut message, None, WM_TIMER, WM_TIMER, PM_REMOVE).as_bool() {
                return;
            }
            DispatchMessageW(&message);
        }
    }
}

/// Prints the error if something failed, then carries on.
pub fn report(result: Result<()>) {
    if let Err(error) = result {
        eprintln!("Something went wrong: {error}");
    }
}

/// Puts the icon and the bar on the taskbar. If the taskbar isn't ready yet, the
/// icon has to wait until Windows says that it is.
fn show(window: HWND) {
    report(add_icon(window));
    if let Err(error) = open_bar() {
        report(Err(error));
        // Windows lets nothing join the taskbar while the Start menu is open, and
        // that's often where we're opened from. So keep trying until it works.
        unsafe { SetTimer(Some(window), BAR_TIMER, BAR_TIMER_MS, None) };
    }
}

/// Describes our icon to Windows.
fn icon_details(window: HWND) -> NOTIFYICONDATAW {
    let mut details = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: MENU_WANTED,
        ..Default::default()
    };
    // The text shown when you hover over the icon.
    for (space, letter) in details.szTip.iter_mut().zip("Offbeat".encode_utf16()) {
        *space = letter;
    }
    details
}

fn add_icon(window: HWND) -> Result<()> {
    unsafe {
        let mut details = icon_details(window);
        // 0x00030000 is the version number Windows expects for icons.
        details.hIcon = CreateIconFromResourceEx(ICON, true, 0x00030000, 32, 32, LR_DEFAULTCOLOR)?;
        let added = Shell_NotifyIconW(NIM_ADD, &details).ok();
        // Windows keeps its own copy of the picture, so we can let go of ours.
        let _ = DestroyIcon(details.hIcon);
        added
    }
}

/// Opens the menu by the mouse, and does what you pick.
fn open_menu(window: HWND) -> Result<()> {
    unsafe {
        let mut mouse = POINT::default();
        GetCursorPos(&mut mouse)?;
        // A menu only closes when you click elsewhere if we have focus, so take
        // it now, and give it back afterwards.
        let last_used = GetForegroundWindow();
        let _ = SetForegroundWindow(window);

        let mut picked = show_menu(window, mouse)?;
        while matches!(picked, START_WITH_WINDOWS | REMEMBER_PLAYLISTS | CLASSIC) {
            report(if picked == CLASSIC {
                switch_theme()
            } else if picked == REMEMBER_PLAYLISTS {
                settings::set_remember_playlists(!settings::remembers_playlists())
            } else if startup::is_on() {
                startup::turn_off()
            } else {
                startup::turn_on()
            });
            // Windows closes a menu when you pick something, so open it again
            // to show that the tick has changed.
            picked = show_menu(window, mouse)?;
        }

        // If you clicked another app to close the menu, leave that one focused.
        if GetForegroundWindow() == window {
            let _ = SetForegroundWindow(last_used);
        }
        if picked == DISCONNECT || picked == DISCONNECT_AND_DELETE {
            report(setup::disconnect(picked == DISCONNECT_AND_DELETE));
        }
        if picked == QUIT {
            DestroyWindow(window)?;
        }
    }
    Ok(())
}

/// Shows the menu, and waits until you pick something. Gives back the number of
/// your choice, or 0 if you closed the menu.
fn show_menu(window: HWND, position: POINT) -> Result<usize> {
    unsafe {
        let tick = |is_on| if is_on { MF_CHECKED } else { MF_UNCHECKED };
        let menu = CreatePopupMenu()?;
        // Grey, as it's only there to read. Its number is 0, so it's never a choice.
        AppendMenuW(menu, MF_GRAYED, 0, &HSTRING::from(NAME_AND_VERSION))?;
        AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null())?;
        // Check every time, as it can also be changed in Task Manager.
        let starts = tick(startup::is_on());
        AppendMenuW(menu, starts, START_WITH_WINDOWS, w!("Start with Windows"))?;
        let remembers = tick(settings::remembers_playlists());
        let label = w!("Remember open playlists");
        AppendMenuW(menu, remembers, REMEMBER_PLAYLISTS, label)?;
        let is_classic = tick(settings::is_classic());
        AppendMenuW(menu, is_classic, CLASSIC, w!("Classic theme"))?;
        if account::saved_id().is_some() {
            let label = w!("Disconnect Spotify");
            if folders::are_saved() {
                // Your folders say which playlists you have, so you choose whether
                // they stay. This menu goes away together with the main one.
                let choice = CreatePopupMenu()?;
                AppendMenuW(menu, MF_POPUP, choice.0 as usize, label)?;
                AppendMenuW(choice, MF_STRING, DISCONNECT, w!("Keep my folders"))?;
                let delete = w!("Delete my folders too");
                AppendMenuW(choice, MF_STRING, DISCONNECT_AND_DELETE, delete)?;
            } else {
                AppendMenuW(menu, MF_STRING, DISCONNECT, label)?;
            }
        }
        AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null())?;
        AppendMenuW(menu, MF_STRING, QUIT, w!("Quit"))?;

        let flags = TPM_RETURNCMD | TPM_BOTTOMALIGN;
        let picked = TrackPopupMenu(menu, flags, position.x, position.y, None, window, None);
        let _ = DestroyMenu(menu);
        Ok(picked.0 as usize)
    }
}

/// Windows calls this each time something happens to the hidden window.
extern "system" fn handle_message(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match message {
            UPDATE_NEWS => {
                if update::receive() {
                    report(DestroyWindow(window)); // the same as Quit
                } else {
                    setup::redraw();
                    repaint_bar();
                }
                LRESULT(0)
            }
            // One of Windows' settings changed. The bar might be busy at this very
            // moment, so leave ourselves a message instead.
            WM_SETTINGCHANGE => {
                report(PostMessageW(
                    Some(window),
                    COLORS_CHANGED,
                    WPARAM(0),
                    LPARAM(0),
                ));
                LRESULT(0)
            }
            COLORS_CHANGED => {
                panel::update_theme();
                recolor_bar();
                LRESULT(0)
            }
            MENU_WANTED => {
                // The icon also tells us about mouse movement. We want clicks.
                let mouse_event = lparam.0 as u32;
                if mouse_event == WM_LBUTTONUP || mouse_event == WM_RBUTTONUP {
                    report(open_menu(window));
                }
                LRESULT(0)
            }
            WM_TIMER => {
                if open_bar().is_ok() {
                    let _ = KillTimer(Some(window), BAR_TIMER);
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                // Tidy up, then end the wait in `run`.
                close_bar();
                let _ = Shell_NotifyIconW(NIM_DELETE, &icon_details(window));
                PostQuitMessage(0);
                LRESULT(0)
            }
            // Windows sends this to every app when the taskbar has (re)started.
            _ if message == RegisterWindowMessageW(w!("TaskbarCreated")) => {
                close_bar();
                show(window);
                LRESULT(0)
            }
            // Let Windows deal with everything else in its usual way.
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::time::Duration;

    thread_local! {
        static TIMES: Cell<u32> = const { Cell::new(0) };
    }

    extern "system" fn went_off(_: HWND, _: u32, _: usize, _: u32) {
        TIMES.set(TIMES.get() + 1);
    }

    #[test]
    fn timers_go_off_during_an_animation() {
        unsafe {
            let timer = SetTimer(None, 0, 10, Some(went_off));
            for _ in 0..60 {
                // An animation always has its next message waiting already.
                PostMessageW(None, WM_APP, WPARAM(0), LPARAM(0)).unwrap();
                std::thread::sleep(Duration::from_millis(3));
                handle_waiting_input();
            }
            KillTimer(None, timer).unwrap();
        }
        assert!(TIMES.get() >= 5, "only {}", TIMES.get());
    }
}
