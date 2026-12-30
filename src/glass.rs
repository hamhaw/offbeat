// The blurred glass behind the panel, for the Acrylic theme.
//
// Windows only blurs behind an ordinary window, and the panel is a see-through
// picture instead. So this is an empty window that stays right behind it.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_SYSTEMBACKDROP_TYPE, DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
    DWMWINDOWATTRIBUTE, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_HWNDPARENT, MINMAXINFO, RegisterClassW,
    SWP_FRAMECHANGED, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SWP_SHOWWINDOW, SetWindowLongPtrW, SetWindowPos, WM_ERASEBKGND, WM_GETMINMAXINFO,
    WM_NCACTIVATE, WM_NCCALCSIZE, WNDCLASSW, WS_CAPTION, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, Result, w};

use crate::settings;

pub struct Glass {
    window: HWND,
    panel: HWND,
    // Where it is now, or `None` while it's hidden.
    place: Option<RECT>,
}

impl Glass {
    /// Makes the glass for this panel, not visible yet. Gives back `None` if you use
    /// the Classic theme. The same goes if Windows can't blur, because you've turned
    /// its transparency off or it's too old. The panel is solid then.
    pub fn for_panel(panel: HWND) -> Option<Glass> {
        if settings::is_classic() || !settings::allows_transparency() {
            return None;
        }
        Glass::new(panel).ok()
    }

    fn new(panel: HWND) -> Result<Glass> {
        unsafe {
            let instance = GetModuleHandleW(PCWSTR::null())?.into();
            let class = WNDCLASSW {
                lpfnWndProc: Some(handle_message),
                hInstance: instance,
                lpszClassName: w!("OffbeatGlass"),
                ..Default::default()
            };
            // Does nothing if we've made one before.
            RegisterClassW(&class);
            let window = CreateWindowExW(
                // NOREDIRECTIONBITMAP saves memory, as we never draw anything in it.
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP,
                class.lpszClassName,
                w!("Offbeat glass"),
                // Without a title bar there's no blur. `handle_message` hides it.
                WS_POPUP | WS_CAPTION,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(instance),
                None,
            )?;
            // From here on, dropping this closes the window, even if a step fails.
            let glass = Glass {
                window,
                panel,
                place: None,
            };
            set(window, DWMWA_USE_IMMERSIVE_DARK_MODE, 1)?;
            set(window, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND.0)?;
            // This is what Windows calls Acrylic.
            let DWM_SYSTEMBACKDROP_TYPE(acrylic) = DWMSBT_TRANSIENTWINDOW;
            set(window, DWMWA_SYSTEMBACKDROP_TYPE, acrylic)?;
            // -1 means the whole window.
            let everywhere = MARGINS {
                cxLeftWidth: -1,
                cxRightWidth: -1,
                cyTopHeight: -1,
                cyBottomHeight: -1,
            };
            DwmExtendFrameIntoClientArea(window, &everywhere)?;
            let only_frame =
                SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
            SetWindowPos(window, None, 0, 0, 0, 0, only_frame)?;
            // Windows only blurs behind the window you're using, so say it's that one.
            DefWindowProcW(window, WM_NCACTIVATE, WPARAM(1), LPARAM(0));
            // A window always stays in front of its owner.
            SetWindowLongPtrW(panel, GWLP_HWNDPARENT, window.0 as isize);
            Ok(glass)
        }
    }

    /// Moves the glass here, in real pixels. `None` hides it.
    pub fn move_to(&mut self, place: Option<RECT>) -> Result<()> {
        if place == self.place {
            return Ok(());
        }
        let was_hidden = self.place.is_none();
        self.place = place;
        unsafe {
            let Some(place) = place else {
                let hide = SWP_HIDEWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
                return SetWindowPos(self.window, None, 0, 0, 0, 0, hide);
            };
            let (width, height) = (place.right - place.left, place.bottom - place.top);
            let flags = if was_hidden {
                SWP_SHOWWINDOW | SWP_NOACTIVATE
            } else {
                SWP_NOZORDER | SWP_NOACTIVATE
            };
            // Naming the panel here puts the glass right behind it.
            let behind = Some(self.panel);
            SetWindowPos(
                self.window,
                behind,
                place.left,
                place.top,
                width,
                height,
                flags,
            )
        }
    }
}

impl Drop for Glass {
    fn drop(&mut self) {
        unsafe {
            // Closing an owner would close the panel too.
            SetWindowLongPtrW(self.panel, GWLP_HWNDPARENT, 0);
            let _ = DestroyWindow(self.window);
        }
    }
}

fn set(window: HWND, what: DWMWINDOWATTRIBUTE, value: i32) -> Result<()> {
    let size = size_of::<i32>() as u32;
    unsafe { DwmSetWindowAttribute(window, what, (&raw const value).cast(), size) }
}

/// Windows calls this each time something happens to the glass.
extern "system" fn handle_message(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match message {
            // Leaves no room for a title bar or edges.
            WM_NCCALCSIZE if wparam.0 != 0 => LRESULT(0),
            // Always look like the window you're using.
            WM_NCACTIVATE => DefWindowProcW(window, message, WPARAM(1), lparam),
            WM_GETMINMAXINFO => {
                // Windows with a title bar can't usually get this small.
                let limits = &mut *(lparam.0 as *mut MINMAXINFO);
                limits.ptMinTrackSize = POINT { x: 1, y: 1 };
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1), // there's nothing to draw
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}
