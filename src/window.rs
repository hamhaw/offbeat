// The bar on screen, attached to the taskbar. This file makes the window and
// reacts to events. The drawing itself is in paint.rs.
//
// Windows' own functions can't promise Rust that they're being used correctly,
// so each call has to sit inside `unsafe`. It means "Rust can't check this
// part, so we have to be careful here", not that it's dangerous.

use std::cell::RefCell;
use std::time::Instant;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowExW, FindWindowW, GWL_STYLE,
    GetForegroundWindow, GetWindowRect, HWND_TOP, IDC_ARROW, KillTimer, LoadCursorW, MA_NOACTIVATE,
    PostMessageW, RegisterClassW, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SetForegroundWindow,
    SetParent, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, WM_APP, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_TIMER,
    WNDCLASSW, WS_CHILD, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{PCWSTR, Result, w};

use crate::app::{MENU_WANTED, report};
use crate::media::{Action, NowPlaying};
use crate::paint::{BUTTONS, Button, Painter};
use crate::worker::Worker;

// Our own message, sent when the worker has news about the song. Windows keeps
// the numbers from WM_APP upwards free for apps to use.
const SONG_CHANGED: u32 = WM_APP;

// Windows' message for "the mouse has left".
const WM_MOUSELEAVE: u32 = 0x02A3;

/// What the bar remembers while it's open.
struct Bar {
    window: HWND,
    taskbar: HWND,
    // The hidden window from app.rs, which opens the menu.
    app: HWND,
    painter: Painter,
    song: Option<NowPlaying>,
    // Talks to Spotify for us, so that the bar never has to wait.
    worker: Worker,
    // The button under the mouse, if there is one.
    hovered: Option<Button>,
    // How lit up each button is, from 0 (plain) to 1 (solid block).
    glow: [f32; BUTTONS.len()],
    last_frame: Instant,
    // The window you were using before the mouse reached the bar.
    last_used: HWND,
}

thread_local! {
    // Windows calls `handle_message` for us, so we can't hand it the bar
    // directly. We keep it here, where that function can reach it.
    static BAR: RefCell<Option<Bar>> = const { RefCell::new(None) };
}

// Sizes at 100% display scaling. They're scaled up for sharper screens.
const WIDTH: i32 = 372;
const HEIGHT: i32 = 40;
const GAP: i32 = 8;

/// How long a button takes to light up or go dark.
const FADE_SECONDS: f32 = 0.12;
// Our number for the fade's timer, and how often to ask for it to go off.
const FADE_TIMER: usize = 1;
const FADE_TIMER_MS: u32 = 10;

/// Puts the bar on the taskbar. `app` is the hidden window from app.rs.
pub fn open_bar(app: HWND) -> Result<()> {
    unsafe {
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

        let attached = attach(window, taskbar, app);
        if attached.is_err() {
            // Don't leave a half-finished bar behind.
            let _ = DestroyWindow(window);
        }
        attached
    }
}

/// Makes the window part of the taskbar, and fills it in.
fn attach(window: HWND, taskbar: HWND, app: HWND) -> Result<()> {
    unsafe {
        // Being part of the taskbar means the bar goes wherever the taskbar
        // goes, and is covered by anything that covers it.
        SetWindowLongPtrW(window, GWL_STYLE, WS_CHILD.0 as isize);
        SetParent(window, Some(taskbar))?;
        place(window, taskbar)?;

        let mut bar = Bar {
            window,
            taskbar,
            app,
            painter: Painter::new(window)?,
            song: None,
            worker: Worker::start(notifier(window, SONG_CHANGED)),
            hovered: None,
            glow: [0.0; BUTTONS.len()],
            last_frame: Instant::now(),
            last_used: HWND::default(),
        };
        bar.paint()?;
        BAR.set(Some(bar));
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
    }
    Ok(())
}

/// Takes the bar off the taskbar, if it's there.
pub fn close_bar() {
    if let Some(bar) = BAR.take() {
        // This fails if the taskbar already took the bar with it. That's fine.
        let _ = unsafe { DestroyWindow(bar.window) };
    }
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
    /// Collects the worker's news, and redraws the bar if there is any.
    fn refresh(&mut self) -> Result<()> {
        if let Some(song) = self.worker.latest() {
            self.song = song;
            // Without its cover, the bar is still useful, so carry on.
            report(self.load_cover());
            // The icons by the clock may have moved since last time.
            place(self.window, self.taskbar)?;
            self.paint()?;
        }
        Ok(())
    }
    /// Gives the painter the current song's cover.
    fn load_cover(&mut self) -> Result<()> {
        let image = self.song.as_ref().map(|song| song.cover.as_slice());
        self.painter.set_cover(image.unwrap_or_default())
    }

    /// Finds the button at this spot. There are none while Spotify is closed.
    fn button_at(&self, x: i32) -> Option<Button> {
        self.song.as_ref()?;
        self.painter.button_at(x)
    }

    /// Remembers which button the mouse is on, and starts a fade if that changed.
    fn hover(&mut self, button: Option<Button>) -> Result<()> {
        if button == self.hovered {
            return Ok(());
        }
        self.hovered = button;
        if button.is_some() {
            // Ask Windows to tell us when the mouse leaves the bar.
            let mut request = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.window,
                ..Default::default()
            };
            unsafe { TrackMouseEvent(&mut request)? };
        }
        self.last_frame = Instant::now();
        unsafe { SetTimer(Some(self.window), FADE_TIMER, FADE_TIMER_MS, None) };
        Ok(())
    }

    /// Draws the next step of the fade. The timer only runs during a fade, so
    /// the bar does nothing at all the rest of the time.
    fn fade(&mut self) -> Result<()> {
        // Go by the time that has passed, so a slow moment doesn't slow the fade.
        let step = self.last_frame.elapsed().as_secs_f32() / FADE_SECONDS;
        self.last_frame = Instant::now();

        let mut finished = true;
        for (glow, button) in self.glow.iter_mut().zip(BUTTONS) {
            if self.hovered == Some(button) {
                *glow = (*glow + step).min(1.0);
                finished &= *glow == 1.0;
            } else {
                *glow = (*glow - step).max(0.0);
                finished &= *glow == 0.0;
            }
        }
        if finished {
            unsafe { KillTimer(Some(self.window), FADE_TIMER)? };
        }
        self.paint()
    }

    /// Notes which window you're using, so we can go back to it after a click.
    fn remember_focus(&mut self) {
        let current = unsafe { GetForegroundWindow() };
        if !current.is_invalid() {
            self.last_used = current;
        }
    }

    /// Clicking the bar takes the keyboard away from the app you're using, so
    /// this gives it back.
    fn return_focus(&self) {
        unsafe {
            let _ = SetForegroundWindow(self.last_used);
        }
    }

    /// Does what the button at this spot is for.
    fn click(&self, x: i32) {
        match self.button_at(x) {
            Some(Button::Previous) => self.worker.ask(Action::Previous),
            Some(Button::PlayPause) => self.worker.ask(Action::Toggle),
            Some(Button::Next) => self.worker.ask(Action::Next),
            None => {}
        }
    }

    fn paint(&mut self) -> Result<()> {
        if self.painter.draw(self.song.as_ref(), &self.glow).is_err() {
            // Windows can take the canvas away, so make a new one and retry.
            self.painter = Painter::new(self.window)?;
            report(self.load_cover());
            self.painter.draw(self.song.as_ref(), &self.glow)?;
        }
        Ok(())
    }
}

/// Makes a function that sends `message` to the bar. The worker runs it on its own
/// thread, and Windows passes the message safely to the one that draws.
fn notifier(window: HWND, message: u32) -> impl Fn() + Send + 'static {
    let address = window.0 as isize;
    move || unsafe {
        let window = HWND(address as *mut _);
        let _ = PostMessageW(Some(window), message, WPARAM(0), LPARAM(0));
    }
}

/// Runs `action` on the bar, if it's open.
fn with_bar(action: impl FnOnce(&mut Bar) -> Result<()>) {
    BAR.with_borrow_mut(|bar| {
        if let Some(bar) = bar {
            report(action(bar));
        }
    });
}

/// Windows packs the mouse's x and y into one number. x is the first 16 bits.
fn mouse_x(lparam: LPARAM) -> i32 {
    lparam.0 as i16 as i32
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
            WM_MOUSEMOVE => {
                with_bar(|bar| {
                    bar.remember_focus();
                    bar.hover(bar.button_at(mouse_x(lparam)))
                });
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                with_bar(|bar| bar.hover(None));
                LRESULT(0)
            }
            WM_TIMER => {
                with_bar(Bar::fade);
                LRESULT(0)
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
                with_bar(|bar| {
                    bar.return_focus();
                    Ok(())
                });
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                with_bar(|bar| {
                    bar.click(mouse_x(lparam));
                    Ok(())
                });
                LRESULT(0)
            }
            // Don't make the bar or the taskbar the active window when clicked.
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_RBUTTONUP => {
                // Ask for the same menu as the icon by the clock.
                with_bar(|bar| {
                    let event = LPARAM(WM_RBUTTONUP as isize);
                    PostMessageW(Some(bar.app), MENU_WANTED, WPARAM(0), event)
                });
                LRESULT(0)
            }
            // Let Windows deal with everything else in its usual way.
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}
