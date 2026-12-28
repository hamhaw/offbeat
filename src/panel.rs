// The panel that opens above the bar when you click the song.
//
// It's a window of its own, and only exists while it's open. Closing it gives
// everything back to Windows, so it costs nothing the rest of the time.

use std::cell::RefCell;
use std::time::Instant;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, ReleaseCapture, SetCapture, VK_ESCAPE, VK_LBUTTON,
};
use windows::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT,
    RIDEV_INPUTSINK, RIDEV_REMOVE, RegisterRawInputDevices,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetForegroundWindow,
    GetWindowRect, IDC_ARROW, KillTimer, LoadCursorW, PostMessageW, RI_MOUSE_LEFT_BUTTON_DOWN,
    RI_MOUSE_MIDDLE_BUTTON_DOWN, RI_MOUSE_RIGHT_BUTTON_DOWN, RegisterClassW, SW_SHOWNOACTIVATE,
    SetForegroundWindow, SetTimer, ShowWindow, WA_INACTIVE, WM_ACTIVATE, WM_APP, WM_CAPTURECHANGED,
    WM_INPUT, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_TIMER, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WindowFromPoint,
};
use windows::core::{PCWSTR, Result, w};

use crate::app::report;
use crate::buttons::{Button, FADE_SECONDS, fade_buttons};
use crate::media::NowPlaying;
use crate::paint::Motion;
use crate::panel_paint::{PANEL_BUTTONS, PANEL_HEIGHT, PANEL_WIDTH, PanelPainter};
use crate::setup::{self, Press};
use crate::window::{
    FADE_TIMER_MS, PANEL_CHANGED, PANEL_DRAGGED, PANEL_PRESSED, WM_MOUSELEAVE, ask_about_leaving,
    mouse_x,
};

// Messages the panel sends to itself.
const NEXT_FRAME: u32 = WM_APP;
const LOST_FOCUS: u32 = WM_APP + 1;

// Our number for the timer that fades the buttons.
const FADE_TIMER: usize = 1;

/// The space between the panel and the taskbar, at 100% display scaling.
const GAP: i32 = 8;

/// How long the panel takes to open or close.
const OPEN_SECONDS: f32 = 0.16;
/// How far it rises while it opens.
const RISE: f32 = 12.0;
/// How long the playlists take to slide out or back in.
const SIDE_SECONDS: f32 = 0.22;

/// What the panel remembers while it's open.
struct Panel {
    window: HWND,
    // We line up with these two.
    bar: HWND,
    taskbar: HWND,
    painter: PanelPainter,
    // The window you were using before, which gets the keyboard back.
    last_used: HWND,
    // How far open we are, from 0 to 1.
    shown: f32,
    is_closing: bool,
    last_frame: Instant,
    // Whether there's a NEXT_FRAME message on its way to us.
    is_animating: bool,
    // The button under the mouse, if there is one.
    hovered: Option<Button>,
    last_fade: Instant,
}

thread_local! {
    // `None` while the panel is closed.
    static PANEL: RefCell<Option<Panel>> = const { RefCell::new(None) };
}

/// Opens the panel, or closes it if it's already open. The bar fills it in, by
/// calling `draw` afterwards.
pub fn toggle(bar: HWND, taskbar: HWND, last_used: HWND, song: &NowPlaying) -> Result<()> {
    PANEL.with_borrow_mut(|panel| {
        if let Some(panel) = panel {
            return if panel.is_closing {
                panel.reopen()
            } else {
                panel.close()
            };
        }
        // `insert` puts the new panel in its place, and lets us carry on with it.
        let panel = panel.insert(Panel::new(bar, taskbar, last_used)?);
        report(panel.painter.set_song(song));
        panel.reopen()
    })
}

/// Closes the panel straight away, for when the bar itself is going.
pub fn close_now() {
    // Take it out first. Closing a window makes Windows call `handle_message`,
    // which would find the panel still in use.
    if let Some(panel) = PANEL.take() {
        report(listen_to_mouse(None));
        let _ = unsafe { DestroyWindow(panel.window) };
    }
}

/// Gets a new song ready, if the panel is open. `None` means Spotify has closed,
/// which leaves nothing to show.
pub fn set_song(song: Option<&NowPlaying>) {
    with_panel(|panel| match song {
        Some(song) => panel.painter.set_song(song),
        None if panel.is_closing => Ok(()),
        None => panel.close(),
    });
}

/// Keeps the current song to one side, so it can slide away.
pub fn keep_old_song() {
    with_panel(|panel| {
        panel.painter.keep_old_song();
        Ok(())
    });
}

pub fn forget_old_song() {
    with_panel(|panel| {
        panel.painter.forget_old_song();
        Ok(())
    });
}

/// How far the panel's text has to scroll, or `None` if it fits or is closed.
pub fn scroll_distance() -> Option<f32> {
    PANEL.with_borrow(|panel| panel.as_ref()?.painter.scroll_distance())
}

/// Draws the panel, if it's open. The bar calls this whenever it draws itself,
/// so the two always match.
pub fn draw(motion: &Motion) {
    with_panel(|panel| {
        if panel.painter.draw(motion)? {
            panel.show()?;
        }
        Ok(())
    });
}

/// Keeps the panel lined up when the bar slides along the taskbar.
pub fn follow_bar() {
    with_panel(|panel| panel.show());
}

impl Panel {
    /// Makes the panel, not visible yet.
    fn new(bar: HWND, taskbar: HWND, last_used: HWND) -> Result<Panel> {
        unsafe {
            let instance = GetModuleHandleW(PCWSTR::null())?.into();
            let class = WNDCLASSW {
                lpfnWndProc: Some(handle_message),
                hInstance: instance,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                lpszClassName: w!("SpotifyDashPanel"),
                ..Default::default()
            };
            // Does nothing if we've opened the panel before.
            RegisterClassW(&class);

            let scale = |size: i32| size * GetDpiForWindow(bar) as i32 / 96;
            let window = CreateWindowExW(
                // TOPMOST keeps it above your other windows.
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                class.lpszClassName,
                w!("Spotify dash panel"),
                WS_POPUP,
                0,
                0,
                scale(PANEL_WIDTH),
                scale(PANEL_HEIGHT),
                None,
                None,
                Some(instance),
                None,
            )?;

            // If this fails, don't leave an unfinished window behind.
            let painter = PanelPainter::new(window);
            if painter.is_err() {
                let _ = DestroyWindow(window);
            }
            Ok(Panel {
                window,
                bar,
                taskbar,
                painter: painter?,
                last_used,
                shown: 0.0,
                is_closing: false,
                last_frame: Instant::now(),
                is_animating: false,
                hovered: None,
                last_fade: Instant::now(),
            })
        }
    }

    /// Starts opening, from wherever we are now.
    fn reopen(&mut self) -> Result<()> {
        self.is_closing = false;
        self.show()?;
        listen_to_mouse(Some(self.window))?;
        unsafe {
            let _ = ShowWindow(self.window, SW_SHOWNOACTIVATE);
            // Take the keyboard, so that we hear about Escape.
            let _ = SetForegroundWindow(self.window);
        }
        self.animate()
    }

    /// Starts closing. The window goes away at the end of the animation.
    fn close(&mut self) -> Result<()> {
        self.is_closing = true;
        unsafe {
            // If you've already moved on to another app, leave that one focused.
            if GetForegroundWindow() == self.window {
                let _ = SetForegroundWindow(self.last_used);
            }
        }
        self.animate()
    }

    fn animate(&mut self) -> Result<()> {
        if self.is_animating {
            return Ok(());
        }
        self.last_frame = Instant::now();
        self.next_frame()
    }

    /// Moves everything a little further, once each time the screen refreshes.
    fn next_frame(&mut self) -> Result<()> {
        self.is_animating = false;
        let seconds = self.last_frame.elapsed().as_secs_f32();
        self.last_frame = Instant::now();

        let shown = step_towards(self.shown, !self.is_closing, seconds / OPEN_SECONDS);
        let side_open = self.painter.side_open;
        let side = step_towards(self.painter.side, side_open, seconds / SIDE_SECONDS);
        let side_moved = side != self.painter.side;
        if side_moved {
            self.painter.slide_to(side)?;
        }
        if side_moved || shown != self.shown {
            self.shown = shown;
            self.show()?;
        }

        let side_done = side == if side_open { 1.0 } else { 0.0 };
        if shown == 1.0 && !self.is_closing && side_done {
            return Ok(());
        }
        unsafe {
            DwmFlush()?;
            PostMessageW(Some(self.window), NEXT_FRAME, WPARAM(0), LPARAM(0))?;
        }
        self.is_animating = true;
        Ok(())
    }

    /// Shows the panel above the bar, as solid and as high as it should be now.
    /// The picture is already drawn, so this only moves and fades it.
    fn show(&self) -> Result<()> {
        let mut bar = RECT::default();
        let mut taskbar = RECT::default();
        let scale = unsafe {
            GetWindowRect(self.bar, &mut bar)?;
            GetWindowRect(self.taskbar, &mut taskbar)?;
            GetDpiForWindow(self.bar) as f32 / 96.0
        };
        let scaled = |size: i32| (size as f32 * scale) as i32;

        // Start quickly and slow down towards the end, like the bar's slide.
        let eased = 1.0 - (1.0 - self.shown).powi(3);
        let below = (RISE * scale * (1.0 - eased)).round() as i32;
        let top = taskbar.top - scaled(GAP + PANEL_HEIGHT) + below;
        self.painter.show(bar.right, top, eased)
    }

    /// Remembers which button the mouse is on, and starts a fade if that changed.
    fn hover(&mut self, button: Option<Button>) -> Result<()> {
        if button == self.hovered {
            return Ok(());
        }
        self.hovered = button;
        if button.is_some() {
            ask_about_leaving(self.window)?;
        }
        self.last_fade = Instant::now();
        unsafe { SetTimer(Some(self.window), FADE_TIMER, FADE_TIMER_MS, None) };
        Ok(())
    }

    /// Does the next step of the fade, then asks the bar to draw us.
    fn fade(&mut self) -> Result<()> {
        let step = self.last_fade.elapsed().as_secs_f32() / FADE_SECONDS;
        self.last_fade = Instant::now();
        let glow = &mut self.painter.glow;
        if fade_buttons(glow, &PANEL_BUTTONS, self.hovered, step) {
            unsafe { KillTimer(Some(self.window), FADE_TIMER)? };
        }
        self.tell_bar(PANEL_CHANGED, 0)
    }

    fn mouse_moved(&mut self, x: i32, y: i32) -> Result<()> {
        if self.painter.dragged.is_some() {
            return self.drag_line(x);
        }
        self.point_at_line(self.painter.is_on_line(x, y))?;
        self.point_at_setup(self.painter.press_at(x, y))?;
        self.hover(self.painter.button_at(x, y))
    }

    fn mouse_left(&mut self) -> Result<()> {
        self.point_at_line(false)?;
        self.point_at_setup(None)?;
        self.hover(None)
    }

    /// Lights up the setup button under the mouse.
    fn point_at_setup(&mut self, press: Option<Press>) -> Result<()> {
        if press == self.painter.pointed {
            return Ok(());
        }
        self.painter.pointed = press;
        if press.is_some() {
            ask_about_leaving(self.window)?;
        }
        self.tell_bar(PANEL_CHANGED, 0)
    }

    /// Shows or hides the marker on the progress line.
    fn point_at_line(&mut self, on_line: bool) -> Result<()> {
        if on_line == self.painter.on_line {
            return Ok(());
        }
        self.painter.on_line = on_line;
        if on_line {
            ask_about_leaving(self.window)?;
        }
        self.tell_bar(PANEL_CHANGED, 0)
    }

    /// Starts dragging, if the mouse went down on the progress line.
    fn mouse_down(&mut self, x: i32, y: i32) -> Result<()> {
        if !self.painter.is_on_line(x, y) {
            return Ok(());
        }
        // Until you let go, tell us about the mouse even outside the panel.
        unsafe { SetCapture(self.window) };
        self.drag_line(x)
    }

    fn drag_line(&mut self, x: i32) -> Result<()> {
        let share = Some(self.painter.share_at(x));
        if share == self.painter.dragged {
            return Ok(()); // the mouse only went up or down
        }
        self.painter.dragged = share;
        self.tell_bar(PANEL_CHANGED, 0)
    }

    /// Forgets about dragging, so the song carries on from where it was.
    fn cancel_drag(&mut self) -> Result<()> {
        if self.painter.dragged.take().is_none() {
            return Ok(());
        }
        self.tell_bar(PANEL_CHANGED, 0)
    }

    /// Escape cancels a drag if there is one, and closes the panel if not.
    fn escape(&mut self) -> Result<()> {
        if self.painter.dragged.is_some() {
            return self.cancel_drag();
        }
        self.close()
    }

    fn mouse_up(&mut self, x: i32, y: i32) -> Result<()> {
        // `take` gives us the value and leaves `None`, which ends the drag.
        match self.painter.dragged.take() {
            Some(share) => self.drop_line(share),
            None => self.click(x, y),
        }
    }

    /// Tells the bar where the line was dropped. Messages can only carry whole
    /// numbers, so this sends the bits that make up our decimal one.
    fn drop_line(&self, share: f32) -> Result<()> {
        self.tell_bar(PANEL_DRAGGED, share.to_bits() as usize)
    }

    /// Slides the playlists out, or back in if they're already out.
    fn toggle_side(&mut self) -> Result<()> {
        self.painter.side_open = !self.painter.side_open;
        if self.painter.side_open {
            setup::opened(self.bar);
        }
        // The button looks different now.
        self.tell_bar(PANEL_CHANGED, 0)?;
        self.animate()
    }

    /// Does what the button at this spot is for. If it's for Spotify, that means
    /// telling the bar, as that's what can talk to it.
    fn click(&mut self, x: i32, y: i32) -> Result<()> {
        if let Some(press) = self.painter.press_at(x, y) {
            setup::press(press, self.bar);
            // The page may be different now, so there's nothing to light up.
            self.painter.pointed = None;
            return self.tell_bar(PANEL_CHANGED, 0);
        }
        let pressed = self.painter.button_at(x, y);
        if pressed == Some(Button::Playlists) {
            return self.toggle_side();
        }
        let index = PANEL_BUTTONS
            .iter()
            .position(|button| Some(*button) == pressed);
        match index {
            Some(index) => self.tell_bar(PANEL_PRESSED, index),
            None => Ok(()),
        }
    }

    fn tell_bar(&self, message: u32, number: usize) -> Result<()> {
        unsafe { PostMessageW(Some(self.bar), message, WPARAM(number), LPARAM(0)) }
    }

    /// Closes the panel if the mouse was pressed somewhere else.
    fn mouse_pressed(&mut self) -> Result<()> {
        let mut mouse = POINT::default();
        let pressed = unsafe {
            GetCursorPos(&mut mouse)?;
            WindowFromPoint(mouse)
        };
        // The bar decides for itself whether a click on it should close us.
        let is_ours = pressed == self.window || pressed == self.bar;
        if self.is_closing || is_ours || self.is_setting_up() {
            return Ok(());
        }
        self.close()
    }

    /// Closes the panel when you switch to another app with the keyboard, unless
    /// we only lost focus for a moment.
    fn lost_focus(&mut self) -> Result<()> {
        if self.is_closing || unsafe { GetForegroundWindow() } == self.window {
            return Ok(());
        }
        // Clicking the bar takes our focus too, but the bar gives it back, and
        // decides for itself whether the click should close us.
        if self.is_bar_pressed() || self.is_setting_up() {
            return Ok(());
        }
        self.close()
    }

    /// Whether the setup steps are showing. You need to read them while you're
    /// using your browser, so the panel stays open for that.
    fn is_setting_up(&self) -> bool {
        self.painter.side_open && setup::is_busy()
    }

    /// Checks whether the mouse is pressing the bar right now.
    fn is_bar_pressed(&self) -> bool {
        let mut mouse = POINT::default();
        unsafe {
            // The number is negative while the button is down.
            GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0
                && GetCursorPos(&mut mouse).is_ok()
                && WindowFromPoint(mouse) == self.bar
        }
    }
}

/// Moves `now` one step closer to 1 if `forwards`, or to 0 if not.
fn step_towards(now: f32, forwards: bool, step: f32) -> f32 {
    if forwards {
        (now + step).min(1.0)
    } else {
        (now - step).max(0.0)
    }
}

/// Asks Windows to tell `window` about the mouse, even when it's over other
/// apps. `None` makes it stop.
///
/// Windows doesn't always say when we lose focus to the taskbar, so waiting for
/// that isn't enough to notice a click somewhere else.
fn listen_to_mouse(window: Option<HWND>) -> Result<()> {
    let request = RAWINPUTDEVICE {
        // Windows' numbers for "a mouse".
        usUsagePage: 1,
        usUsage: 2,
        dwFlags: if window.is_some() {
            RIDEV_INPUTSINK
        } else {
            RIDEV_REMOVE
        },
        hwndTarget: window.unwrap_or_default(),
    };
    unsafe { RegisterRawInputDevices(&[request], size_of::<RAWINPUTDEVICE>() as u32) }
}

/// Checks whether this news about the mouse is a button going down. Most of it
/// is only movement.
fn is_press(news: LPARAM) -> bool {
    let mut input = RAWINPUT::default();
    let mut size = size_of::<RAWINPUT>() as u32;
    unsafe {
        let copied = GetRawInputData(
            HRAWINPUT(news.0 as *mut _),
            RID_INPUT,
            Some((&raw mut input).cast()),
            &mut size,
            size_of::<RAWINPUTHEADER>() as u32,
        );
        if copied == u32::MAX {
            return false; // Windows couldn't read it
        }
        // Each button has its own bit in this number, so `&` picks out ours.
        let buttons = input.data.mouse.Anonymous.Anonymous.usButtonFlags as u32;
        let any_down =
            RI_MOUSE_LEFT_BUTTON_DOWN | RI_MOUSE_RIGHT_BUTTON_DOWN | RI_MOUSE_MIDDLE_BUTTON_DOWN;
        buttons & any_down != 0
    }
}

/// Runs `action` on the panel, if it's open.
fn with_panel(action: impl FnOnce(&mut Panel) -> Result<()>) {
    PANEL.with_borrow_mut(|panel| {
        if let Some(panel) = panel {
            report(action(panel));
        }
    });
}

/// The mouse's y is the second 16 bits, after its x.
fn mouse_y(lparam: LPARAM) -> i32 {
    (lparam.0 >> 16) as i16 as i32
}

/// Windows calls this each time something happens to the panel.
extern "system" fn handle_message(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match message {
            NEXT_FRAME => {
                with_panel(Panel::next_frame);
                let is_closed = PANEL.with_borrow(|panel| {
                    panel
                        .as_ref()
                        .is_some_and(|panel| panel.is_closing && panel.shown == 0.0)
                });
                if is_closed {
                    close_now();
                }
                LRESULT(0)
            }
            // The first 16 bits say whether we're gaining or losing focus. The
            // panel might be busy right now, so leave it a message instead.
            WM_ACTIVATE if wparam.0 as u16 as u32 == WA_INACTIVE => {
                let _ = PostMessageW(Some(window), LOST_FOCUS, WPARAM(0), LPARAM(0));
                LRESULT(0)
            }
            LOST_FOCUS => {
                with_panel(Panel::lost_focus);
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                with_panel(|panel| panel.mouse_moved(mouse_x(lparam), mouse_y(lparam)));
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                with_panel(Panel::mouse_left);
                LRESULT(0)
            }
            WM_TIMER => {
                with_panel(Panel::fade);
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                with_panel(|panel| panel.mouse_down(mouse_x(lparam), mouse_y(lparam)));
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                with_panel(|panel| panel.mouse_up(mouse_x(lparam), mouse_y(lparam)));
                // Only once the panel isn't in use, because Windows answers this
                // straight away with the message below.
                let _ = ReleaseCapture();
                LRESULT(0)
            }
            // We no longer hear about the mouse everywhere. If you were still
            // dragging, something interrupted it.
            WM_CAPTURECHANGED => {
                with_panel(Panel::cancel_drag);
                LRESULT(0)
            }
            WM_INPUT => {
                if is_press(lparam) {
                    with_panel(Panel::mouse_pressed);
                }
                // Windows still wants to tidy up after this one.
                DefWindowProcW(window, message, wparam, lparam)
            }
            WM_KEYDOWN if wparam.0 == VK_ESCAPE.0 as usize => {
                with_panel(Panel::escape);
                let _ = ReleaseCapture();
                LRESULT(0)
            }
            // Let Windows deal with everything else in its usual way.
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}
