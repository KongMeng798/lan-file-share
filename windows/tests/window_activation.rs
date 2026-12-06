#![cfg(windows)]

use std::fs;
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command};
use std::ptr::null_mut;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows_sys::Win32::Foundation::{HWND, LPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
};

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct TestData(PathBuf);
impl Drop for TestData {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn eventually<T>(mut condition: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(value) = condition() {
            return value;
        }
        assert!(
            Instant::now() < deadline,
            "desktop app did not reach the expected state"
        );
        thread::sleep(Duration::from_millis(40));
    }
}

fn visible_window(pid: u32) -> Option<HWND> {
    unsafe extern "system" fn find(hwnd: HWND, data: LPARAM) -> i32 {
        let target = unsafe { &mut *(data as *mut (u32, HWND)) };
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if pid == target.0 && unsafe { IsWindowVisible(hwnd) } != 0 {
            target.1 = hwnd;
            return 0;
        }
        1
    }
    let mut data: (u32, HWND) = (pid, null_mut());
    unsafe { EnumWindows(Some(find), (&mut data as *mut (u32, HWND)) as LPARAM) };
    (!data.1.is_null()).then_some(data.1)
}

#[test]
fn relaunch_reopens_the_tray_window_without_replacing_the_listener() {
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let data = TestData(std::env::temp_dir().join(format!("lanfile-window-{suffix}")));
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = socket.local_addr().unwrap();
    drop(socket);
    let launch = || {
        Process(
            Command::new(env!("CARGO_BIN_EXE_lan-file-share"))
                .env("LOCALAPPDATA", &data.0)
                .env("LANFILE_TESTING", "1")
                .env("LANFILE_PORT", address.port().to_string())
                .spawn()
                .unwrap(),
        )
    };
    let mut first = launch();
    let hwnd = eventually(|| visible_window(first.0.id()));
    eventually(|| TcpStream::connect_timeout(&address, Duration::from_millis(100)).ok());
    assert_ne!(unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) }, 0);
    eventually(|| (unsafe { IsWindowVisible(hwnd) } == 0).then_some(()));

    let mut second = launch();
    assert!(eventually(|| second.0.try_wait().unwrap()).success());
    assert_eq!(eventually(|| visible_window(first.0.id())), hwnd);
    assert!(first.0.try_wait().unwrap().is_none());
    assert!(TcpStream::connect_timeout(&address, Duration::from_secs(1)).is_ok());
}
