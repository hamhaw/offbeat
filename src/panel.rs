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
    GetAsyncKeyState, GetDoubleClickTime, GetKeyState, ReleaseCapture, SetCapture, VIRTUAL_KEY,
    VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LBUTTON, VK_LEFT, VK_RIGHT,
    VK_SHIFT, VK_UP,
};
use windows::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT,
    RIDEV_INPUTSINK, RIDEV_REMOVE, RegisterRawInputDevices,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCaretBlinkTime, GetCursorPos,
    GetForegroundWindow, GetWindowRect, HTCLIENT, IDC_ARROW, IDC_IBEAM, KillTimer, LoadCursorW,
    PostMessageW, RI_MOUSE_LEFT_BUTTON_DOWN, RI_MOUSE_MIDDLE_BUTTON_DOWN,
    RI_MOUSE_RIGHT_BUTTON_DOWN, RegisterClassW, SW_SHOWNOACTIVATE, SetCursor, SetForegroundWindow,
    SetTimer, ShowWindow, WA_INACTIVE, WM_ACTIVATE, WM_APP, WM_CAPTURECHANGED, WM_CHAR, WM_INPUT,
    WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_SETCURSOR, WM_TIMER, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WindowFromPoint,
};
use windows::core::{PCWSTR, Result, w};

use crate::app::{handle_waiting_input, report};
use crate::buttons::{Button, FADE_SECONDS, fade_buttons};
use crate::clipboard;
use crate::glass::Glass;
use crate::media::NowPlaying;
use crate::paint::{Motion, ease};
use crate::panel_paint::{PANEL_BUTTONS, PANEL_HEIGHT, PANEL_WIDTH, PanelPainter};
use crate::playlists::{self, Item, Page, PageButton};
use crate::settings;
use crate::setup::{self, Press};
use crate::source::{self, Link};
use crate::text_box::Step;
use crate::volume;
use crate::window::{
    FADE_TIMER_MS, PANEL_CHANGED, PANEL_DRAGGED, PANEL_PRESSED, WM_MOUSELEAVE, ask_about_leaving,
    mouse_x,
};

// Messages the panel sends to itself.
const NEXT_FRAME: u32 = WM_APP;
const LOST_FOCUS: u32 = WM_APP + 1;

// What Windows sends as a "letter" for these keys.
const BACKSPACE: u16 = 8;
const ENTER: u16 = 13;
const CTRL_BACKSPACE: u16 = 127;
const CTRL_A: u16 = 1;
const CTRL_C: u16 = 3;
const CTRL_V: u16 = 22;
const CTRL_X: u16 = 24;

// Our numbers for the timers that fade the buttons, and blink the typing marker.
const FADE_TIMER: usize = 1;
const BLINK_TIMER: usize = 2;
// And for the sound wave, with how often we ask for it to go off.
const WAVE_TIMER: usize = 3;
const WAVE_TIMER_MS: u32 = 10;

/// The space between the panel and the taskbar, at 100% display scaling.
const GAP: i32 = 8;

/// How long the panel takes to open or close.
const OPEN_SECONDS: f32 = 0.22;
/// How long the playlists take to slide out or back in.
const SIDE_SECONDS: f32 = 0.22;
/// How long Spotify's logo takes to slide in once we're connected.
const LOGO_SECONDS: f32 = 0.35;
/// How long the button for updating takes to go round.
const TURN_SECONDS: f32 = 1.0;

/// How far the glass starts below the panel's top edge when that moves fastest.
/// Windows can show one of the two a moment later, and the glass mustn't stick out.
const MOST_HELD_BACK: f32 = 38.0;

/// How far from the middle click the mouse can be without scrolling.
const STILL_ZONE: f32 = 8.0;
/// Each step further away scrolls this many steps a second faster.
const GLIDE_SPEED: f32 = 8.0;

/// How far you have to move a row before that counts as dragging it, so that a
/// slightly shaky click is still a click.
const DRAG_AFTER: f32 = 5.0;
/// Holding a row this close to the top or bottom of the list scrolls it.
const DRAG_EDGE: f32 = 20.0;
/// How many steps a second that goes, for each step past there.
const DRAG_SCROLL_SPEED: f32 = 25.0;

/// Scrolling with the middle button: the list moves while the mouse is above or
/// below where you clicked, and goes faster the further away it is.
struct Glide {
    // How far down the panel you clicked.
    start: f32,
    // Whether the button is still down, and whether it has scrolled yet.
    is_held: bool,
    has_moved: bool,
}

/// A folder or playlist that you're holding the mouse button down on.
struct HeldRow {
    item: Item,
    // How far down the panel you pressed, and where the mouse is now.
    start: f32,
    now: f32,
    has_moved: bool,
}

/// What the panel remembers while it's open.
struct Panel {
    window: HWND,
    // We line up with these two.
    bar: HWND,
    taskbar: HWND,
    painter: PanelPainter,
    // The blur behind us, or `None` on the Classic theme.
    glass: Option<Glass>,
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
    // When the list last moved by itself.
    last_wave: Instant,
    // How far down the scrollbar you're holding it, while you drag it.
    grip: Option<f32>,
    glide: Option<Glide>,
    held_row: Option<HeldRow>,
    // Whether you're dragging the volume line.
    is_turning: bool,
    // Whether you're dragging over text to select it.
    is_selecting: bool,
    // When you last clicked in a text box, and at which letter.
    text_click: Option<(Instant, usize)>,
    // Whether this click only stopped a glide, so it shouldn't do anything else.
    skip_click: bool,
    // The first half of an emoji. Windows sends those in two parts.
    half_letter: Option<u16>,
    // Whether the timer for the sound wave is running.
    is_waving: bool,
}

thread_local! {
    // `None` while the panel is closed.
    static PANEL: RefCell<Option<Panel>> = const { RefCell::new(None) };
}

/// Opens the panel, or closes it if it's already open. The bar fills it in, by
/// calling `draw` afterwards.
pub fn toggle(bar: HWND, taskbar: HWND, last_used: HWND, song: Option<&NowPlaying>) -> Result<()> {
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
        // Start with the whole list each time.
        playlists::start_over();
        setup::close_settings();
        volume::start_over();
        source::set_title(song.map(|song| song.title.as_str()));
        source::start_over();
        let was_open = settings::remembers_playlists() && settings::were_playlists_open();
        if setup::is_connected() && (was_open || song.is_none()) {
            // With nothing playing, the playlists are what you're most likely to
            // want, so have them out then too.
            setup::opened(bar);
            panel.painter.side_open = true;
            panel.painter.slide_to(1.0)?;
        }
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

/// Gets a new song ready, if the panel is open. `None` means nothing is playing.
pub fn set_song(song: Option<&NowPlaying>) {
    with_panel(|panel| {
        source::set_title(song.map(|song| song.title.as_str()));
        panel.painter.set_song(song)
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
        if panel.painter.has_song() && !panel.is_closing {
            volume::keep_ready(panel.bar);
            source::keep_ready(panel.bar);
        }
        // We may have just connected, or stopped being connected.
        let logo = panel.painter.wants_logo() as u8 as f32;
        // There may also be a new version just now.
        let has_to_move = panel.painter.logo_in != logo || panel.painter.has_to_turn();
        if has_to_move && !panel.is_closing {
            panel.animate()?;
        }
        if panel.painter.draw(motion)? {
            panel.show()?;
        }
        Ok(())
    });
}

/// Checks whether you've picked another theme, or switched Windows' transparency on
/// or off. The bar has to draw us afterwards.
pub fn update_theme() {
    with_panel(|panel| {
        let wants_glass = !settings::is_classic() && settings::allows_transparency();
        if wants_glass == panel.glass.is_some() {
            return Ok(());
        }
        panel.glass = Glass::for_panel(panel.window);
        panel.painter.set_glass(panel.glass.is_some());
        Ok(())
    });
}

/// Keeps the panel lined up when the bar slides along the taskbar.
pub fn follow_bar() {
    with_panel(|panel| panel.show());
}

/// Opening, closing and moving along.
impl Panel {
    /// Makes the panel, not visible yet.
    fn new(bar: HWND, taskbar: HWND, last_used: HWND) -> Result<Panel> {
        unsafe {
            let instance = GetModuleHandleW(PCWSTR::null())?.into();
            let class = WNDCLASSW {
                lpfnWndProc: Some(handle_message),
                hInstance: instance,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                lpszClassName: w!("OffbeatPanel"),
                ..Default::default()
            };
            // Does nothing if we've opened the panel before.
            RegisterClassW(&class);

            let scale = |size: i32| size * GetDpiForWindow(bar) as i32 / 96;
            let window = CreateWindowExW(
                // TOPMOST keeps it above your other windows.
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                class.lpszClassName,
                w!("Offbeat panel"),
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
            let glass = Glass::for_panel(window);
            let painter = PanelPainter::new(window, glass.is_some());
            if painter.is_err() {
                let _ = DestroyWindow(window);
            }
            Ok(Panel {
                window,
                bar,
                taskbar,
                painter: painter?,
                glass,
                last_used,
                shown: 0.0,
                is_closing: false,
                last_frame: Instant::now(),
                is_animating: false,
                hovered: None,
                last_fade: Instant::now(),
                last_wave: Instant::now(),
                grip: None,
                glide: None,
                held_row: None,
                is_turning: false,
                is_selecting: false,
                text_click: None,
                skip_click: false,
                half_letter: None,
                is_waving: false,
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
        self.is_turning = false;
        self.is_selecting = false;
        self.keep_name()?;
        self.grip = None;
        self.stop_glide()?;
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
        // While the side moves, it gets drawn anyway.
        let has_glided = self.glide_step(seconds)? || self.drag_step(seconds);
        let has_slid = playlists::slide_step(seconds);
        let is_scrolling = playlists::scroll_step(seconds) || has_glided || has_slid;
        if is_scrolling && !side_moved && side > 0.0 {
            self.painter.redraw_side()?;
        }
        let has_logo = self.painter.wants_logo();
        // While the panel is opening or closing, you wouldn't see it properly.
        let logo_in = if self.shown == 1.0 && !self.is_closing {
            step_towards(self.painter.logo_in, has_logo, seconds / LOGO_SECONDS)
        } else {
            self.painter.logo_in
        };
        let is_logo_moving = logo_in != self.painter.logo_in;
        if is_logo_moving {
            self.painter.slide_logo_to(logo_in)?;
        }
        // This waits for the panel to open too.
        let is_turning = self.painter.has_to_turn() && self.shown == 1.0 && !self.is_closing;
        if is_turning {
            let turn = step_towards(self.painter.turn, true, seconds / TURN_SECONDS);
            self.painter.turn_to(turn)?;
        }
        let is_volume_moving = volume::glide_step(seconds);
        if is_volume_moving {
            self.painter.redraw_volume()?;
        }
        let is_part_moving = is_logo_moving || is_volume_moving || is_turning;
        if is_scrolling || side_moved || is_part_moving || shown != self.shown {
            self.shown = shown;
            self.show()?;
        }

        let logo_done = logo_in == if has_logo { 1.0 } else { 0.0 };
        let turn_done = !self.painter.has_to_turn();
        let side_done = side == if side_open { 1.0 } else { 0.0 };
        let is_dragging = self.held_row.as_ref().is_some_and(|held| held.has_moved);
        let is_still = !is_scrolling && !is_volume_moving && self.glide.is_none() && !is_dragging;
        if shown == 1.0 && !self.is_closing && side_done && logo_done && turn_done && is_still {
            return Ok(());
        }
        unsafe {
            DwmFlush()?;
            PostMessageW(Some(self.window), NEXT_FRAME, WPARAM(0), LPARAM(0))?;
        }
        self.is_animating = true;
        Ok(())
    }

    /// Shows the panel above the bar, as tall as it should be now. It grows up out
    /// of the bar, the way the playlists slide out of the player.
    fn show(&mut self) -> Result<()> {
        let mut bar = RECT::default();
        let mut taskbar = RECT::default();
        let scale = unsafe {
            GetWindowRect(self.bar, &mut bar)?;
            GetWindowRect(self.taskbar, &mut taskbar)?;
            GetDpiForWindow(self.bar) as f32 / 96.0
        };

        let eased = ease(self.shown);
        let bottom = taskbar.top - (GAP as f32 * scale) as i32;
        // Everything that could bring the sound wave into sight ends up here, and so
        // does the mouse when it gets to another playlist.
        self.painter.follow_mouse()?;
        if !self.is_waving && !self.is_closing && self.painter.has_moving_list() {
            self.is_waving = true;
            self.last_wave = Instant::now();
            unsafe { SetTimer(Some(self.window), WAVE_TIMER, WAVE_TIMER_MS, None) };
        }
        // The glass goes by the same slowing down, so it's level at the end.
        let held_back = MOST_HELD_BACK * (1.0 - self.shown).powi(2);
        let on_glass = self.glass.is_some().then_some(held_back);
        self.painter.show(bar.right, bottom, eased, on_glass)?;
        let Some(glass) = &mut self.glass else {
            return Ok(());
        };
        let mut place = RECT::default();
        unsafe { GetWindowRect(self.window, &mut place)? };
        place.top = (place.top + (held_back * scale).round() as i32).min(place.bottom - 1);
        glass.move_to((self.shown > 0.0).then_some(place))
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

    fn tell_bar(&self, message: u32, number: usize) -> Result<()> {
        unsafe { PostMessageW(Some(self.bar), message, WPARAM(number), LPARAM(0)) }
    }
}

/// Following the mouse, and lighting up what's under it.
impl Panel {
    fn mouse_moved(&mut self, x: i32, y: i32) -> Result<()> {
        if self.painter.dragged.is_some() {
            return self.drag_line(x);
        }
        if self.is_turning {
            return self.drag_volume(y);
        }
        if self.is_selecting {
            let letter = self.painter.letter_at(x);
            return self.edit_text(|| playlists::edit_text(|text| text.go_to(letter, true)));
        }
        if let Some(grip) = self.grip {
            return self.drag_bar(y, grip);
        }
        if self.held_row.is_some() {
            return self.move_row(y);
        }
        if self.glide.is_some() {
            return Ok(()); // `glide_step` follows the mouse by itself
        }
        self.point_at_text(self.painter.is_on_text(x, y))?;
        self.point_at_page_button(self.painter.page_button_at(x, y))?;
        self.point_at_bar(self.painter.is_on_bar(x, y))?;
        self.point_at_line(self.painter.is_on_line(x, y))?;
        self.point_at_link(self.painter.link_at(x, y))?;
        self.point_at_setup(self.painter.press_at(x, y))?;
        self.point_at_list(Some((x, y)))?;
        self.hover(self.painter.button_at(x, y))
    }

    fn mouse_left(&mut self) -> Result<()> {
        self.point_at_text(false)?;
        self.point_at_page_button(None)?;
        self.point_at_bar(false)?;
        self.point_at_line(false)?;
        self.point_at_link(None)?;
        self.point_at_setup(None)?;
        self.point_at_list(None)?;
        self.hover(None)
    }

    /// Where the mouse is right now, counted from our top left corner.
    fn mouse_place(&self) -> Option<(i32, i32)> {
        let mut mouse = POINT::default();
        let mut window = RECT::default();
        let found = unsafe {
            GetCursorPos(&mut mouse)
                .and_then(|()| GetWindowRect(self.window, &mut window))
                .is_ok()
        };
        found.then_some((mouse.x - window.left, mouse.y - window.top))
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
        self.start_fade();
        Ok(())
    }

    fn start_fade(&mut self) {
        self.last_fade = Instant::now();
        unsafe { SetTimer(Some(self.window), FADE_TIMER, FADE_TIMER_MS, None) };
    }

    /// Does the next step of the fade, then asks the bar to draw us.
    fn fade(&mut self) -> Result<()> {
        let seconds = self.last_fade.elapsed().as_secs_f32();
        self.last_fade = Instant::now();
        let glow = &mut self.painter.glow;
        let buttons_done = fade_buttons(glow, &PANEL_BUTTONS, self.hovered, seconds / FADE_SECONDS);
        let quit_done = self.painter.fade_quit(seconds);
        if self.painter.fade_links(seconds) && buttons_done && quit_done {
            unsafe { KillTimer(Some(self.window), FADE_TIMER)? };
        }
        self.tell_bar(PANEL_CHANGED, 0)
    }

    /// Lights up the link to Spotify under the mouse.
    fn point_at_link(&mut self, on_link: Option<Link>) -> Result<()> {
        if on_link == self.painter.on_link {
            return Ok(());
        }
        self.painter.on_link = on_link;
        self.start_fade();
        if on_link.is_some() {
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

    /// Lights up the setup button under the mouse.
    fn point_at_setup(&mut self, press: Option<Press>) -> Result<()> {
        if press == self.painter.pointed {
            return Ok(());
        }
        // The quit button fades.
        if press == Some(Press::Quit) || self.painter.pointed == Some(Press::Quit) {
            self.start_fade();
        }
        self.painter.pointed = press;
        if press.is_some() {
            ask_about_leaving(self.window)?;
        }
        self.tell_bar(PANEL_CHANGED, 0)
    }

    /// Lights up the button by the list that's under the mouse.
    fn point_at_page_button(&mut self, button: Option<PageButton>) -> Result<()> {
        if button == self.painter.list.lit_button {
            return Ok(());
        }
        self.painter.list.lit_button = button;
        if button.is_some() {
            ask_about_leaving(self.window)?;
        }
        self.redraw_list()
    }

    /// Lights up the text box when the mouse is on it.
    fn point_at_text(&mut self, on_text: bool) -> Result<()> {
        if on_text == self.painter.list.is_text_lit {
            return Ok(());
        }
        self.painter.list.is_text_lit = on_text;
        if on_text {
            ask_about_leaving(self.window)?;
        }
        self.redraw_list()
    }

    /// Whether the mouse is on the text box right now.
    fn is_mouse_on_text(&self) -> bool {
        self.mouse_place()
            .is_some_and(|(x, y)| self.painter.is_on_text(x, y) || self.painter.is_on_name(x, y))
    }

    /// Lights up the playlist under the mouse.
    fn point_at_list(&mut self, mouse: Option<(i32, i32)>) -> Result<()> {
        let before = self.painter.row_under_mouse();
        self.painter.mouse = mouse;
        let row = self.painter.row_under_mouse();
        if row == before {
            return Ok(());
        }
        if row.is_some() {
            ask_about_leaving(self.window)?;
        }
        self.redraw_list()
    }

    /// Draws only the playlists' side again, and shows it.
    fn redraw_list(&mut self) -> Result<()> {
        self.painter.redraw_side()?;
        self.show()
    }

    /// Lights up the scrollbar when the mouse is on it.
    fn point_at_bar(&mut self, on_bar: bool) -> Result<()> {
        if on_bar == self.painter.list.is_bar_lit {
            return Ok(());
        }
        self.painter.list.is_bar_lit = on_bar;
        if on_bar {
            ask_about_leaving(self.window)?;
        }
        self.redraw_list()
    }

    /// Does the next step for everything in the list that moves by itself: the sound
    /// wave, a long name, and the rows lighting up. The timer stops as soon as
    /// there's nothing to move, so a paused song costs nothing.
    fn wave_step(&mut self) -> Result<()> {
        if self.is_closing || !self.painter.has_moving_list() {
            self.is_waving = false;
            return unsafe { KillTimer(Some(self.window), WAVE_TIMER) };
        }
        self.painter.move_wave()?;
        self.painter.scroll_name()?;
        let seconds = self.last_wave.elapsed().as_secs_f32();
        self.last_wave = Instant::now();
        self.painter.fade_rows(seconds)?;
        self.show()
    }
}

/// The mouse's buttons and wheel.
impl Panel {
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

    /// Starts dragging, if the mouse went down on a line or the scrollbar.
    fn mouse_down(&mut self, x: i32, y: i32) -> Result<()> {
        self.skip_click = self.glide.is_some();
        if self.skip_click {
            return self.stop_glide();
        }
        // Clicking next to an open menu only closes it.
        if playlists::menu().is_some() && self.painter.page_button_at(x, y).is_none() {
            playlists::close_menu();
            self.skip_click = true;
            return self.redraw_list();
        }
        if self.painter.is_on_name(x, y) {
            return self.click_text(x);
        }
        self.keep_name()?;
        // Clicking the text box starts typing, and anywhere else stops it.
        let on_text = self.painter.is_on_text(x, y);
        self.set_typing(on_text)?;
        if on_text {
            return self.click_text(x);
        }
        if self.hold_row(x, y) {
            return Ok(());
        }
        if self.painter.is_on_volume(x, y) {
            self.is_turning = true;
            unsafe { SetCapture(self.window) };
            return self.drag_volume(y);
        }
        let on_bar = self.painter.is_on_bar(x, y);
        if !on_bar && !self.painter.is_on_line(x, y) {
            return Ok(());
        }
        // Until you let go, tell us about the mouse even outside the panel.
        unsafe { SetCapture(self.window) };
        if on_bar {
            return self.grab_bar(y);
        }
        self.drag_line(x)
    }

    fn mouse_up(&mut self, x: i32, y: i32) -> Result<()> {
        if self.is_turning || self.is_selecting {
            self.is_turning = false;
            self.is_selecting = false;
            return Ok(());
        }
        if self.grip.take().is_some() {
            // You may have let go somewhere else.
            return self.point_at_bar(self.painter.is_on_bar(x, y));
        }
        // If it hasn't moved, this is a normal click.
        if self.held_row.take().is_some_and(|held| held.has_moved) {
            playlists::drag(self.painter.height_at(y));
            playlists::drop_dragged();
            self.painter.mouse = Some((x, y));
            self.redraw_list()?;
            return self.animate();
        }
        if self.skip_click {
            self.skip_click = false;
            return Ok(());
        }
        // `take` gives us the value and leaves `None`, which ends the drag.
        match self.painter.dragged.take() {
            Some(share) => self.drop_line(share),
            None => self.click(x, y),
        }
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
        self.painter.mouse = Some((x, y));
        if let Some(pointed) = self.painter.row_under_mouse() {
            let is_double = playlists::click(pointed.item);
            if let Item::Playlist(index) = pointed.item
                && (is_double || pointed.on_play)
            {
                playlists::play(index, self.bar);
            }
            return self.tell_bar(PANEL_CHANGED, 0);
        }
        if let Some(button) = self.painter.page_button_at(x, y) {
            if button == PageButton::Settings {
                self.set_typing(false)?;
                setup::press(Press::OpenSettings, self.bar);
            } else {
                playlists::press_button(button);
                if button == PageButton::Rename {
                    self.set_typing(true)?;
                }
            }
            // The page may be different now, with other buttons.
            self.painter.list.lit_button = self.painter.page_button_at(x, y);
            return self.tell_bar(PANEL_CHANGED, 0);
        }
        let is_on_open = self.painter.is_on_open(x, y);
        let link = self.painter.link_at(x, y);
        if let Some(link) = link.or(is_on_open.then_some(Link::Playing)) {
            source::open(link, self.bar);
            return Ok(());
        }
        let pressed = self.painter.button_at(x, y);
        if pressed == Some(Button::Playlists) {
            return self.toggle_side();
        }
        if pressed == Some(Button::Update) {
            return self.show_update();
        }
        let index = PANEL_BUTTONS
            .iter()
            .position(|button| Some(*button) == pressed);
        match index {
            Some(index) => self.tell_bar(PANEL_PRESSED, index),
            None => Ok(()),
        }
    }

    /// Opens the page for moving a playlist, or a folder's menu.
    fn right_click(&mut self, x: i32, y: i32) -> Result<()> {
        if self.glide.is_some() {
            return self.stop_glide();
        }
        if self.grip.is_some() || self.painter.dragged.is_some() || self.held_row.is_some() {
            return Ok(());
        }
        if playlists::menu().is_some() && self.painter.page_button_at(x, y).is_some() {
            return Ok(());
        }
        playlists::close_menu();
        self.keep_name()?;
        self.set_typing(false)?;
        self.painter.mouse = Some((x, y));
        if let Some(pointed) = self.painter.row_under_mouse()
            && let Some(place) = self.painter.on_list(x, y)
        {
            playlists::right_click(pointed.item, place);
        }
        self.tell_bar(PANEL_CHANGED, 0)
    }

    /// Changes the volume if the mouse is on it, or else scrolls the playlists if
    /// they're showing.
    fn turn_wheel(&mut self, notches: f32) -> Result<()> {
        let place = self.mouse_place();
        if place.is_some_and(|(x, y)| self.painter.is_wheel_for_volume(x, y)) {
            volume::turn_wheel(notches);
            return self.animate();
        }
        if self.painter.side < 1.0 || !setup::shows_list() || self.grip.is_some() {
            return Ok(());
        }
        self.stop_glide()?;
        playlists::turn_wheel(notches);
        if playlists::put_away_message() | playlists::close_menu() {
            self.redraw_list()?;
        }
        self.animate()
    }
}

/// Dragging: the progress line, the volume, the scrollbar and the rows.
impl Panel {
    fn drag_line(&mut self, x: i32) -> Result<()> {
        let share = Some(self.painter.share_at(x));
        if share == self.painter.dragged {
            return Ok(()); // the mouse only went up or down
        }
        self.painter.dragged = share;
        self.tell_bar(PANEL_CHANGED, 0)
    }

    /// Tells the bar where the line was dropped. Messages can only carry whole
    /// numbers, so this sends the bits that make up our decimal one.
    fn drop_line(&self, share: f32) -> Result<()> {
        self.tell_bar(PANEL_DRAGGED, share.to_bits() as usize)
    }

    /// Moves the volume to the mouse.
    fn drag_volume(&mut self, y: i32) -> Result<()> {
        volume::set(self.painter.volume_at(y));
        self.tell_bar(PANEL_CHANGED, 0)
    }

    /// Takes hold of the scrollbar. Pressing above or below it brings its middle
    /// to the mouse first.
    fn grab_bar(&mut self, y: i32) -> Result<()> {
        let Some((top, height)) = playlists::scrollbar() else {
            return Ok(());
        };
        let place = self.painter.height_at(y) - top;
        let grip = if (0.0..height).contains(&place) {
            place
        } else {
            height / 2.0
        };
        self.grip = Some(grip);
        playlists::put_away_message();
        self.point_at_bar(true)?;
        self.drag_bar(y, grip)
    }

    fn drag_bar(&mut self, y: i32, grip: f32) -> Result<()> {
        if playlists::move_scrollbar(self.painter.height_at(y) - grip) {
            self.redraw_list()?;
        }
        Ok(())
    }

    /// Takes hold of the row at this spot. Says whether there was one to drag.
    fn hold_row(&mut self, x: i32, y: i32) -> bool {
        self.painter.mouse = Some((x, y));
        let Some(pointed) = self.painter.row_under_mouse() else {
            return false;
        };
        if !playlists::can_drag(pointed.item) {
            return false;
        }
        let height = self.painter.height_at(y);
        self.held_row = Some(HeldRow {
            item: pointed.item,
            start: height,
            now: height,
            has_moved: false,
        });
        unsafe { SetCapture(self.window) };
        true
    }

    /// Notices where you're moving the row. `drag_step` then moves it, once for
    /// each picture, as the mouse can move more often than that.
    fn move_row(&mut self, y: i32) -> Result<()> {
        let height = self.painter.height_at(y);
        let Some(held) = &mut self.held_row else {
            return Ok(());
        };
        held.now = height;
        if !held.has_moved {
            if (held.now - held.start).abs() < DRAG_AFTER {
                return Ok(());
            }
            held.has_moved = true;
            playlists::lift(held.item, held.start);
            self.painter.mouse = None; // don't light up the rows it passes
            playlists::put_away_message();
        }
        self.animate()
    }

    /// Moves the row you're holding to the mouse. Near the top or bottom of the
    /// list, this scrolls too. Says whether anything moved.
    fn drag_step(&mut self, seconds: f32) -> bool {
        let Some(held) = self.held_row.as_ref().filter(|held| held.has_moved) else {
            return false;
        };
        let top = playlists::LIST_TOP + DRAG_EDGE;
        let bottom = playlists::LIST_TOP + playlists::list_height() - DRAG_EDGE;
        // How far it's past one of those. In between, this is 0.
        let past = held.now - held.now.clamp(top, bottom);
        let has_scrolled =
            past != 0.0 && playlists::scroll_dragged(past * DRAG_SCROLL_SPEED * seconds);
        playlists::drag(held.now) || has_scrolled
    }

    /// Forgets about dragging, so the song carries on from where it was. The list
    /// and the volume stay where you dragged them to.
    fn cancel_drag(&mut self) -> Result<()> {
        self.is_turning = false;
        self.is_selecting = false;
        self.grip = None;
        if self.held_row.take().is_some() {
            playlists::stop_dragging();
            self.skip_click = true; // letting go now shouldn't open anything
            return self.animate();
        }
        if self.glide.as_ref().is_some_and(|glide| glide.is_held) {
            return self.stop_glide();
        }
        if self.painter.dragged.take().is_none() {
            return Ok(());
        }
        self.tell_bar(PANEL_CHANGED, 0)
    }
}

/// Scrolling with the middle button.
impl Panel {
    /// Starts scrolling with the middle button, or stops if you already were.
    fn middle_down(&mut self, x: i32, y: i32) -> Result<()> {
        if self.glide.is_some() {
            return self.stop_glide();
        }
        if playlists::close_menu() {
            return self.redraw_list();
        }
        let Some(place) = self.painter.on_list(x, y) else {
            return Ok(());
        };
        let is_dragging =
            self.grip.is_some() || self.painter.dragged.is_some() || self.held_row.is_some();
        if is_dragging || playlists::scrollbar().is_none() {
            return Ok(());
        }
        self.glide = Some(Glide {
            start: place.1,
            is_held: true,
            has_moved: false,
        });
        playlists::put_away_message();
        self.painter.list.anchor = Some(place);
        self.painter.mouse = None; // don't light up rows as they go past
        // Tell us when you let go, even if that's outside the panel.
        unsafe { SetCapture(self.window) };
        self.redraw_list()?;
        self.animate()
    }

    /// If you held the button down to scroll, letting go stops it. After a plain
    /// click it carries on, until you click again.
    fn middle_up(&mut self) -> Result<()> {
        let Some(glide) = &mut self.glide else {
            return Ok(());
        };
        glide.is_held = false;
        if glide.has_moved {
            return self.stop_glide();
        }
        Ok(())
    }

    /// Scrolls a little further, by how far the mouse is from where you clicked.
    /// Says whether the list moved.
    fn glide_step(&mut self, seconds: f32) -> Result<bool> {
        let Some(glide) = &mut self.glide else {
            return Ok(false);
        };
        let mut mouse = POINT::default();
        let mut window = RECT::default();
        unsafe {
            GetCursorPos(&mut mouse)?;
            GetWindowRect(self.window, &mut window)?;
        }
        let away = self.painter.height_at(mouse.y - window.top) - glide.start;
        // Below 0 means that the mouse hasn't gone far enough yet.
        let further = away.abs() - STILL_ZONE;
        if further <= 0.0 {
            return Ok(false);
        }
        glide.has_moved = true;
        let distance = further * GLIDE_SPEED * seconds;
        Ok(playlists::move_by(distance.copysign(away)))
    }

    fn stop_glide(&mut self) -> Result<()> {
        if self.glide.take().is_none() {
            return Ok(());
        }
        self.painter.list.anchor = None;
        self.redraw_list()
    }
}

/// Typing.
impl Panel {
    /// Whether the keyboard is for the text box right now.
    fn can_type(&self) -> bool {
        self.painter.list.is_typing && setup::shows_list() && !self.is_closing
    }

    /// Starts or stops sending what you type to the text box.
    fn set_typing(&mut self, is_typing: bool) -> Result<()> {
        if is_typing == self.painter.list.is_typing {
            return Ok(());
        }
        self.painter.list.is_typing = is_typing;
        self.half_letter = None;
        if is_typing {
            self.restart_blink();
        } else {
            let _ = unsafe { KillTimer(Some(self.window), BLINK_TIMER) };
        }
        self.redraw_list()
    }

    /// Shows the typing marker, and starts counting down to its next blink. Each
    /// key you press does this, so that it stays visible while you type.
    fn restart_blink(&mut self) {
        self.painter.list.is_marker_on = true;
        unsafe {
            // This speed is one of your Windows settings. You can also switch
            // blinking off there, and then this gives the highest number.
            let time = GetCaretBlinkTime();
            if time != 0 && time != u32::MAX {
                SetTimer(Some(self.window), BLINK_TIMER, time, None);
            }
        }
    }

    fn blink(&mut self) -> Result<()> {
        self.painter.list.is_marker_on = !self.painter.list.is_marker_on;
        self.redraw_list()
    }

    /// Puts the cursor where you clicked, and selects from there while you drag.
    /// Shift selects from where the cursor was, and a double click a whole word.
    fn click_text(&mut self, x: i32) -> Result<()> {
        let letter = self.painter.letter_at(x);
        let selects = is_down(VK_SHIFT);
        let time = unsafe { GetDoubleClickTime() } as u128;
        let is_double = (self.text_click.take())
            .is_some_and(|(when, last)| last == letter && when.elapsed().as_millis() < time);
        if is_double {
            self.skip_click = true;
            return self.edit_text(|| playlists::edit_text(|text| text.select_word(letter)));
        }
        self.text_click = Some((Instant::now(), letter));
        self.is_selecting = true;
        unsafe { SetCapture(self.window) };
        self.edit_text(|| playlists::edit_text(|text| text.go_to(letter, selects)))
    }

    /// Changes what you're typing, and shows that with the cursor visible.
    fn edit_text(&mut self, change: impl FnOnce()) -> Result<()> {
        change();
        self.restart_blink();
        self.redraw_list()
    }

    /// Puts what you type in the text box, or does what Enter is for.
    fn type_letter(&mut self, code: u16) -> Result<()> {
        if !self.can_type() {
            return Ok(());
        }
        self.stop_glide()?;
        self.restart_blink();
        match code {
            BACKSPACE => playlists::delete(Step::Left),
            CTRL_BACKSPACE => playlists::delete(Step::WordLeft),
            CTRL_A => playlists::edit_text(|text| text.select_all()),
            CTRL_C | CTRL_X => {
                let selected = playlists::selected_text();
                // With nothing selected, leave the clipboard as it is.
                if !selected.is_empty() {
                    clipboard::copy(&selected)?;
                    if code == CTRL_X {
                        playlists::delete(Step::Left);
                    }
                }
            }
            CTRL_V => {
                // If there's no text to paste, nothing happens.
                if let Ok(text) = clipboard::paste() {
                    playlists::insert(&text);
                }
            }
            ENTER => {
                let page = playlists::page();
                let was_renaming = playlists::renaming().is_some();
                if let Some(index) = playlists::press_enter() {
                    playlists::play(index, self.bar);
                }
                if playlists::page() != page || was_renaming {
                    return self.set_typing(false); // that text box has gone
                }
            }
            _ => {
                // Most letters come in one part, and emoji in two.
                let parts = [self.half_letter.take(), Some(code)];
                match char::decode_utf16(parts.into_iter().flatten()).last() {
                    Some(Ok(letter)) if !letter.is_control() => {
                        playlists::insert(&letter.to_string());
                    }
                    Some(Err(_)) => self.half_letter = Some(code),
                    _ => return Ok(()),
                }
            }
        }
        self.redraw_list()
    }

    /// Moves the cursor in the text, or deletes to the right of it.
    fn press_text_key(&mut self, key: VIRTUAL_KEY) -> Result<()> {
        if !self.can_type() {
            return Ok(());
        }
        let by_word = is_down(VK_CONTROL);
        let step = match key {
            VK_LEFT if by_word => Step::WordLeft,
            VK_LEFT => Step::Left,
            VK_RIGHT | VK_DELETE if by_word => Step::WordRight,
            VK_HOME => Step::Start,
            VK_END => Step::End,
            _ => Step::Right,
        };
        self.edit_text(|| match key {
            VK_DELETE => playlists::delete(step),
            _ => playlists::edit_text(|text| text.step(step, is_down(VK_SHIFT))),
        })
    }

    /// Moves the selection with the up and down arrows.
    fn press_arrow(&mut self, down: bool) -> Result<()> {
        if !self.can_type() {
            return Ok(());
        }
        self.stop_glide()?;
        playlists::select_next(down);
        self.redraw_list()?;
        self.animate()
    }

    /// Keeps the name you were giving a folder in the list, if you were.
    fn keep_name(&mut self) -> Result<()> {
        if playlists::stop_renaming(true) {
            self.set_typing(false)?;
        }
        Ok(())
    }

    /// Escape undoes one thing at a time: a drag or glide, then typing, then
    /// another page, then the filter. With nothing left, it closes the panel.
    fn escape(&mut self) -> Result<()> {
        if self.glide.is_some() {
            return self.stop_glide();
        }
        let is_dragging = self.painter.dragged.is_some() || self.is_turning;
        if is_dragging || self.grip.is_some() || self.held_row.is_some() {
            return self.cancel_drag();
        }
        if playlists::close_menu() {
            return self.redraw_list();
        }
        if playlists::stop_renaming(false) {
            return self.set_typing(false);
        }
        if self.painter.list.is_typing {
            // A folder's name stays, so that you don't lose it by accident.
            if playlists::page() == Page::List {
                playlists::clear_text();
            }
            return self.set_typing(false);
        }
        if setup::go_back() {
            return self.tell_bar(PANEL_CHANGED, 0);
        }
        if playlists::go_back() || playlists::clear_text() {
            return self.redraw_list();
        }
        self.close()
    }
}

/// The playlists' side, and updating.
impl Panel {
    /// Slides the playlists out, or back in if they're already out.
    fn toggle_side(&mut self) -> Result<()> {
        let opens = !self.painter.side_open;
        if opens {
            setup::opened(self.bar);
        } else {
            playlists::start_over();
            setup::close_settings();
        }
        report(settings::save_playlists_open(opens));
        self.slide_side(opens)
    }

    fn slide_side(&mut self, opens: bool) -> Result<()> {
        self.painter.side_open = opens;
        // Do the slow part before the slide begins, so that it starts smoothly.
        self.painter.keep_side_picture()?;
        // The button looks different now.
        self.tell_bar(PANEL_CHANGED, 0)?;
        self.animate()
    }

    /// Whether the setup steps are showing. You need to read them while you're
    /// using your browser, so the panel stays open for that.
    fn is_setting_up(&self) -> bool {
        self.painter.side_open && setup::is_busy()
    }

    /// Shows the page for updating, and slides it out if it's hidden. That doesn't
    /// count as opening your playlists, so we don't remember it.
    fn show_update(&mut self) -> Result<()> {
        setup::press(Press::OpenSettings, self.bar);
        self.painter.pointed = None;
        if self.painter.side_open {
            return self.tell_bar(PANEL_CHANGED, 0);
        }
        self.slide_side(true)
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

/// Whether you're holding a key down.
fn is_down(key: VIRTUAL_KEY) -> bool {
    // The number is negative while it's down.
    unsafe { GetKeyState(key.0 as i32) < 0 }
}

/// Whether the mouse is on the panel's text box. Says no if the panel is busy.
fn is_on_text_box() -> bool {
    PANEL.with(|panel| {
        let panel = panel.try_borrow();
        panel.is_ok_and(|panel| panel.as_ref().is_some_and(Panel::is_mouse_on_text))
    })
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
                handle_waiting_input();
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
            // Windows asks which cursor to show. On the text box that's the one for
            // text, and everywhere else it's the arrow that Windows picks itself.
            WM_SETCURSOR if lparam.0 as u16 as u32 == HTCLIENT && is_on_text_box() => {
                if let Ok(cursor) = LoadCursorW(None, IDC_IBEAM) {
                    SetCursor(Some(cursor));
                }
                LRESULT(1) // means "done, don't change it"
            }
            WM_MOUSELEAVE => {
                with_panel(Panel::mouse_left);
                LRESULT(0)
            }
            WM_TIMER => {
                with_panel(match wparam.0 {
                    BLINK_TIMER => Panel::blink,
                    WAVE_TIMER => Panel::wave_step,
                    _ => Panel::fade,
                });
                LRESULT(0)
            }
            WM_MOUSEWHEEL => {
                // The second 16 bits say how far it turned: 120 for each notch.
                let turned = (wparam.0 >> 16) as i16;
                with_panel(|panel| panel.turn_wheel(turned as f32 / 120.0));
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                with_panel(|panel| panel.mouse_down(mouse_x(lparam), mouse_y(lparam)));
                LRESULT(0)
            }
            WM_MBUTTONDOWN => {
                with_panel(|panel| panel.middle_down(mouse_x(lparam), mouse_y(lparam)));
                LRESULT(0)
            }
            WM_MBUTTONUP => {
                with_panel(Panel::middle_up);
                let _ = ReleaseCapture();
                LRESULT(0)
            }
            WM_RBUTTONDOWN => {
                with_panel(|panel| panel.right_click(mouse_x(lparam), mouse_y(lparam)));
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
            WM_KEYDOWN if wparam.0 == VK_UP.0 as usize || wparam.0 == VK_DOWN.0 as usize => {
                let is_down = wparam.0 == VK_DOWN.0 as usize;
                with_panel(|panel| panel.press_arrow(is_down));
                LRESULT(0)
            }
            WM_KEYDOWN
                if matches!(
                    VIRTUAL_KEY(wparam.0 as u16),
                    VK_LEFT | VK_RIGHT | VK_HOME | VK_END | VK_DELETE
                ) =>
            {
                with_panel(|panel| panel.press_text_key(VIRTUAL_KEY(wparam.0 as u16)));
                LRESULT(0)
            }
            WM_CHAR => {
                with_panel(|panel| panel.type_letter(wparam.0 as u16));
                LRESULT(0)
            }
            // Let Windows deal with everything else in its usual way.
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}
