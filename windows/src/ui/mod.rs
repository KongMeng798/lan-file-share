//! 原生 Win32 窗口、消息循环与模块接线。

mod app;
mod dialogs;
mod dragdrop;
mod edits;
mod engine;
mod gdiplus;
mod icons;
mod instance;
mod layout;
mod model;
mod paint;
mod theme;
mod tray;
mod update;
mod win32;

use lan_file_share::local_mcp::data_dir;
use std::ffi::c_void;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{GetLastError, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{BeginPaint, EndPaint, HDC, PAINTSTRUCT, UpdateWindow};
use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Ole::{OleInitialize, OleUninitialize};
use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
use windows_sys::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem,
    SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW,
    DispatchMessageW, GWLP_USERDATA, GetMessageW, GetSystemMetrics, GetWindowLongPtrW, HTCLIENT,
    IDC_ARROW, IDC_HAND, LoadCursorW, MINMAXINFO, MSG, RegisterClassW, SM_CXSCREEN, SM_CYSCREEN,
    SW_SHOWNORMAL, SetCursor, SetWindowLongPtrW, ShowWindow, TranslateMessage, WM_ACTIVATE,
    WM_CLOSE, WM_COMMAND, WM_CREATE, WM_CTLCOLOREDIT, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND,
    WM_GETMINMAXINFO, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCREATE, WM_PAINT, WM_QUERYENDSESSION, WM_SETCURSOR,
    WM_SETFOCUS, WM_SIZE, WM_TIMER, WNDCLASSW, WS_CLIPCHILDREN, WS_EX_APPWINDOW,
    WS_OVERLAPPEDWINDOW,
};

use app::{App, TIMER_ID};
use model::Snapshot;
use theme::scale_px;

pub const WM_APP_SNAPSHOT: u32 = 0x8000 + 1;
pub const WM_APP_DRAG_ENTER: u32 = 0x8000 + 2;
pub const WM_APP_DRAG_LEAVE: u32 = 0x8000 + 3;
pub const WM_APP_DROP_FILES: u32 = 0x8000 + 4;
pub const WM_APP_COMMAND_DONE: u32 = 0x8000 + 5;
pub const WM_APP_TRAY: u32 = 0x8000 + 6;
pub const WM_APP_STARTUP: u32 = 0x8000 + 7;
pub const WM_APP_EDIT_ENTER: u32 = 0x8000 + 8;
pub const WM_APP_EDIT_TAB: u32 = 0x8000 + 9;
pub const WM_APP_EDIT_ESCAPE: u32 = 0x8000 + 10;

const CLASS_NAME: &str = "LanFileShareMainWindow";
const ID_NAME_EDIT: usize = 101;
const ID_JOIN_EDIT: usize = 102;
const EN_CHANGE: u16 = 0x0300;
const MIN_CLIENT_W: f32 = 940.0;
const MIN_CLIENT_H: f32 = 600.0;
const DEFAULT_CLIENT_W: f32 = 1160.0;
const DEFAULT_CLIENT_H: f32 = 760.0;

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn tray_text(snapshot: &Snapshot) -> String {
    if !snapshot.group {
        return "未加入设备组".into();
    }
    let active = snapshot.active_transfers();
    let waiting = snapshot.waiting_transfers();
    let failed = snapshot.failed_transfers();
    if active > 0 {
        if waiting > 0 {
            format!("{active} 项传输中 · {waiting} 项等待重连")
        } else {
            format!("{active} 项传输中")
        }
    } else if failed > 0 {
        format!("{failed} 项传输失败")
    } else if snapshot.receiving {
        "空闲 · 接收已开启".into()
    } else {
        "空闲".into()
    }
}

pub fn run() -> Result<(), String> {
    if let Some(result) = update::helper_mode() {
        return result.map_err(|error| format!("更新失败：{error}"));
    }
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let ole_ok = unsafe { OleInitialize(null()) >= 0 };
    if !ole_ok {
        unsafe {
            let _ = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
        }
    }
    let gdi_token = match gdiplus::startup() {
        Ok(token) => token,
        Err(error) => {
            cleanup_com(0, ole_ok);
            return Err(error);
        }
    };

    let result = run_window(gdi_token);
    gdiplus::shutdown(gdi_token);
    cleanup_com(gdi_token, ole_ok);
    result
}

/// `run` 的失败路径需要先关闭 GDI+ 再清理 COM；这里只负责 COM。
fn cleanup_com(_token: usize, ole_ok: bool) {
    unsafe {
        if ole_ok {
            OleUninitialize();
        } else {
            CoUninitialize();
        }
    }
}

fn run_window(gdi_token: usize) -> Result<(), String> {
    let instance = unsafe { GetModuleHandleW(null()) };
    if instance.is_null() {
        return Err("无法取得程序模块句柄".into());
    }
    let data = data_dir();
    // Windows GUI tests use a private data directory and must not activate the installed app.
    let class = if std::env::var("LANFILE_TESTING")
        .is_ok_and(|value| value == "1" || value.eq_ignore_ascii_case("true"))
    {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hasher = DefaultHasher::new();
        data.hash(&mut hasher);
        format!("{CLASS_NAME}.Test.{:x}", hasher.finish())
    } else {
        CLASS_NAME.into()
    };
    let class_name = wide(&class);
    let startup = self::instance::StartupGate::enter(&class)?;
    if startup.reopen(&class_name)? {
        return Ok(());
    }
    let window_name = wide("Lan File Share");
    let cursor = unsafe { LoadCursorW(null_mut(), IDC_ARROW) };
    let class = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: instance,
        hIcon: null_mut(),
        hCursor: cursor,
        hbrBackground: null_mut(),
        lpszMenuName: null(),
        lpszClassName: class_name.as_ptr(),
    };
    let atom = unsafe { RegisterClassW(&class) };
    if atom == 0 && unsafe { GetLastError() } != 1410 {
        let error = unsafe { GetLastError() };
        return Err(format!("注册窗口类失败（{error}）"));
    }

    let dpi = unsafe { GetDpiForSystem() }.max(96);
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: scale_px(DEFAULT_CLIENT_W, dpi),
        bottom: scale_px(DEFAULT_CLIENT_H, dpi),
    };
    unsafe {
        AdjustWindowRectExForDpi(
            &mut rect,
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            0,
            WS_EX_APPWINDOW,
            dpi,
        );
    }
    let mut width = rect.right - rect.left;
    let mut height = rect.bottom - rect.top;
    let screen_w = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(640);
    let screen_h = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(480);
    width = width.min((screen_w as f32 * 0.94) as i32).max(640);
    height = height.min((screen_h as f32 * 0.92) as i32).max(480);

    let app_ptr = Box::into_raw(App::new(data));
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_APPWINDOW,
            class_name.as_ptr(),
            window_name.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            width,
            height,
            null_mut(),
            null_mut(),
            instance,
            app_ptr as *const c_void,
        )
    };
    if hwnd.is_null() {
        let error = unsafe { GetLastError() };
        drop(unsafe { Box::from_raw(app_ptr) });
        return Err(format!("创建主窗口失败（{error}）"));
    }
    unsafe {
        ShowWindow(hwnd, SW_SHOWNORMAL);
        UpdateWindow(hwnd);
    }
    drop(startup);

    let mut message: MSG = unsafe { std::mem::zeroed() };
    let mut failed = false;
    loop {
        let ret = unsafe { GetMessageW(&mut message, null_mut(), 0, 0) };
        if ret == 0 {
            break;
        }
        if ret == -1 {
            failed = true;
            break;
        }
        unsafe {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    drop(unsafe { Box::from_raw(app_ptr) });
    let _ = gdi_token;
    if failed {
        Err("消息循环异常退出".into())
    } else {
        Ok(())
    }
}

pub fn fatal(error: &str) {
    eprintln!("Lan File Share: {error}");
    dialogs::error_box(error);
}

fn loword(value: isize) -> u16 {
    (value as usize & 0xFFFF) as u16
}

fn hiword(value: usize) -> u16 {
    ((value >> 16) & 0xFFFF) as u16
}

fn mouse_x(lparam: isize) -> i32 {
    loword(lparam) as i16 as i32
}

fn mouse_y(lparam: isize) -> i32 {
    ((lparam as usize >> 16) & 0xFFFF) as u16 as i16 as i32
}

fn app_from(hwnd: HWND) -> *mut App {
    unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_NCCREATE {
        let create = &*(lparam as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
        return DefWindowProcW(hwnd, message, wparam, lparam);
    }
    let ptr = app_from(hwnd);
    if ptr.is_null() {
        return DefWindowProcW(hwnd, message, wparam, lparam);
    }
    let app = &mut *ptr;

    match message {
        WM_CREATE => {
            app.on_create(hwnd);
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            paint::paint(app, hdc);
            EndPaint(hwnd, &ps);
            0
        }
        WM_ERASEBKGND => 1,
        WM_SIZE => {
            app.on_size();
            0
        }
        WM_DPICHANGED => {
            let dpi = (wparam & 0xFFFF) as u32;
            let suggested = &*(lparam as *const RECT);
            app.on_dpi_rect(suggested);
            app.on_dpi_changed(dpi);
            0
        }
        WM_GETMINMAXINFO => {
            let info = &mut *(lparam as *mut MINMAXINFO);
            let dpi = app.dpi;
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: scale_px(MIN_CLIENT_W, dpi),
                bottom: scale_px(MIN_CLIENT_H, dpi),
            };
            AdjustWindowRectExForDpi(
                &mut rect,
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                0,
                WS_EX_APPWINDOW,
                dpi,
            );
            info.ptMinTrackSize.x = rect.right - rect.left;
            info.ptMinTrackSize.y = rect.bottom - rect.top;
            0
        }
        WM_ACTIVATE | WM_SETFOCUS | WM_KILLFOCUS => {
            app.invalidate();
            DefWindowProcW(hwnd, message, wparam, lparam)
        }
        WM_CLOSE => {
            app.hide_to_tray();
            0
        }
        WM_DESTROY => {
            app.on_destroy();
            0
        }
        WM_QUERYENDSESSION => 1,
        WM_MOUSEMOVE => {
            app.on_mouse_move(mouse_x(lparam), mouse_y(lparam));
            0
        }
        WM_MOUSELEAVE => {
            app.on_mouse_leave();
            0
        }
        WM_LBUTTONDOWN => {
            app.on_lbutton_down(mouse_x(lparam), mouse_y(lparam));
            0
        }
        WM_LBUTTONUP => {
            app.on_lbutton_up(mouse_x(lparam), mouse_y(lparam));
            0
        }
        WM_LBUTTONDBLCLK => {
            app.on_double_click(mouse_x(lparam), mouse_y(lparam));
            0
        }
        WM_MOUSEWHEEL => {
            app.on_wheel(wparam, lparam);
            0
        }
        WM_KEYDOWN => {
            app.on_key_down(wparam as u32);
            0
        }
        WM_SETCURSOR => {
            let hit = (lparam as usize & 0xFFFF) as u32;
            if hit == HTCLIENT as u32 {
                let cursor = if app.cursor_is_hand() {
                    LoadCursorW(null_mut(), IDC_HAND)
                } else {
                    LoadCursorW(null_mut(), IDC_ARROW)
                };
                SetCursor(cursor);
                return 1;
            }
            DefWindowProcW(hwnd, message, wparam, lparam)
        }
        WM_COMMAND => {
            let id = loword(wparam as isize) as usize;
            let code = hiword(wparam);
            if id == ID_NAME_EDIT && code == EN_CHANGE {
                app.on_name_changed();
            } else if id == ID_JOIN_EDIT && code == EN_CHANGE {
                app.on_join_changed();
            }
            0
        }
        WM_CTLCOLOREDIT => {
            let brush = app.on_ctlcolor(wparam as HDC);
            brush
        }
        WM_TIMER => {
            if wparam == TIMER_ID {
                app.on_timer();
            }
            0
        }
        WM_APP_SNAPSHOT => {
            app.on_snapshot();
            0
        }
        WM_APP_COMMAND_DONE => {
            app.on_command_done();
            0
        }
        WM_APP_STARTUP => {
            app.on_startup_result();
            0
        }
        WM_APP_DRAG_ENTER => {
            app.on_drag_enter();
            0
        }
        WM_APP_DRAG_LEAVE => {
            app.on_drag_leave();
            0
        }
        WM_APP_DROP_FILES => {
            app.on_drop_files();
            0
        }
        WM_APP_TRAY => {
            app.on_tray(lparam as u32);
            0
        }
        WM_APP_EDIT_ENTER => {
            app.on_edit_enter(wparam);
            0
        }
        WM_APP_EDIT_TAB => {
            let role = wparam & 0xFF;
            let shift = (wparam >> 8) & 1 != 0;
            app.on_edit_tab(role, shift);
            0
        }
        WM_APP_EDIT_ESCAPE => {
            app.on_edit_escape(wparam);
            0
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}
