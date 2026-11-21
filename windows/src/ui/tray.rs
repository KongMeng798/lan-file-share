//! 托盘图标、状态提示和右键菜单。

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HBITMAP, HDC, ReleaseDC, SelectObject,
};
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    ICONINFO, IDI_APPLICATION, LoadIconW, MF_GRAYED, MF_SEPARATOR, MF_STRING, PostMessageW,
    SetForegroundWindow, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WM_NULL,
};

use super::gdiplus::{Painter, Path, startup as gdiplus_startup};
use super::model::Snapshot;
use super::theme::Rect;
use super::{WM_APP_TRAY, tray_text};

const TRAY_ID: u32 = 1;
const MENU_OPEN: u32 = 1;
const MENU_TRANSFERS: u32 = 2;
const MENU_ADD: u32 = 3;
const MENU_EXIT: u32 = 4;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TrayAction {
    None,
    Show,
    Transfers,
    AddDevice,
    Exit,
}

pub struct Tray {
    hwnd: HWND,
    icon: isize,
    added: bool,
}

impl Tray {
    pub fn new(hwnd: HWND, icon: isize, tip: &str) -> Self {
        let mut tray = Self {
            hwnd,
            icon,
            added: false,
        };
        let mut data = empty_data(hwnd);
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        data.uCallbackMessage = WM_APP_TRAY;
        data.hIcon = icon as *mut c_void;
        put_text(&mut data.szTip, tip);
        if unsafe { Shell_NotifyIconW(NIM_ADD, &data) } != 0 {
            tray.added = true;
        }
        tray
    }

    pub fn update_tip(&mut self, tip: &str) {
        if !self.added {
            return;
        }
        let mut data = empty_data(self.hwnd);
        data.uFlags = NIF_TIP | NIF_ICON;
        data.hIcon = self.icon as *mut c_void;
        put_text(&mut data.szTip, tip);
        unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    }

    pub fn balloon(&mut self, title: &str, text: &str) {
        if !self.added {
            return;
        }
        let mut data = empty_data(self.hwnd);
        data.uFlags = NIF_INFO | NIF_ICON;
        data.hIcon = self.icon as *mut c_void;
        data.dwInfoFlags = NIIF_INFO;
        put_text(&mut data.szInfoTitle, title);
        put_text(&mut data.szInfo, text);
        unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    }

    pub fn remove(&mut self) {
        if !self.added {
            return;
        }
        let data = empty_data(self.hwnd);
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &data);
        }
        self.added = false;
    }

    pub fn show_menu(&self, snapshot: &Snapshot) -> TrayAction {
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return TrayAction::None;
            }
            let open = super::wide("打开 Lan File Share");
            AppendMenuW(menu, MF_STRING, MENU_OPEN as usize, open.as_ptr());
            let transfer_text = format!("传输中心 · {}", tray_text(snapshot));
            let transfer = super::wide(&transfer_text);
            AppendMenuW(menu, MF_STRING, MENU_TRANSFERS as usize, transfer.as_ptr());
            if snapshot.group {
                let add = super::wide("添加设备");
                AppendMenuW(menu, MF_STRING, MENU_ADD as usize, add.as_ptr());
            }
            let receiving = super::wide(if snapshot.receiving {
                "接收服务：已开启"
            } else {
                "接收服务：未开启"
            });
            AppendMenuW(menu, MF_GRAYED, 0, receiving.as_ptr());
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            let exit = super::wide("退出");
            AppendMenuW(menu, MF_STRING, MENU_EXIT as usize, exit.as_ptr());

            let mut pt = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            SetForegroundWindow(self.hwnd);
            let command = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                null_mut(),
            ) as u32;
            PostMessageW(self.hwnd, WM_NULL, 0, 0);
            DestroyMenu(menu);
            match command {
                MENU_OPEN => TrayAction::Show,
                MENU_TRANSFERS => TrayAction::Transfers,
                MENU_ADD => TrayAction::AddDevice,
                MENU_EXIT => TrayAction::Exit,
                _ => TrayAction::None,
            }
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.remove();
    }
}

fn empty_data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = hwnd;
    data.uID = TRAY_ID;
    data
}

fn put_text(target: &mut [u16], text: &str) {
    let wide: Vec<u16> = text
        .encode_utf16()
        .take(target.len().saturating_sub(1))
        .collect();
    for (slot, ch) in target.iter_mut().zip(wide) {
        *slot = ch;
    }
    if let Some(last) = target.last_mut() {
        *last = 0;
    }
}

/// 生成浅色任务栏上也能辨认的墨色链环图标。透明背景，不画彩色底板。
pub fn make_app_icon(size: i32) -> isize {
    if gdiplus_startup().is_err() {
        return fallback_icon();
    }
    unsafe { render_icon(size.max(16), 4) }
        .map(|icon| icon as isize)
        .unwrap_or_else(fallback_icon)
}

fn fallback_icon() -> isize {
    let icon = unsafe { LoadIconW(null_mut(), IDI_APPLICATION) };
    icon as isize
}

unsafe fn render_icon(size: i32, factor: i32) -> Option<isize> {
    let big = size * factor;
    let screen = GetDC(null_mut());
    if screen.is_null() {
        return None;
    }
    let mem = CreateCompatibleDC(screen);
    if mem.is_null() {
        ReleaseDC(null_mut(), screen);
        return None;
    }

    let mut big_bits: *mut c_void = null_mut();
    let big_bmp = make_dib(mem, big, big, &mut big_bits);
    if big_bmp.is_null() || big_bits.is_null() {
        DeleteDC(mem);
        ReleaseDC(null_mut(), screen);
        return None;
    }
    let old = SelectObject(mem, big_bmp);

    if let Some(painter) = Painter::new(mem, 96) {
        painter.fill_rect(
            Rect::new(0.0, 0.0, big as f32, big as f32),
            super::theme::SURFACE,
        );
        let unit = big as f32 / 24.0;
        let stroke = 2.35 * unit;
        if let Some(left) = capsule(2.4 * unit, 8.2 * unit, 10.2 * unit, 7.6 * unit, 3.8 * unit) {
            painter.stroke_path(&left, stroke, super::theme::INK);
        }
        if let Some(right) = capsule(11.4 * unit, 8.2 * unit, 10.2 * unit, 7.6 * unit, 3.8 * unit) {
            painter.stroke_path(&right, stroke, super::theme::INK);
        }
        let mut line = Path::new();
        if let Some(path) = line.as_mut() {
            path.start();
            path.line(9.6 * unit, 12.0 * unit, 14.4 * unit, 12.0 * unit);
            painter.stroke_path(path, stroke, super::theme::INK);
        }
        painter.flush();
    }

    SelectObject(mem, old);

    // 在释放超采样位图前读取像素，转换为带 alpha 的 32 位图标位图。
    let src = std::slice::from_raw_parts(big_bits as *const u8, (big * big * 4) as usize);
    let mut color = vec![0u8; (size * size * 4) as usize];
    let mut mask = vec![0u8; (mask_stride(size) * size) as usize];
    let mut ink_pixels = 0u32;
    for y in 0..size {
        for x in 0..size {
            let mut darkness = 0u32;
            for sy in 0..factor {
                for sx in 0..factor {
                    let px = ((y * factor + sy) * big + (x * factor + sx)) * 4;
                    let b = src[px as usize] as u32;
                    let g = src[px as usize + 1] as u32;
                    let r = src[px as usize + 2] as u32;
                    let light = (r + g + b) / 3;
                    darkness += 255 - light;
                }
            }
            let alpha = (darkness / (factor * factor) as u32).min(255) as u8;
            let out = ((y * size + x) * 4) as usize;
            color[out] = 0x1B; // B
            color[out + 1] = 0x1B; // G
            color[out + 2] = 0x1B; // R
            color[out + 3] = alpha;
            if alpha > 12 {
                ink_pixels += 1;
            } else {
                let row = y as usize * mask_stride(size) as usize;
                let byte = row + (x as usize / 8);
                mask[byte] |= 0x80 >> (x % 8);
            }
        }
    }

    DeleteObject(big_bmp);
    DeleteDC(mem);
    ReleaseDC(null_mut(), screen);
    if ink_pixels == 0 {
        return None;
    }

    let screen = GetDC(null_mut());
    let mem = CreateCompatibleDC(screen);
    let mut color_bits: *mut c_void = null_mut();
    let color_bmp = make_dib(mem, size, size, &mut color_bits);
    if color_bmp.is_null() || color_bits.is_null() {
        DeleteDC(mem);
        ReleaseDC(null_mut(), screen);
        return None;
    }
    std::ptr::copy_nonoverlapping(color.as_ptr(), color_bits as *mut u8, color.len());
    let mask_bmp = CreateBitmap(size, size, 1, 1, mask.as_ptr() as *const c_void);
    let info = ICONINFO {
        fIcon: 1,
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask_bmp,
        hbmColor: color_bmp,
    };
    let icon = CreateIconIndirect(&info);
    DeleteObject(color_bmp);
    if !mask_bmp.is_null() {
        DeleteObject(mask_bmp);
    }
    DeleteDC(mem);
    ReleaseDC(null_mut(), screen);
    if icon.is_null() {
        None
    } else {
        Some(icon as isize)
    }
}

unsafe fn make_dib(dc: HDC, width: i32, height: i32, bits: &mut *mut c_void) -> HBITMAP {
    let mut info: BITMAPINFO = std::mem::zeroed();
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width,
        biHeight: -height,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        biSizeImage: 0,
        biXPelsPerMeter: 0,
        biYPelsPerMeter: 0,
        biClrUsed: 0,
        biClrImportant: 0,
    };
    CreateDIBSection(dc, &info, DIB_RGB_COLORS, bits, null_mut(), 0)
}

fn mask_stride(width: i32) -> i32 {
    ((width + 15) / 16) * 2
}

unsafe fn capsule(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let path = Path::new()?;
    let d = r * 2.0;
    path.arc(x, y, d, d, 180.0, 90.0);
    path.arc(x + w - d, y, d, d, 270.0, 90.0);
    path.arc(x + w - d, y + h - d, d, d, 0.0, 90.0);
    path.arc(x, y + h - d, d, d, 90.0, 90.0);
    path.close();
    Some(path)
}

/// 销毁应用图标。窗口和托盘共用同一批 HICON。
pub fn destroy_icon(icon: isize) {
    if icon != 0 {
        unsafe {
            DestroyIcon(icon as *mut c_void);
        }
    }
}
