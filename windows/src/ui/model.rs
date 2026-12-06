//! `snapshot()` / `command()` 的 JSON 形状。界面只做容错读取，不解释网络协议。

use serde_json::{Map, Value};
use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTimeEx};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Platform {
    Windows,
    Android,
    #[default]
    Unknown,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum DeviceKind {
    Phone,
    Laptop,
    Desktop,
    #[default]
    Generic,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FileKind {
    Pdf,
    Image,
    Archive,
    Document,
    Generic,
}

impl FileKind {
    pub fn from_name(name: &str) -> Self {
        let ext = name
            .rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .unwrap_or_default();
        match ext.as_str() {
            "pdf" => Self::Pdf,
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "heic" | "tif" | "tiff" => {
                Self::Image
            }
            "zip" | "7z" | "rar" | "tar" | "gz" | "xz" | "zst" => Self::Archive,
            "doc" | "docx" | "txt" | "md" | "rtf" | "xls" | "xlsx" | "ppt" | "pptx" | "csv"
            | "json" | "toml" | "yaml" | "yml" => Self::Document,
            _ => Self::Generic,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Peer {
    pub id: String,
    pub name: String,
    pub online: bool,
    pub platform: Platform,
    pub private_ip: String,
    pub kind: DeviceKind,
}

#[derive(Clone, Debug, Default)]
pub struct SharedFile {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub peer: String,
    pub source: String,
    pub online: bool,
    pub mine: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Transfer {
    pub id: String,
    pub name: String,
    pub peer: String,
    pub device: String,
    pub direction: String,
    pub state: String,
    pub done: u64,
    pub size: u64,
    pub error: String,
    pub path: String,
    pub text: Option<String>,
    pub started_at: Option<String>,
    pub can_clean_partial: bool,
}

impl Transfer {
    pub fn is_active(&self) -> bool {
        matches!(
            self.state.as_str(),
            "preparing" | "sending" | "receiving" | "downloading" | "waiting"
        )
    }

    pub fn is_finished(&self) -> bool {
        matches!(self.state.as_str(), "saved" | "failed" | "cancelled")
    }

    pub fn is_saved(&self) -> bool {
        self.state == "saved"
    }

    pub fn saved_folder(&self) -> Option<&std::path::Path> {
        if self.is_saved()
            && matches!(self.direction.as_str(), "receive" | "download")
            && !self.path.is_empty()
        {
            return std::path::Path::new(&self.path).parent();
        }
        None
    }

    pub fn is_waiting(&self) -> bool {
        self.state == "waiting"
    }

    pub fn is_failed(&self) -> bool {
        self.state == "failed"
    }

    pub fn state_label(&self) -> String {
        match self.state.as_str() {
            "preparing" => "准备中".into(),
            "sending" => "正在发送".into(),
            "receiving" => "正在接收".into(),
            "downloading" => "正在下载".into(),
            "waiting" => "等待重连".into(),
            "saved" if self.direction == "send" => "对方已保存".into(),
            "saved" => "已保存到本机".into(),
            "failed" => {
                if self.error.trim().is_empty() {
                    "失败".into()
                } else {
                    format!("失败 · {}", friendly_error(&self.error))
                }
            }
            "cancelled" => "已取消".into(),
            other if other.is_empty() => "准备中".into(),
            other => other.to_string(),
        }
    }

    pub fn direction_label(&self) -> String {
        let device = if self.device.trim().is_empty() {
            "未知设备"
        } else {
            self.device.as_str()
        };
        match self.direction.as_str() {
            "send" => format!("发往 {device}"),
            "receive" => format!("接收自 {device}"),
            "download" => format!("从 {device} 下载"),
            _ => device.to_string(),
        }
    }

    pub fn percent(&self) -> u32 {
        if self.state == "saved" {
            return 100;
        }
        if self.size == 0 {
            return 0;
        }
        ((self.done.min(self.size) as f64 / self.size as f64) * 100.0).round() as u32
    }

    pub fn progress_text(&self) -> String {
        if self.size == 0 {
            format_size(self.done)
        } else {
            format!("{} / {}", format_size(self.done), format_size(self.size))
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub group: bool,
    pub group_revoked: bool,
    pub confirm_group_switch: bool,
    pub name: String,
    pub directory: String,
    pub receiving: bool,
    pub peers: Vec<Peer>,
    pub files: Vec<SharedFile>,
    pub transfers: Vec<Transfer>,
}

impl Snapshot {
    pub fn parse(value: &Value) -> Self {
        let mut snapshot = Snapshot {
            name: "本机".into(),
            ..Default::default()
        };
        let Some(map) = value.as_object() else {
            return snapshot;
        };
        snapshot.group = get_bool(map, "group");
        snapshot.group_revoked = get_bool(map, "group_revoked");
        snapshot.confirm_group_switch = get_bool(map, "confirm_group_switch");
        snapshot.name = non_empty(get_str(map, "name"), "本机");
        snapshot.directory = get_str(map, "directory");
        snapshot.receiving = get_bool(map, "receiving");

        if let Some(peers) = map.get("peers").and_then(Value::as_array) {
            for peer in peers {
                let Some(p) = peer.as_object() else { continue };
                let id = get_str(p, "id");
                if id.is_empty() {
                    continue;
                }
                let platform = match get_str(p, "platform").to_ascii_lowercase().as_str() {
                    "windows" | "win" => Platform::Windows,
                    "android" => Platform::Android,
                    _ => Platform::Unknown,
                };
                let kind = match get_str(p, "kind").to_ascii_lowercase().as_str() {
                    "phone" | "mobile" => DeviceKind::Phone,
                    "laptop" | "notebook" => DeviceKind::Laptop,
                    "desktop" | "pc" => DeviceKind::Desktop,
                    _ => match platform {
                        Platform::Android => DeviceKind::Phone,
                        Platform::Windows => DeviceKind::Desktop,
                        Platform::Unknown => DeviceKind::Generic,
                    },
                };
                snapshot.peers.push(Peer {
                    private_ip: peer
                        .get("private_ip")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    id,
                    name: non_empty(get_str(p, "name"), "未命名设备"),
                    online: get_bool(p, "online"),
                    platform,
                    kind,
                });
            }
        }

        if let Some(files) = map.get("files").and_then(Value::as_array) {
            for file in files {
                let Some(f) = file.as_object() else { continue };
                let id = get_str(f, "id");
                if id.is_empty() {
                    continue;
                }
                snapshot.files.push(SharedFile {
                    id,
                    name: non_empty(get_str(f, "name"), "未命名文件"),
                    size: get_u64(f, "size"),
                    peer: get_str(f, "peer"),
                    source: non_empty(get_str(f, "source"), "未知来源"),
                    online: get_bool(f, "online"),
                    mine: get_bool(f, "mine"),
                });
            }
        }

        if let Some(transfers) = map.get("transfers").and_then(Value::as_array) {
            for transfer in transfers {
                let Some(t) = transfer.as_object() else {
                    continue;
                };
                let id = get_str(t, "id");
                if id.is_empty() {
                    continue;
                }
                snapshot.transfers.push(Transfer {
                    id,
                    name: non_empty(get_str(t, "name"), "未命名文件"),
                    peer: get_str(t, "peer"),
                    device: get_str(t, "device"),
                    direction: get_str(t, "direction"),
                    state: get_str(t, "state"),
                    done: get_u64(t, "done"),
                    size: get_u64(t, "size"),
                    error: get_str(t, "error"),
                    path: get_str(t, "path"),
                    text: t.get("text").and_then(Value::as_str).map(str::to_owned),
                    started_at: local_transfer_time(get_u64(t, "createdAt")),
                    can_clean_partial: get_bool(t, "canCleanPartial"),
                });
            }
        }

        snapshot
    }

    pub fn peer(&self, id: &str) -> Option<&Peer> {
        self.peers.iter().find(|p| p.id == id)
    }

    pub fn local_name(&self) -> &str {
        if self.name.trim().is_empty() {
            "本机"
        } else {
            &self.name
        }
    }

    pub fn active_transfers(&self) -> usize {
        self.transfers.iter().filter(|t| t.is_active()).count()
    }

    pub fn failed_transfers(&self) -> usize {
        self.transfers.iter().filter(|t| t.is_failed()).count()
    }

    pub fn waiting_transfers(&self) -> usize {
        self.transfers.iter().filter(|t| t.is_waiting()).count()
    }
}

fn obj(value: &Value) -> Option<&Map<String, Value>> {
    value.as_object()
}

fn get_str(map: &Map<String, Value>, key: &str) -> String {
    match map.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

fn get_bool(map: &Map<String, Value>, key: &str) -> bool {
    match map.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        Some(Value::String(s)) => matches!(s.as_str(), "1" | "true" | "yes"),
        _ => false,
    }
}

fn get_u64(map: &Map<String, Value>, key: &str) -> u64 {
    match map.get(key) {
        Some(Value::Number(n)) => n
            .as_u64()
            .or_else(|| n.as_i64().map(|v| v.max(0) as u64))
            .or_else(|| n.as_f64().map(|v| v.max(0.0) as u64))
            .unwrap_or(0),
        Some(Value::String(s)) => s.parse().unwrap_or(0),
        _ => 0,
    }
}

fn non_empty(value: String, fallback: &str) -> String {
    if value.trim().is_empty() {
        fallback.to_string()
    } else {
        value
    }
}

fn local_transfer_time(epoch_ms: u64) -> Option<String> {
    if epoch_ms == 0 {
        return None;
    }
    // FILETIME uses 100 ns ticks since 1601-01-01 UTC.
    let ticks = epoch_ms
        .checked_add(11_644_473_600_000)?
        .checked_mul(10_000)?;
    let file_time = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    unsafe {
        if FileTimeToSystemTime(&file_time, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTimeEx(std::ptr::null(), &utc, &mut local) == 0
        {
            return None;
        }
    }
    Some(format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute, local.wSecond
    ))
}

pub fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

/// 后端错误码转成用户可理解的短句；未知文本原样显示。
pub fn friendly_error(error: &str) -> String {
    let text = error.trim();
    match text {
        "forbidden" => "没有访问权限".into(),
        "not_found" => "文件已不可用".into(),
        "changed" => "源文件已变化".into(),
        "no_space" => "接收目录空间不足".into(),
        "io" => "目录不可写或读取失败".into(),
        "bad_request" => "请求无效".into(),
        "busy" => "设备正忙，请稍后重试".into(),
        "" => "未知错误".into(),
        other => other.to_string(),
    }
}

pub fn file_key(peer: &str, id: &str) -> String {
    format!("{peer}\u{1f}{id}")
}

/// 设备图标：优先使用 `kind`，其次 `platform`，缺失时用通用线框。
pub fn device_kind(kind: DeviceKind) -> DeviceKind {
    kind
}

#[allow(dead_code)]
fn _keep_obj_helper(value: &Value) -> bool {
    obj(value).is_some()
}
