//! 少量 Win32 辅助函数，避免每个模块重复处理 UTF-16 和 DIP 缩放。

use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{GetDC, GetDeviceCaps, LOGPIXELSY, ReleaseDC};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetWindowTextLengthW, GetWindowTextW, SetWindowTextW,
};

use super::theme::{Point, scale_f};

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn loword(value: usize) -> u16 {
    (value & 0xFFFF) as u16
}

pub fn hiword(value: usize) -> u16 {
    ((value >> 16) & 0xFFFF) as u16
}

pub fn client_size(hwnd: HWND) -> (i32, i32) {
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    unsafe {
        GetClientRect(hwnd, &mut rc);
    }
    ((rc.right - rc.left).max(0), (rc.bottom - rc.top).max(0))
}

pub fn dpi_of(hwnd: HWND) -> u32 {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi >= 72 {
        return dpi;
    }
    let dc = unsafe { GetDC(std::ptr::null_mut()) };
    if dc.is_null() {
        return 96;
    }
    let dpi = unsafe { GetDeviceCaps(dc, LOGPIXELSY as i32) }.max(72) as u32;
    unsafe {
        ReleaseDC(std::ptr::null_mut(), dc);
    }
    dpi
}

/// 客户区像素坐标转换为 DIP，供命中测试使用。
pub fn to_dip(hwnd: HWND, x: i32, y: i32, dpi: u32) -> Point {
    let _ = hwnd;
    Point::new(x as f32 * 96.0 / dpi as f32, y as f32 * 96.0 / dpi as f32)
}

pub fn dip_to_px(value: f32, dpi: u32) -> i32 {
    scale_f(value, dpi).round() as i32
}

pub fn set_text(hwnd: HWND, text: &str) {
    let mut wide = wide(text);
    unsafe {
        SetWindowTextW(hwnd, wide.as_mut_ptr());
    }
}

pub fn get_text(hwnd: HWND) -> String {
    let len = unsafe { GetWindowTextLengthW(hwnd) }.max(0) as usize;
    if len == 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len + 1];
    let copied =
        unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) }.max(0) as usize;
    String::from_utf16_lossy(&buf[..copied])
}

pub fn point_i32(p: Point, dpi: u32) -> (i32, i32) {
    (
        (p.x * dpi as f32 / 96.0).round() as i32,
        (p.y * dpi as f32 / 96.0).round() as i32,
    )
}
