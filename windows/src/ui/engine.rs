//! 后台执行器：打开引擎、轮询快照、执行命令。网络和大文件工作都不在 UI 线程。

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use lan_file_share::Engine;
use serde_json::Value;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

pub type SnapshotCache = Arc<Mutex<Option<Value>>>;
pub type CommandQueue = Arc<Mutex<Vec<CommandOutcome>>>;
pub type StartupSlot = Arc<Mutex<Option<Result<Engine, String>>>>;

#[derive(Clone, Debug)]
pub enum CommandTag {
    Create,
    Invite(Instant),
    Join,
    Remove {
        name: String,
    },
    Rename,
    Directory,
    PrivateIp,
    CheckUpdate,
    DownloadUpdate,
    SendText,
    Send {
        count: usize,
        peer_id: String,
        peer_name: String,
    },
    Share {
        count: usize,
    },
    Download {
        name: String,
    },
    Cancel,
}

#[derive(Debug)]
pub struct CommandOutcome {
    pub tag: CommandTag,
    pub result: Result<Value, String>,
}

pub fn open_engine(hwnd: HWND, data: PathBuf, slot: StartupSlot, message: u32) {
    let hwnd = hwnd as isize;
    thread::spawn(move || {
        let result = match std::fs::create_dir_all(&data) {
            Ok(()) => Engine::open(data).map_err(|err| format!("{err:#}")),
            Err(err) => Err(format!("无法创建数据目录：{err}")),
        };
        if let Ok(mut guard) = slot.lock() {
            *guard = Some(result);
        }
        unsafe {
            PostMessageW(hwnd as HWND, message, 0, 0);
        }
    });
}

pub fn spawn_poller(
    engine: Engine,
    hwnd: HWND,
    stop: Arc<AtomicBool>,
    cache: SnapshotCache,
    message: u32,
) {
    let hwnd = hwnd as isize;
    thread::spawn(move || {
        let mut last: Option<Value> = None;
        while !stop.load(Ordering::Relaxed) {
            let snapshot = engine.snapshot();
            if last.as_ref() != Some(&snapshot) {
                if let Ok(mut guard) = cache.lock() {
                    *guard = Some(snapshot.clone());
                }
                last = Some(snapshot);
                unsafe {
                    PostMessageW(hwnd as HWND, message, 0, 0);
                }
            }
            thread::sleep(Duration::from_millis(550));
        }
    });
}

pub fn refresh_once(engine: Engine, hwnd: HWND, cache: SnapshotCache, message: u32) {
    let hwnd = hwnd as isize;
    thread::spawn(move || {
        let snapshot = engine.snapshot();
        if let Ok(mut guard) = cache.lock() {
            *guard = Some(snapshot);
        }
        unsafe {
            PostMessageW(hwnd as HWND, message, 0, 0);
        }
    });
}

pub fn dispatch(
    engine: Engine,
    hwnd: HWND,
    queue: CommandQueue,
    tag: CommandTag,
    command: &'static str,
    args: Value,
) {
    run_background(hwnd, queue, tag, move || engine.command(command, args));
}

pub fn run_background(
    hwnd: HWND,
    queue: CommandQueue,
    tag: CommandTag,
    operation: impl FnOnce() -> anyhow::Result<Value> + Send + 'static,
) {
    let hwnd = hwnd as isize;
    thread::spawn(move || {
        let result = operation().map_err(|err| format!("{err:#}"));
        if let Ok(mut guard) = queue.lock() {
            guard.push(CommandOutcome { tag, result });
        }
        unsafe {
            PostMessageW(hwnd as HWND, super::WM_APP_COMMAND_DONE, 0, 0);
        }
    });
}
