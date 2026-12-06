//! Serialize main window creation so simultaneous launches can't both start the engine.

use std::{io, ptr::null};

use windows_sys::Win32::Foundation::{
    CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, FindWindowW, GetWindowThreadProcessId, PostMessageW, WM_LBUTTONUP,
};

use super::{WM_APP_TRAY, wide};

pub struct StartupGate(HANDLE);

impl StartupGate {
    pub fn enter(class: &str) -> Result<Self, String> {
        let name = wide(&format!(r"Local\{class}.Startup"));
        let handle = unsafe { CreateMutexW(null(), 0, name.as_ptr()) };
        if handle.is_null() {
            return Err(format!("无法检查已有窗口：{}", io::Error::last_os_error()));
        }
        let result = unsafe { WaitForSingleObject(handle, 5000) };
        match result {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Self(handle)),
            _ => {
                let error = io::Error::last_os_error();
                unsafe { CloseHandle(handle) };
                if result == WAIT_TIMEOUT {
                    Err("Lan File Share 正在启动，请稍后再打开。".into())
                } else {
                    Err(format!("无法等待已有窗口：{error}"))
                }
            }
        }
    }

    pub fn reopen(&self, class: &[u16]) -> Result<bool, String> {
        // Don't search by title: it changes when a device or settings page is selected.
        let hwnd = unsafe { FindWindowW(class.as_ptr(), null()) };
        if hwnd.is_null() {
            return Ok(false);
        }
        let mut pid = 0;
        unsafe {
            let _ = GetWindowThreadProcessId(hwnd, &mut pid);
            if pid != 0 {
                let _ = AllowSetForegroundWindow(pid);
            }
            // Reuse the existing tray activation path, including for a running older build.
            if PostMessageW(hwnd, WM_APP_TRAY, 1, WM_LBUTTONUP as isize) != 0 {
                Ok(true)
            } else {
                Err("Lan File Share 已在运行，请从系统托盘打开已有窗口。".into())
            }
        }
    }
}

impl Drop for StartupGate {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}
