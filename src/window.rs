// The bar on screen, attached to the taskbar. This file makes the window and
// reacts to events. The drawing itself is in paint.rs.
//
// Windows' own functions can't promise Rust that they're being used correctly,
// so each call has to sit inside `unsafe`. It means "Rust can't check this
// part, so we have to be careful here", not that it's dangerous.

use std::cell::RefCell;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowExW, FindWindowW,
    GWL_STYLE, GetMessageW, GetWindowRect, HWND_TOP, IDC_ARROW, LoadCursorW, MSG, PostMessageW,
    PostQuitMessage, RegisterClassW, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SetParent,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, WM_APP, WM_DESTROY, WM_RBUTTONUP, WNDCLASSW,
    WS_CHILD, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{PCWSTR, Result, w};

use crate::media::{
    NowPlaying, Session, SessionManager, find_spotify, get_now_playing, on_apps_change,
    on_song_change,
};
use crate::paint::Painter;

// Our own messages, sent when Spotify changes. Windows keeps the numbers from
// WM_APP upwards free for apps to use.
const SONG_CHANGED: u32 = WM_APP;
const APPS_CHANGED: u32 = WM_APP + 1;

/// What the bar remembers while it's open.
struct Bar {
    window: HWND,
    taskbar: HWND,
    painter: Painter,
    song: Option<NowPlaying>,
    session: Option<Session>,
    // Never read, but Windows stops telling us about apps if we let go of it.
    _apps: SessionManager,
}

thread_local! {
    // Windows calls `handle_message` for us, so we can't hand it the bar
    // directly. We keep it here, where that function can reach it.
    static BAR: RefCell<Option<Bar>> = const { RefCell::new(None) };
}

// Sizes at 100% display scaling. They're scaled up for sharper screens.
const WIDTH: i32 = 340;
const HEIGHT: i32 = 40;
const GAP: i32 = 8;

/// Shows the bar until it's closed. Right-click the bar to close it.
pub fn show_bar() -> Result<()> {
    unsafe {
        // Without this, Windows would stretch the bar and make it blurry.
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)?;

        // Describe our kind of window, and say who handles its messages.
        let instance = GetModuleHandleW(PCWSTR::null())?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(handle_message),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("SpotifyDashBar"),
            ..Default::default()
        };
        RegisterClassW(&class);

        let taskbar = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null())?;
        let window = CreateWindowExW(
            // Stay out of Alt+Tab, and never take focus from a game. LAYERED
            // means we give Windows a finished picture to show.
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.lpszClassName,
            w!("Spotify dash"),
            // A plain rectangle with no title bar or border.
            WS_POPUP,
            0,
            0,
            WIDTH,
            HEIGHT,
            None,
            None,
            Some(instance),
            None,
        )?;

        // Make the bar part of the taskbar, so it goes wherever the taskbar
        // goes, and is covered by anything that covers it.
        SetWindowLongPtrW(window, GWL_STYLE, WS_CHILD.0 as isize);
        SetParent(window, Some(taskbar))?;
        place(window, taskbar)?;

        let mut bar = Bar {
            window,
            taskbar,
            painter: Painter::new(window)?,
            song: None,
            session: None,
            _apps: on_apps_change(notifier(window, APPS_CHANGED))?,
        };
        bar.connect()?;
        bar.paint()?;
        BAR.set(Some(bar));
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);

        // Sleep until Windows has a message for us, such as a click, then pass
        // it to `handle_message`. This ends when the bar is closed.
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            DispatchMessageW(&message);
        }
    }
    Ok(())
}

/// Puts the bar just left of the clock and the small icons beside it.
fn place(window: HWND, taskbar: HWND) -> Result<()> {
    unsafe {
        // 96 means 100% scaling, 144 means 150%, and so on.
        let dpi = GetDpiForWindow(taskbar) as i32;
        let scale = |size: i32| size * dpi / 96;

        let mut whole = RECT::default();
        GetWindowRect(taskbar, &mut whole)?;
        let icons = FindWindowExW(Some(taskbar), None, w!("TrayNotifyWnd"), PCWSTR::null())?;
        let mut corner = RECT::default();
        GetWindowRect(icons, &mut corner)?;

        // Positions are counted from the taskbar's own top left corner.
        SetWindowPos(
            window,
            Some(HWND_TOP),
            corner.left - whole.left - scale(WIDTH + GAP),
            (whole.bottom - whole.top - scale(HEIGHT)) / 2,
            scale(WIDTH),
            scale(HEIGHT),
            SWP_NOACTIVATE,
        )
    }
}

impl Bar {
    /// Looks for Spotify, and starts listening to it if it has just opened.
    fn connect(&mut self) -> Result<()> {
        let found = find_spotify()?;
        if found.is_some() != self.session.is_some() {
            if let Some(session) = &found {
                on_song_change(session, notifier(self.window, SONG_CHANGED))?;
            }
            self.session = found;
        }
        self.refresh()
    }

    /// Reads the current song, and redraws the bar if it's different.
    fn refresh(&mut self) -> Result<()> {
        let song = get_now_playing()?;
        if song != self.song {
            self.song = song;
            // The icons by the clock may have moved since last time.
            place(self.window, self.taskbar)?;
            self.paint()?;
        }
        Ok(())
    }

    fn paint(&mut self) -> Result<()> {
        if self.painter.draw(self.song.as_ref()).is_err() {
            // Windows can take the canvas away, so make a new one and retry.
            self.painter = Painter::new(self.window)?;
            self.painter.draw(self.song.as_ref())?;
        }
        Ok(())
    }
}

/// Makes a function that sends `message` to the bar. Spotify's news arrives on
/// a different thread, and this passes it safely to the one that draws.
fn notifier(window: HWND, message: u32) -> impl Fn() + Clone + Send + Sync + 'static {
    let address = window.0 as isize;
    move || unsafe {
        let window = HWND(address as *mut _);
        let _ = PostMessageW(Some(window), message, WPARAM(0), LPARAM(0));
    }
}

/// Runs `action` on the bar, and prints the error if it fails.
fn with_bar(action: impl FnOnce(&mut Bar) -> Result<()>) {
    BAR.with_borrow_mut(|bar| {
        if let Some(bar) = bar
            && let Err(error) = action(bar)
        {
            eprintln!("Windows returned an error: {error}");
        }
    });
}

/// Windows calls this each time something happens to the bar.
extern "system" fn handle_message(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match message {
            SONG_CHANGED => {
                with_bar(Bar::refresh);
                LRESULT(0)
            }
            APPS_CHANGED => {
                with_bar(Bar::connect);
                LRESULT(0)
            }
            WM_RBUTTONUP => {
                let _ = DestroyWindow(window);
                LRESULT(0)
            }
            WM_DESTROY => {
                // Let go of everything before the program ends.
                BAR.set(None);
                PostQuitMessage(0);
                LRESULT(0)
            }
            // Let Windows deal with everything else in its usual way.
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}
