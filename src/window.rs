// The bar on screen. For now it's an empty strip just above the taskbar.
//
// Windows' own functions can't promise Rust that they're being used correctly,
// so each call has to sit inside `unsafe`. It means "Rust can't check this
// part, so we have to be careful here", not that it's dangerous.

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::CreateSolidBrush;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW, GetMessageW,
    GetWindowRect, IDC_ARROW, LoadCursorW, MSG, PostQuitMessage, RegisterClassW, SW_SHOWNOACTIVATE,
    ShowWindow, WM_DESTROY, WM_RBUTTONUP, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, Result, w};

// Sizes at 100% display scaling. They're scaled up for sharper screens.
const WIDTH: i32 = 340;
const HEIGHT: i32 = 40;
const GAP: i32 = 8;

// The near-black background, #121316. Windows wants colours backwards:
// blue, green, red.
const BACKGROUND: COLORREF = COLORREF(0x161312);

/// Shows the bar until it's closed. Right-click the bar to close it.
pub fn show_bar() -> Result<()> {
    unsafe {
        // Without this, Windows would stretch the bar and make it blurry.
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)?;

        // Describe our kind of window: its colour, and who handles its messages.
        let instance = GetModuleHandleW(PCWSTR::null())?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(handle_message),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: CreateSolidBrush(BACKGROUND),
            lpszClassName: w!("SpotifyDashBar"),
            ..Default::default()
        };
        RegisterClassW(&class);

        // Find the taskbar, so we know where to put the bar.
        let taskbar = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null())?;
        let mut area = RECT::default();
        GetWindowRect(taskbar, &mut area)?;

        // 96 means 100% scaling, 144 means 150%, and so on.
        let dpi = GetDpiForWindow(taskbar) as i32;
        let scale = |size: i32| size * dpi / 96;

        let window = CreateWindowExW(
            // Stay on top, stay out of Alt+Tab, and never take focus from a game.
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.lpszClassName,
            w!("Spotify dash"),
            // A plain rectangle with no title bar or border.
            WS_POPUP,
            area.right - scale(WIDTH + GAP),
            area.top - scale(HEIGHT + GAP),
            scale(WIDTH),
            scale(HEIGHT),
            None,
            None,
            Some(instance),
            None,
        )?;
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

/// Windows calls this each time something happens to the bar.
extern "system" fn handle_message(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match message {
            WM_RBUTTONUP => {
                let _ = DestroyWindow(window);
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            // Let Windows deal with everything else in its usual way.
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}
