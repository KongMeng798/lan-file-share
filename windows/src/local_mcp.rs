//! Local-only control channel shared by the desktop app and the stdio adapter.

mod pipe;

use std::cell::RefCell;
use std::path::{Component, Path, PathBuf, Prefix};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::AsyncReadExt;
use tokio::net::windows::named_pipe::NamedPipeServer;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    IDNO, IDYES, KillTimer, MB_DEFBUTTON2, MB_ICONQUESTION, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO,
    MessageBoxW, PostMessageW, SetTimer, WM_COMMAND,
};

use crate::Engine;

pub const MAX_FILES: usize = 8;
const CALL_TIMEOUT: Duration = Duration::from_secs(55);

#[derive(Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Devices,
    Send { peer_id: String, paths: Vec<String> },
    Status { transfer_ids: Vec<String> },
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Reply {
    Result(Value),
    Error(String),
}

pub fn data_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("APPDATA"))
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
        .join("LanFileShare")
}

pub async fn call(data: &Path, request: Request) -> Result<Value> {
    let mut client = pipe::Endpoint::new(data)?.connect()?;
    pipe::write(&mut client, &request).await?;
    match tokio::time::timeout(CALL_TIMEOUT, pipe::read(&mut client)).await {
        Ok(Ok(Reply::Result(value))) => Ok(value),
        Ok(Ok(Reply::Error(message))) => bail!("{message}"),
        Ok(Err(error)) => Err(error).context("与 Lan File Share 的连接中断，请先在传输页核对"),
        Err(_) => bail!("等待 Lan File Share 响应超时，请先在传输页核对，不要直接重发"),
    }
}

pub fn start(engine: Engine, data: PathBuf) {
    std::thread::spawn(move || {
        let result = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(anyhow::Error::from)
            .and_then(|runtime| runtime.block_on(listen(engine, &data)));
        if let Err(error) = result {
            eprintln!("无法启用 Lan File Share MCP：{error:#}");
        }
    });
}

async fn listen(engine: Engine, data: &Path) -> Result<()> {
    let endpoint = pipe::Endpoint::new(data)?;
    let mut server = endpoint.listen(true)?;
    let approval = Arc::new(Mutex::new(()));
    loop {
        server.connect().await?;
        let next_server = endpoint.listen(false)?;
        tokio::spawn(handle(server, engine.clone(), approval.clone()));
        server = next_server;
    }
}

async fn handle(mut server: NamedPipeServer, engine: Engine, approval: Arc<Mutex<()>>) {
    let Ok(Ok(request)) =
        tokio::time::timeout(Duration::from_secs(5), pipe::read(&mut server)).await
    else {
        return;
    };
    // A cancelled or timed-out tool call must not send after a late approval.
    let mut extra = [0];
    let result = tokio::select! {
        biased;
        _ = server.read(&mut extra) => return,
        result = dispatch(&engine, request, approval) => result,
    };
    let reply = match result {
        Ok(value) => Reply::Result(value),
        Err(error) => Reply::Error(format!("{error:#}")),
    };
    let _ = tokio::time::timeout(Duration::from_secs(2), async {
        pipe::write(&mut server, &reply).await?;
        // Wait for the client to consume the reply and close; no further frame is expected.
        let _bytes_read = server.read(&mut extra).await?;
        Ok::<_, anyhow::Error>(())
    })
    .await;
}

async fn dispatch(engine: &Engine, request: Request, approval: Arc<Mutex<()>>) -> Result<Value> {
    match request {
        Request::Devices => {
            let snapshot = engine.snapshot();
            let devices: Vec<Value> = snapshot["peers"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|peer| {
                    let mut device =
                        json!({"id": peer["id"], "name": peer["name"], "online": peer["online"]});
                    if let Some(platform) = peer.get("platform") {
                        device["platform"] = platform.clone();
                    }
                    device
                })
                .collect();
            Ok(json!({"group": snapshot["group"], "devices": devices}))
        }
        Request::Status { transfer_ids } => {
            validate_ids(&transfer_ids)?;
            let snapshot = engine.snapshot();
            let transfers = snapshot["transfers"].as_array().context("没有传输记录")?;
            let statuses = transfer_ids
                .into_iter()
                .map(|id| {
                    transfers
                        .iter()
                        .find(|row| row["id"] == id && row["direction"] == "send")
                        .map(|row| {
                            json!({
                                "transfer_id": id, "peer_id": row["peer"], "name": row["name"],
                                "state": row["state"], "done": row["done"], "size": row["size"],
                                "error": row["error"],
                            })
                        })
                        .unwrap_or_else(|| json!({"transfer_id": id, "state": "not_found"}))
                })
                .collect::<Vec<_>>();
            Ok(json!({"transfers": statuses}))
        }
        Request::Send { peer_id, paths } => {
            ensure!(is_id(&peer_id, 64), "请使用设备列表返回的设备 ID");
            ensure!(
                (1..=MAX_FILES).contains(&paths.len()),
                "每次请选择 1 至 {MAX_FILES} 个文件"
            );
            let paths = paths
                .into_iter()
                .map(explicit_path)
                .collect::<Result<Vec<_>>>()?;
            let snapshot = engine.snapshot();
            let peer = snapshot["peers"]
                .as_array()
                .and_then(|peers| peers.iter().find(|peer| peer["id"] == peer_id))
                .context("设备不在设备组内，请先在应用中配对")?;
            ensure!(
                peer["online"] == true,
                "设备不在线，请打开对方应用并确认网络互通"
            );
            let name = visible(peer["name"].as_str().unwrap_or("未知设备"));
            let approval_signal = ApprovalSignal(Arc::new(AtomicBool::new(false)));
            let cancelled = approval_signal.0.clone();
            let paths = tokio::task::spawn_blocking(move || {
                let _guard = approval
                    .try_lock()
                    .map_err(|_| anyhow::anyhow!("已有一项待确认的发送，请先处理该窗口"))?;
                confirm_send(&name, &peer_id, paths, cancelled).map(|paths| (peer_id, paths))
            })
            .await??;
            let result = engine.command("send", json!({"peer": paths.0, "paths": paths.1}))?;
            Ok(json!({"state": "submitted", "transfer_ids": result["transfer_ids"]}))
        }
    }
}

fn validate_ids(ids: &[String]) -> Result<()> {
    ensure!(
        (1..=MAX_FILES).contains(&ids.len()) && ids.iter().all(|id| is_id(id, 32)),
        "请传入发送工具返回的任务 ID，每次最多 {MAX_FILES} 个"
    );
    Ok(())
}

fn is_id(s: &str, len: usize) -> bool {
    s.len() == len
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

fn visible(s: &str) -> String {
    s.chars()
        .flat_map(|c| {
            if hidden(c) {
                c.escape_unicode().to_string().chars().collect()
            } else {
                vec![c]
            }
        })
        .collect()
}

fn explicit_path(raw: String) -> Result<String> {
    // Normalize only slash direction. Do not open a path or expand anything before consent.
    let path = raw.replace('/', "\\");
    ensure!(
        path.encode_utf16().count() <= 260 && !path.contains(hidden),
        "路径过长或包含不可见字符"
    );
    let mut parts = path.split('\\');
    let prefix = parts.next().unwrap_or_default().as_bytes();
    ensure!(
        matches!(prefix, [letter, b':'] if letter.is_ascii_alphabetic())
            && path.as_bytes().get(2) == Some(&b'\\')
            && parts.all(|p| !p.is_empty()
                && !p.ends_with(['.', ' '])
                && !p.contains([':', '*', '?', '"', '<', '>', '|'])),
        "只接受明确指定的本机文件绝对路径，例如 C:\\资料\\报告.pdf；不接受目录、网络路径或通配符"
    );
    let root = wide(&path[..3]);
    // DRIVE_REMOVABLE, DRIVE_FIXED, DRIVE_CDROM or DRIVE_RAMDISK.
    ensure!(
        matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 5 | 6),
        "只接受本地驱动器上的文件"
    );
    Ok(path)
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

struct ApprovalSignal(Arc<AtomicBool>);

impl Drop for ApprovalSignal {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

thread_local! {
    static APPROVAL_CANCELLED: RefCell<Option<Arc<AtomicBool>>> = const { RefCell::new(None) };
}

// MessageBoxW pumps this thread's timer. Close a stale dialog when its pipe disconnects.
unsafe extern "system" fn close_cancelled_dialog(_: HWND, _: u32, _: usize, _: u32) {
    if APPROVAL_CANCELLED.with(|signal| {
        signal
            .borrow()
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
    }) {
        let hwnd = unsafe { GetActiveWindow() };
        if !hwnd.is_null() {
            unsafe { PostMessageW(hwnd, WM_COMMAND, IDNO as usize, 0) };
        }
    }
}

fn confirm_send(
    name: &str,
    peer_id: &str,
    paths: Vec<String>,
    cancelled: Arc<AtomicBool>,
) -> Result<Vec<String>> {
    ensure!(!cancelled.load(Ordering::Relaxed), "调用已取消");
    let title = wide("Lan File Share · AI 发送确认");
    let list = paths
        .iter()
        .map(|path| format!("「{path}」"))
        .collect::<Vec<_>>()
        .join("\n\n");
    let text = wide(&format!(
        "将以下文件发送到设备「{name}」（{}）？\n\n{list}",
        &peer_id[..12]
    ));
    let timer = unsafe { SetTimer(null_mut(), 0, 200, Some(close_cancelled_dialog)) };
    ensure!(timer != 0, "无法创建发送确认窗口");
    APPROVAL_CANCELLED.with(|signal| signal.replace(Some(cancelled.clone())));
    let answer = unsafe {
        MessageBoxW(
            null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_ICONQUESTION | MB_YESNO | MB_DEFBUTTON2 | MB_SETFOREGROUND | MB_TOPMOST,
        )
    };
    unsafe { KillTimer(null_mut(), timer) };
    APPROVAL_CANCELLED.with(|signal| signal.replace(None));
    ensure!(
        answer == IDYES && !cancelled.load(Ordering::Relaxed),
        "未确认发送，未传出文件"
    );
    paths.into_iter().map(approved_file).collect()
}

fn approved_file(path: String) -> Result<String> {
    let resolved = std::fs::canonicalize(&path).with_context(|| format!("无法读取「{path}」"))?;
    let canonical = resolved.to_str().context("文件路径不能表示为文本")?;
    // A junction, network redirect, device path or hidden alternate name is not the file shown.
    ensure!(
        matches!(resolved.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::VerbatimDisk(_)))
            && canonical
                .strip_prefix(r"\\?\")
                .is_some_and(|name| name.eq_ignore_ascii_case(&path))
            && resolved.is_file(),
        "发送路径指向其他位置或不是普通文件，请指定实际文件路径：{path}"
    );
    Ok(canonical.to_owned())
}
