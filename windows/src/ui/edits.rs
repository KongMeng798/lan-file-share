//! 两个原生 EDIT：设置里的设备名称、加入组的配对码。
//!
//! 原生控件负责中文 IME、选择和剪贴板；子类只拦截 Enter/Tab/Esc 并通知主窗口。

use std::ffi::c_void;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{HINSTANCE, HWND};
use windows_sys::Win32::Graphics::Gdi::InvalidateRect;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, GetKeyState, SetFocus, VK_RETURN, VK_SHIFT, VK_TAB,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, GWLP_USERDATA, GWLP_WNDPROC, GetWindowLongPtrW, SW_HIDE,
    SW_SHOWNA, SWP_NOACTIVATE, SWP_NOZORDER, SendMessageW, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, WM_CHAR, WM_KEYDOWN, WM_KILLFOCUS, WM_NCDESTROY, WM_SETFOCUS, WNDPROC,
};

use super::win32::{get_text, wide};
use super::{WM_APP_EDIT_ENTER, WM_APP_EDIT_ESCAPE, WM_APP_EDIT_TAB};

pub const ROLE_NAME: usize = 1;
pub const ROLE_JOIN: usize = 2;
pub const ROLE_PRIVATE: usize = 3;

const ID_NAME: i32 = 101;
const ID_JOIN: i32 = 102;

const EM_SETLIMITTEXT: u32 = 0x00C5;
const EM_SETMARGINS: u32 = 0x00D3;
const EM_SETCUEBANNER: u32 = 0x1501;
const WM_SETFONT: u32 = 0x0030;
const EC_LEFTMARGIN: usize = 0x0001;
const EC_RIGHTMARGIN: usize = 0x0002;

struct EditCtx {
    original: isize,
    role: usize,
    parent: HWND,
}

#[derive(Default, Clone, Copy)]
pub struct Edits {
    pub name: HWND,
    pub join: HWND,
    pub private_ip: HWND,
}

impl Edits {
    pub unsafe fn create(parent: HWND, instance: HINSTANCE, font: isize, _dpi: u32) -> Self {
        let class = wide("EDIT");
        let empty = wide("");
        let name = CreateWindowExW(
            0,
            class.as_ptr(),
            empty.as_ptr(),
            0x4000_0000 | 0x0200_0000, // WS_CHILD | WS_CLIPSIBLINGS
            0,
            0,
            0,
            0,
            parent,
            ID_NAME as *mut c_void,
            instance,
            std::ptr::null(),
        );
        if name.is_null() {
            return Self::default();
        }
        let original = SetWindowLongPtrW(name, GWLP_WNDPROC, edit_proc as usize as isize);
        let ctx = Box::into_raw(Box::new(EditCtx {
            original,
            role: ROLE_NAME,
            parent,
        }));
        SetWindowLongPtrW(name, GWLP_USERDATA, ctx as isize);
        SendMessageW(name, WM_SETFONT, font as usize, 1);
        SendMessageW(name, EM_SETLIMITTEXT, 64, 0);
        set_margins(name);
        cue(name, "例如：我的笔记本");

        let join = CreateWindowExW(
            0,
            class.as_ptr(),
            empty.as_ptr(),
            0x4000_0000 | 0x0200_0000 | 0x2000, // ES_NUMBER
            0,
            0,
            0,
            0,
            parent,
            ID_JOIN as *mut c_void,
            instance,
            std::ptr::null(),
        );
        if !join.is_null() {
            let original = SetWindowLongPtrW(join, GWLP_WNDPROC, edit_proc as usize as isize);
            let ctx = Box::into_raw(Box::new(EditCtx {
                original,
                role: ROLE_JOIN,
                parent,
            }));
            SetWindowLongPtrW(join, GWLP_USERDATA, ctx as isize);
            SendMessageW(join, WM_SETFONT, font as usize, 1);
            SendMessageW(join, EM_SETLIMITTEXT, 7, 0);
            set_margins(join);
            cue(join, "输入 6 位数字");
        }

        let private_ip = CreateWindowExW(
            0,
            class.as_ptr(),
            empty.as_ptr(),
            0x4000_0000 | 0x0200_0000,
            0,
            0,
            0,
            0,
            parent,
            103usize as *mut c_void,
            instance,
            std::ptr::null(),
        );
        if !private_ip.is_null() {
            let original = SetWindowLongPtrW(private_ip, GWLP_WNDPROC, edit_proc as usize as isize);
            let ctx = Box::into_raw(Box::new(EditCtx {
                original,
                role: ROLE_PRIVATE,
                parent,
            }));
            SetWindowLongPtrW(private_ip, GWLP_USERDATA, ctx as isize);
            SendMessageW(private_ip, WM_SETFONT, font as usize, 1);
            SendMessageW(private_ip, EM_SETLIMITTEXT, 32, 0);
            set_margins(private_ip);
            cue(private_ip, "例如：100.64.12.34");
        }
        Self {
            name,
            join,
            private_ip,
        }
    }

    pub fn name_text(&self) -> String {
        if self.name.is_null() {
            String::new()
        } else {
            get_text(self.name)
        }
    }

    pub fn join_text(&self) -> String {
        if self.join.is_null() {
            String::new()
        } else {
            get_text(self.join)
        }
    }

    pub fn set_name(&self, text: &str) {
        if !self.name.is_null() {
            super::win32::set_text(self.name, text);
        }
    }

    pub fn set_join(&self, text: &str) {
        if !self.join.is_null() {
            super::win32::set_text(self.join, text);
        }
    }

    pub fn focus_name(&self) {
        if !self.name.is_null() {
            unsafe {
                SetFocus(self.name);
            }
        }
    }

    pub fn focus_join(&self) {
        if !self.join.is_null() {
            unsafe {
                SetFocus(self.join);
            }
        }
    }

    pub fn name_focused(&self) -> bool {
        !self.name.is_null() && unsafe { GetFocus() == self.name }
    }

    pub fn join_focused(&self) -> bool {
        !self.join.is_null() && unsafe { GetFocus() == self.join }
    }

    pub fn place(&self, handle: HWND, x: i32, y: i32, w: i32, h: i32) {
        if handle.is_null() {
            return;
        }
        unsafe {
            SetWindowPos(
                handle,
                null_mut(),
                x,
                y,
                w,
                h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    pub fn show(&self, handle: HWND) {
        if !handle.is_null() {
            unsafe {
                ShowWindow(handle, SW_SHOWNA);
            }
        }
    }

    pub fn hide(&self, handle: HWND) {
        if !handle.is_null() {
            unsafe {
                ShowWindow(handle, SW_HIDE);
            }
        }
    }
}

unsafe fn set_margins(edit: HWND) {
    let value = (EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize;
    let margins = (12usize) | (12usize << 16);
    SendMessageW(edit, EM_SETMARGINS, value, margins as isize);
}

unsafe fn cue(edit: HWND, text: &str) {
    let mut text = wide(text);
    SendMessageW(edit, EM_SETCUEBANNER, 1, text.as_mut_ptr() as isize);
}

unsafe extern "system" fn edit_proc(
    hwnd: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    let ctx_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut EditCtx;
    if ctx_ptr.is_null() {
        return windows_sys::Win32::UI::WindowsAndMessaging::DefWindowProcW(
            hwnd, message, wparam, lparam,
        );
    }
    let ctx = &*ctx_ptr;
    let original: WNDPROC = std::mem::transmute::<isize, WNDPROC>(ctx.original);
    match message {
        WM_KEYDOWN => {
            let key = wparam as u32;
            if key == VK_RETURN as u32 {
                windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                    ctx.parent,
                    WM_APP_EDIT_ENTER,
                    ctx.role,
                    0,
                );
                0
            } else if key == VK_TAB as u32 {
                let shift = (GetKeyState(VK_SHIFT as i32) as u16 & 0x8000) != 0;
                windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                    ctx.parent,
                    WM_APP_EDIT_TAB,
                    ctx.role | ((shift as usize) << 8),
                    0,
                );
                0
            } else if key == 27 {
                windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                    ctx.parent,
                    WM_APP_EDIT_ESCAPE,
                    ctx.role,
                    0,
                );
                0
            } else {
                CallWindowProcW(original, hwnd, message, wparam, lparam)
            }
        }
        WM_CHAR => {
            if matches!(wparam as u32, 9 | 13 | 27) {
                0
            } else {
                CallWindowProcW(original, hwnd, message, wparam, lparam)
            }
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            let result = CallWindowProcW(original, hwnd, message, wparam, lparam);
            InvalidateRect(ctx.parent, null_mut(), 0);
            result
        }
        WM_NCDESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let result = CallWindowProcW(original, hwnd, message, wparam, lparam);
            drop(Box::from_raw(ctx_ptr));
            result
        }
        _ => CallWindowProcW(original, hwnd, message, wparam, lparam),
    }
}
