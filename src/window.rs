// The bar on screen, attached to the taskbar. This file makes the window and
// reacts to events. The drawing itself is in paint.rs.
//
// Windows' own functions can't promise Rust that they're being used correctly,
// so each call has to sit inside `unsafe`. It means "Rust can't check this
// part, so we have to be careful here", not that it's dangerous.

use std::cell::{Cell, RefCell};
use std::time::Instant;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::Shell::{
    QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, EVENT_OBJECT_LOCATIONCHANGE, FindWindowExW,
    FindWindowW, GWL_STYLE, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId, HWND_TOP,
    IDC_ARROW, KillTimer, LoadCursorW, MA_NOACTIVATE, OBJID_WINDOW, PostMessageW, RegisterClassW,
    SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SetForegroundWindow, SetParent, SetTimer, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, WINEVENT_OUTOFCONTEXT, WM_APP, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_TIMER, WNDCLASSW, WS_CHILD,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{PCWSTR, Result, w};

use crate::app::{handle_waiting_input, report};
use crate::buttons::{Button, FADE_SECONDS, fade_buttons};
use crate::media::{Action, NowPlaying, Progress};
use crate::paint::{BUTTONS, Change, Motion, Painter};
use crate::panel;
use crate::panel_paint::PANEL_BUTTONS;
use crate::playlists;
use crate::setup;
use crate::source;
use crate::volume;
use crate::worker::{News, Worker};

// Our own message, sent when the worker has news about the song. Windows keeps
// the numbers from WM_APP upwards free for apps to use.
const SONG_CHANGED: u32 = WM_APP;
const ICONS_MOVED: u32 = WM_APP + 1;
// The bar sends itself this one, to do the next step of a slide.
const NEXT_FRAME: u32 = WM_APP + 2;
// The panel sends us these: a button of its was pressed, or it needs drawing.
pub const PANEL_PRESSED: u32 = WM_APP + 3;
pub const PANEL_CHANGED: u32 = WM_APP + 4;
// Or its progress line was dragged to a new place.
pub const PANEL_DRAGGED: u32 = WM_APP + 5;
// There's news about your Spotify account.
pub const ACCOUNT_NEWS: u32 = WM_APP + 6;

// Windows' message for "the mouse has left".
pub const WM_MOUSELEAVE: u32 = 0x02A3;

/// What text that's too long is doing.
#[derive(Clone, Copy, PartialEq)]
enum Scroll {
    Still,
    /// About to move, once the timer goes off.
    Waiting,
    /// Moving, since this moment.
    Moving(Instant),
}

/// The bar's opening animation, which plays once when it appears.
#[derive(Clone, Copy, PartialEq)]
enum Opening {
    /// We don't know the song yet, and it looks better if that's there.
    Waiting,
    /// Going, since this moment.
    Moving(Instant),
    Done,
}

/// Where the bar goes, counted from the taskbar's own top left corner.
struct Spot {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

/// A slide that's happening now: where it began, where it's going, and when it
/// started.
struct Slide {
    from: i32,
    to: i32,
    start: Instant,
}

/// One song making way for another.
struct SongChange {
    start: Instant,
    backwards: bool,
    old_scroll: f32,
}

impl SongChange {
    /// How far along it is, from 0 to 1.
    fn done(&self) -> f32 {
        (self.start.elapsed().as_secs_f32() / CHANGE_SECONDS).min(1.0)
    }
}

/// What the bar remembers while it's open.
struct Bar {
    window: HWND,
    taskbar: HWND,
    painter: Painter,
    song: Option<NowPlaying>,
    progress: Option<Progress>,
    // How far along the taskbar the bar is.
    x: i32,
    opening: Opening,
    slide: Option<Slide>,
    change: Option<SongChange>,
    // When you last pressed the previous button.
    went_back: Option<Instant>,
    // Whether there's a NEXT_FRAME message on its way to us.
    is_animating: bool,
    // Talks to Spotify for us, so that the bar never has to wait.
    worker: Worker,
    // The button under the mouse, if there is one.
    hovered: Option<Button>,
    // How lit up each button is, from 0 (plain) to 1 (solid block).
    glow: [f32; BUTTONS.len()],
    last_frame: Instant,
    scroll: Scroll,
    // Whether the mouse is on the bar, but not on a button.
    on_text: bool,
    // Never read, but Windows stops telling us about the icons without it.
    _follow: Follow,
    // The window you were using before the mouse reached the bar.
    last_used: HWND,
}

thread_local! {
    // Windows calls `handle_message` for us, so we can't hand it the bar
    // directly. We keep it here, where that function can reach it.
    static BAR: RefCell<Option<Bar>> = const { RefCell::new(None) };

    // The icons by the clock, and the bar to tell when they move.
    static FOLLOWING: Cell<Option<(HWND, HWND)>> = const { Cell::new(None) };
}

// Sizes at 100% display scaling. They're scaled up for sharper screens.
pub const BAR_WIDTH: i32 = 412;
const HEIGHT: i32 = 40;
const GAP: i32 = 8;

// Our number for the fade's timer, and how often to ask for it to go off.
const FADE_TIMER: usize = 1;
pub const FADE_TIMER_MS: u32 = 10;

/// How fast long text scrolls, in pixels per second.
const SCROLL_SPEED: f32 = 40.0;
const SCROLL_TIMER: usize = 2;
const SCROLL_TIMER_MS: u32 = 10;
// How long to wait before scrolling, for a new song and for the mouse.
const NEW_SONG_DELAY_MS: u32 = 2000;
const MOUSE_DELAY_MS: u32 = 300;
/// How long to rest before scrolling the same song again.
const SCROLL_REST_MS: u32 = 5000;

// How often to move the progress line along.
const PROGRESS_TIMER: usize = 3;
const PROGRESS_TIMER_MS: u32 = 1000;

// The longest that the bar waits for a song before it opens anyway.
const OPEN_TIMER: usize = 4;
const OPEN_TIMER_MS: u32 = 600;
/// How long the bar takes to open.
const OPEN_SECONDS: f32 = 0.45;

/// How long the bar takes to slide to a new place.
const SLIDE_SECONDS: f32 = 0.2;
/// How long a song takes to make way for the next one.
const CHANGE_SECONDS: f32 = 0.25;
/// How soon after pressing previous a new song counts as the previous one.
const BACK_SECONDS: f32 = 2.0;

/// Puts the bar on the taskbar.
pub fn open_bar() -> Result<()> {
    unsafe {
        // Describe our kind of window, and say who handles its messages.
        let instance = GetModuleHandleW(PCWSTR::null())?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(handle_message),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("OffbeatBar"),
            ..Default::default()
        };
        RegisterClassW(&class);

        let taskbar = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null())?;
        let window = CreateWindowExW(
            // Stay out of Alt+Tab, and never take focus from a game. LAYERED
            // means we give Windows a finished picture to show.
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.lpszClassName,
            w!("Offbeat"),
            // A plain rectangle with no title bar or border.
            WS_POPUP,
            0,
            0,
            BAR_WIDTH,
            HEIGHT,
            None,
            None,
            Some(instance),
            None,
        )?;

        let attached = attach(window, taskbar);
        if attached.is_err() {
            // Don't leave a half-finished bar behind.
            let _ = DestroyWindow(window);
        }
        attached
    }
}

/// Makes the window part of the taskbar, and fills it in.
fn attach(window: HWND, taskbar: HWND) -> Result<()> {
    unsafe {
        // Being part of the taskbar means the bar goes wherever the taskbar
        // goes, and is covered by anything that covers it.
        SetWindowLongPtrW(window, GWL_STYLE, WS_CHILD.0 as isize);
        SetParent(window, Some(taskbar))?;
        let spot = find_spot(taskbar)?;
        move_to(window, &spot)?;

        let mut bar = Bar {
            window,
            taskbar,
            painter: Painter::new(window)?,
            song: None,
            progress: None,
            x: spot.x,
            opening: Opening::Waiting,
            slide: None,
            change: None,
            went_back: None,
            is_animating: false,
            worker: Worker::start(notifier(window, SONG_CHANGED)),
            hovered: None,
            glow: [0.0; BUTTONS.len()],
            last_frame: Instant::now(),
            scroll: Scroll::Still,
            on_text: false,
            _follow: Follow::start(taskbar, window)?,
            last_used: HWND::default(),
        };
        bar.painter.opened = 0.0;
        bar.paint()?;
        SetTimer(Some(window), OPEN_TIMER, OPEN_TIMER_MS, None);
        BAR.set(Some(bar));
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
    }
    Ok(())
}

/// Takes the bar off the taskbar, if it's there.
pub fn close_bar() {
    panel::close_now();
    if let Some(bar) = BAR.take() {
        // This fails if the taskbar already took the bar with it. That's fine.
        let _ = unsafe { DestroyWindow(bar.window) };
    }
}

/// Finds the part of the taskbar that holds the clock and small icons.
fn find_icons(taskbar: HWND) -> Result<HWND> {
    unsafe { FindWindowExW(Some(taskbar), None, w!("TrayNotifyWnd"), PCWSTR::null()) }
}

/// Works out where the bar goes: just left of the clock and small icons.
fn find_spot(taskbar: HWND) -> Result<Spot> {
    unsafe {
        // 96 means 100% scaling, 144 means 150%, and so on.
        let dpi = GetDpiForWindow(taskbar) as i32;
        let scale = |size: i32| size * dpi / 96;

        let mut whole = RECT::default();
        GetWindowRect(taskbar, &mut whole)?;
        let mut corner = RECT::default();
        GetWindowRect(find_icons(taskbar)?, &mut corner)?;

        Ok(Spot {
            x: corner.left - whole.left - scale(BAR_WIDTH + GAP),
            y: (whole.bottom - whole.top - scale(HEIGHT)) / 2,
            width: scale(BAR_WIDTH),
            height: scale(HEIGHT),
        })
    }
}

fn move_to(window: HWND, spot: &Spot) -> Result<()> {
    unsafe {
        SetWindowPos(
            window,
            Some(HWND_TOP),
            spot.x,
            spot.y,
            spot.width,
            spot.height,
            SWP_NOACTIVATE,
        )
    }
}

/// Asks Windows to tell us whenever the icons by the clock move, for example
/// when a new one appears. It stops when this is dropped.
struct Follow(HWINEVENTHOOK);

impl Follow {
    fn start(taskbar: HWND, bar: HWND) -> Result<Follow> {
        unsafe {
            let icons = find_icons(taskbar)?;
            FOLLOWING.set(Some((icons, bar)));
            // Only listen to the part of Windows that runs the taskbar, so we
            // aren't woken up by every other window that moves.
            let mut process = 0;
            let thread = GetWindowThreadProcessId(icons, Some(&mut process));
            Ok(Follow(SetWinEventHook(
                EVENT_OBJECT_LOCATIONCHANGE,
                EVENT_OBJECT_LOCATIONCHANGE,
                None,
                Some(something_moved),
                process,
                thread,
                WINEVENT_OUTOFCONTEXT,
            )))
        }
    }
}

impl Drop for Follow {
    fn drop(&mut self) {
        let _ = unsafe { UnhookWinEvent(self.0) };
    }
}

/// Windows calls this when something on the taskbar moves.
extern "system" fn something_moved(
    _hook: HWINEVENTHOOK,
    _event: u32,
    moved: HWND,
    part: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    // The bar might be busy right now, so leave it a message instead.
    if let Some((icons, bar)) = FOLLOWING.get()
        && moved == icons
        && part == OBJID_WINDOW.0
    {
        let _ = unsafe { PostMessageW(Some(bar), ICONS_MOVED, WPARAM(0), LPARAM(0)) };
    }
}

impl Bar {
    /// Collects the worker's news, and redraws the bar if there is any.
    fn refresh(&mut self) -> Result<()> {
        let news = self.worker.news();
        if news.is_empty() {
            return Ok(());
        }
        let mut is_new_song = false;
        for item in news {
            match item {
                News::Song(song) => {
                    self.change_song(song)?;
                    is_new_song = true;
                }
                News::Progress(progress) => self.progress = progress,
            }
        }
        if is_new_song {
            self.open()?;
        }
        // Don't spend anything on moving parts while a game has the screen.
        // Spotify sends news every few seconds, so they soon start again.
        if is_fullscreen() {
            // Still draw a new song once, so it's right when the game closes.
            return if is_new_song { self.paint() } else { Ok(()) };
        }
        if self.is_playing() {
            unsafe { SetTimer(Some(self.window), PROGRESS_TIMER, PROGRESS_TIMER_MS, None) };
            if self.scroll == Scroll::Still {
                self.start_scroll(SCROLL_REST_MS)?;
            }
        }
        if self.change.is_some() {
            return self.animate();
        }
        self.paint()
    }

    /// Starts the opening animation, unless that has already happened. The timer
    /// keeps calling this until the bar is open, so it can't get stuck halfway.
    fn open(&mut self) -> Result<()> {
        match self.opening {
            Opening::Waiting => {}
            Opening::Moving(_) => return self.animate(),
            Opening::Done => return Ok(()),
        }
        // Nobody can see it behind a game, so be ready straight away.
        if is_fullscreen() {
            return self.finish_opening();
        }
        // Draw the song first, as the steps only show more and more of that.
        self.paint()?;
        self.opening = Opening::Moving(Instant::now());
        self.animate()
    }

    fn open_step(&mut self, start: Instant) -> Result<()> {
        let done = (start.elapsed().as_secs_f32() / OPEN_SECONDS).min(1.0);
        // Start quickly and slow down towards the end, like the other slides.
        self.painter.opened = 1.0 - (1.0 - done).powi(3);
        if done == 1.0 {
            return self.finish_opening();
        }
        self.painter.show()
    }

    fn finish_opening(&mut self) -> Result<()> {
        let _ = unsafe { KillTimer(Some(self.window), OPEN_TIMER) };
        self.opening = Opening::Done;
        self.painter.opened = 1.0;
        self.paint()
    }

    fn change_song(&mut self, song: Option<NowPlaying>) -> Result<()> {
        let text = |song: &Option<NowPlaying>| {
            let song = song.as_ref()?;
            Some((song.title.clone(), song.artist.clone()))
        };
        let is_new = text(&song) != text(&self.song);
        if is_new {
            self.start_change(song.is_some());
        }
        self.song = song;
        // Without its cover, the bar is still useful, so carry on.
        report(self.load_song());
        if is_new {
            self.stop_scroll();
            self.start_scroll(NEW_SONG_DELAY_MS)?;
        }
        Ok(())
    }

    /// Gets ready to slide from the current song to a new one.
    fn start_change(&mut self, has_new_song: bool) {
        // Spotify doesn't say which way it went, so go by the last button used.
        let went_back = self.went_back.take();
        let backwards = went_back.is_some_and(|when| when.elapsed().as_secs_f32() < BACK_SECONDS);

        if self.song.is_none() || !has_new_song || is_fullscreen() {
            self.change = None;
            self.painter.forget_old_song();
            panel::forget_old_song();
            return;
        }
        // If you skip again while the old song is still leaving, let it carry on.
        // The newest song will be the one that comes in.
        if self
            .change
            .as_ref()
            .is_some_and(|change| change.done() < 0.5)
        {
            return;
        }
        self.change = Some(SongChange {
            start: Instant::now(),
            backwards,
            old_scroll: self.scrolled(),
        });
        self.painter.keep_old_song();
        panel::keep_old_song();
    }

    fn change_step(&mut self) -> Result<()> {
        if self
            .change
            .as_ref()
            .is_some_and(|change| change.done() == 1.0)
        {
            self.change = None;
            self.painter.forget_old_song();
            panel::forget_old_song();
        }
        self.paint()
    }

    /// Starts the steps below, unless they're already running.
    fn animate(&mut self) -> Result<()> {
        if self.is_animating {
            return Ok(());
        }
        self.next_frame()
    }

    /// Does one step of whatever is sliding, once each time the screen refreshes.
    fn next_frame(&mut self) -> Result<()> {
        self.is_animating = false;
        if let Opening::Moving(start) = self.opening {
            self.open_step(start)?;
        }
        if self.slide.is_some() {
            self.slide_step()?;
        }
        if self.change.is_some() {
            self.change_step()?;
        }
        let is_opening = matches!(self.opening, Opening::Moving(_));
        if self.slide.is_none() && self.change.is_none() && !is_opening {
            return Ok(());
        }
        unsafe {
            // Wait for the screen to show this step, which takes a few thousandths
            // of a second, then ask for the next one.
            DwmFlush()?;
            PostMessageW(Some(self.window), NEXT_FRAME, WPARAM(0), LPARAM(0))?;
        }
        self.is_animating = true;
        Ok(())
    }

    fn is_playing(&self) -> bool {
        self.song.as_ref().is_some_and(|song| song.is_playing)
    }

    /// Moves the progress line along, once a second while a song is playing.
    fn progress_step(&mut self) -> Result<()> {
        if !self.is_playing() || is_fullscreen() {
            return unsafe { KillTimer(Some(self.window), PROGRESS_TIMER) };
        }
        self.paint()
    }

    /// Starts sliding to our new place, now that the icons have moved.
    fn start_slide(&mut self) -> Result<()> {
        let spot = find_spot(self.taskbar)?;
        // Nobody can see the bar behind a game, so go straight there.
        if spot.x == self.x || is_fullscreen() {
            self.slide = None;
            self.x = spot.x;
            return move_to(self.window, &spot);
        }
        // Windows can mention the same move several times. Only start again if
        // we're going somewhere new.
        if self.slide.as_ref().is_none_or(|slide| slide.to != spot.x) {
            self.slide = Some(Slide {
                from: self.x,
                to: spot.x,
                start: Instant::now(),
            });
        }
        self.animate()
    }

    /// Moves the bar a little further. This only moves the picture that Windows
    /// already has, so nothing is redrawn.
    fn slide_step(&mut self) -> Result<()> {
        let Some(slide) = &self.slide else {
            return Ok(());
        };
        let done = (slide.start.elapsed().as_secs_f32() / SLIDE_SECONDS).min(1.0);
        // Start quickly and slow down towards the end, which looks smoother.
        let eased = 1.0 - (1.0 - done).powi(3);
        let distance = (slide.to - slide.from) as f32;

        let mut spot = find_spot(self.taskbar)?;
        spot.x = slide.from + (distance * eased).round() as i32;
        self.x = spot.x;
        move_to(self.window, &spot)?;
        panel::follow_bar();

        if done == 1.0 {
            self.slide = None;
        }
        Ok(())
    }
    /// Scrolls the title and artist round once, after a short wait. Does nothing
    /// if they both fit, or are already moving.
    fn start_scroll(&mut self, delay_ms: u32) -> Result<()> {
        let is_moving = matches!(self.scroll, Scroll::Moving(_));
        if !is_moving && self.scroll_distance().is_some() {
            self.scroll = Scroll::Waiting;
            unsafe { SetTimer(Some(self.window), SCROLL_TIMER, delay_ms, None) };
        }
        Ok(())
    }

    fn stop_scroll(&mut self) {
        if self.scroll != Scroll::Still {
            self.scroll = Scroll::Still;
            let _ = unsafe { KillTimer(Some(self.window), SCROLL_TIMER) };
        }
    }

    /// Runs each time the scroll's timer goes off.
    fn scroll_step(&mut self) -> Result<()> {
        if self.scroll == Scroll::Waiting {
            if is_fullscreen() {
                self.stop_scroll();
                return Ok(());
            }
            // The wait is over, so start moving, with a much quicker timer.
            self.scroll = Scroll::Moving(Instant::now());
            unsafe { SetTimer(Some(self.window), SCROLL_TIMER, SCROLL_TIMER_MS, None) };
        }
        let distance = self.scroll_distance();
        // Once both lines have gone all the way round, rest, then go again.
        if self.scrolled() >= distance.unwrap_or_default() {
            self.stop_scroll();
            if self.is_playing() {
                self.start_scroll(SCROLL_REST_MS)?;
            }
        }
        self.paint()
    }

    /// How far the text has to scroll, on the bar or in the panel, whichever is
    /// longer. `None` means that it all fits.
    fn scroll_distance(&self) -> Option<f32> {
        let (bar, panel) = (self.painter.scroll_distance(), panel::scroll_distance());
        if bar > panel { bar } else { panel }
    }

    /// How far the text has moved so far.
    fn scrolled(&self) -> f32 {
        match self.scroll {
            Scroll::Moving(start) => start.elapsed().as_secs_f32() * SCROLL_SPEED,
            _ => 0.0,
        }
    }

    /// Gives the painter the current song, to get it ready for drawing.
    fn load_song(&mut self) -> Result<()> {
        panel::set_song(self.song.as_ref());
        self.painter.set_song(self.song.as_ref())
    }

    /// Finds the button at this spot. There are none while nothing is playing.
    fn button_at(&self, x: i32) -> Option<Button> {
        self.song.as_ref()?;
        self.painter.button_at(x)
    }

    /// Reacts to the mouse moving over the bar.
    fn mouse_moved(&mut self, x: i32) -> Result<()> {
        self.remember_focus();
        let button = self.button_at(x);
        let was_on_text = self.on_text;
        self.on_text = button.is_none();

        if self.on_text && !was_on_text {
            ask_about_leaving(self.window)?;
            self.start_scroll(MOUSE_DELAY_MS)?;
        }
        self.hover(button)
    }

    fn mouse_left(&mut self) -> Result<()> {
        self.on_text = false;
        self.hover(None)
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

        let finished = fade_buttons(&mut self.glow, &BUTTONS, self.hovered, step);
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

    /// Presses the button at this spot. Anywhere else opens the panel.
    fn click(&mut self, x: i32) -> Result<()> {
        if let Some(button) = self.button_at(x) {
            self.press(button);
            return Ok(());
        }
        let song = self.song.as_ref();
        panel::toggle(self.window, self.taskbar, self.last_used, song)?;
        self.remember_focus(); // it has just changed
        self.start_scroll(NEW_SONG_DELAY_MS)?;
        self.paint()
    }

    /// Does what a button is for, whether it's on the bar or in the panel.
    fn press(&mut self, button: Button) {
        // Remember which way we're going, for when the new song arrives.
        match button {
            Button::Previous => self.went_back = Some(Instant::now()),
            Button::Next => self.went_back = None,
            _ => {}
        }
        if let Some(action) = button.action() {
            self.worker.ask(action);
        }
    }

    /// Jumps to another part of the song. `share` is how far through, from 0 to 1.
    fn jump(&mut self, share: f32) -> Result<()> {
        if let Some(progress) = &self.progress {
            let progress = progress.jump(share);
            self.worker.ask(Action::JumpTo(progress.position));
            // Show it straight away, instead of waiting for Spotify to agree.
            self.progress = Some(progress);
        }
        self.paint()
    }

    fn paint(&mut self) -> Result<()> {
        let is_playing = self.is_playing();
        let motion = Motion {
            glow: self.glow,
            scroll: self.scrolled(),
            progress: self.progress.map(|progress| progress.now(is_playing)),
            change: self.change.as_ref().map(|change| Change {
                done: change.done(),
                backwards: change.backwards,
                old_scroll: change.old_scroll,
            }),
        };
        if self.painter.draw(self.song.as_ref(), &motion).is_err() {
            // Windows can take the canvas away, so make a new one and retry.
            let opened = self.painter.opened;
            self.painter = Painter::new(self.window)?;
            self.painter.opened = opened;
            report(self.load_song());
            self.painter.draw(self.song.as_ref(), &motion)?;
        }
        panel::draw(&motion);
        Ok(())
    }
}

/// Checks whether a game, video or presentation is filling the screen.
pub fn is_fullscreen() -> bool {
    let state = unsafe { SHQueryUserNotificationState() };
    state.is_ok_and(|state| {
        [
            QUNS_BUSY,
            QUNS_RUNNING_D3D_FULL_SCREEN,
            QUNS_PRESENTATION_MODE,
        ]
        .contains(&state)
    })
}

/// Makes a function that sends `message` to the bar. The worker runs it on its own
/// thread, and Windows passes the message safely to the one that draws.
pub fn notifier(window: HWND, message: u32) -> impl Fn() + Send + 'static {
    let address = window.0 as isize;
    move || unsafe {
        let window = HWND(address as *mut _);
        let _ = PostMessageW(Some(window), message, WPARAM(0), LPARAM(0));
    }
}

/// Draws the bar and panel again, if something on them has changed.
pub fn repaint_bar() {
    with_bar(Bar::paint);
}

/// Draws the bar again after you've changed Windows' colours.
pub fn recolor_bar() {
    with_bar(|bar| {
        bar.painter.update_colors();
        bar.paint()
    });
}

/// Runs `action` on the bar, if it's open.
fn with_bar(action: impl FnOnce(&mut Bar) -> Result<()>) {
    BAR.with_borrow_mut(|bar| {
        if let Some(bar) = bar {
            report(action(bar));
        }
    });
}

/// Asks Windows to tell `window` when the mouse leaves it.
pub fn ask_about_leaving(window: HWND) -> Result<()> {
    let mut request = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: window,
        ..Default::default()
    };
    unsafe { TrackMouseEvent(&mut request) }
}

/// Windows packs the mouse's x and y into one number. x is the first 16 bits.
pub fn mouse_x(lparam: LPARAM) -> i32 {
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
            ICONS_MOVED => {
                with_bar(Bar::start_slide);
                LRESULT(0)
            }
            NEXT_FRAME => {
                handle_waiting_input();
                with_bar(Bar::next_frame);
                LRESULT(0)
            }
            PANEL_PRESSED => {
                // `get` gives `None` if the number isn't one of ours.
                if let Some(button) = PANEL_BUTTONS.get(wparam.0) {
                    with_bar(|bar| {
                        bar.press(*button);
                        Ok(())
                    });
                }
                LRESULT(0)
            }
            PANEL_DRAGGED => {
                // Turns the number back into what the panel's `drop_line` sent.
                with_bar(|bar| bar.jump(f32::from_bits(wparam.0 as u32)));
                LRESULT(0)
            }
            ACCOUNT_NEWS => {
                setup::receive(window);
                playlists::receive();
                volume::receive();
                source::receive();
                with_bar(Bar::paint);
                LRESULT(0)
            }
            PANEL_CHANGED => {
                with_bar(Bar::paint);
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                with_bar(|bar| bar.mouse_moved(mouse_x(lparam)));
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                with_bar(Bar::mouse_left);
                LRESULT(0)
            }
            // `wparam` says which of our timers went off.
            WM_TIMER => {
                with_bar(match wparam.0 {
                    SCROLL_TIMER => Bar::scroll_step,
                    PROGRESS_TIMER => Bar::progress_step,
                    OPEN_TIMER => Bar::open,
                    _ => Bar::fade,
                });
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
                with_bar(|bar| bar.click(mouse_x(lparam)));
                LRESULT(0)
            }
            // Don't make the bar or the taskbar the active window when clicked.
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            // Right-clicking does nothing. Without this line, the click would be
            // passed on to the taskbar.
            WM_RBUTTONUP => LRESULT(0),
            // Let Windows deal with everything else in its usual way.
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}
