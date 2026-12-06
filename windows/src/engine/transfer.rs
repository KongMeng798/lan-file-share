//! File transfer workers for direct push and shared-file download.
//!
//! Source bytes are hashed before a transfer, every received byte is written
//! to a temporary file inside the configured receive directory, and the final
//! name is only allocated after the whole file has been hashed and synced.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
#[cfg(test)]
use sha2::{Digest, Sha256};

use super::proto::{
    PeerCtx, ServerTlsStream, WireError, WireResult, connect_routes, read_frame, write_frame,
};
use super::shares;
use super::state::FileEntry;
#[cfg(test)]
use super::util::hex_lower;
use super::util::{
    available_space, file_name_of, is_lower_hex_32, is_lower_hex_64, move_no_replace, now_ms,
    random_hex, read_json_file, unique_destination, validate_basename, write_json_file,
};
use super::{Inner, PeerRoutes};

const BUFFER_SIZE: usize = 64 * 1024;
const MAX_TASKS: usize = 400;
const RECEIPTS_FILE: &str = "receipts.json";
const HISTORY_FILE: &str = "transfer-history.json";
const RESUME_ATTEMPTS: u32 = 20;
const RETRY_BASE_MS: u64 = 300;
const RETRY_MAX_MS: u64 = 3000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Send,
    Receive,
    Download,
}

impl Direction {
    fn as_str(self) -> &'static str {
        match self {
            Self::Send => "send",
            Self::Receive => "receive",
            Self::Download => "download",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    Preparing,
    Waiting,
    Sending,
    Receiving,
    Downloading,
    Saved,
    Failed,
    Cancelled,
}

impl TaskState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Preparing => "preparing",
            Self::Waiting => "waiting",
            Self::Sending => "sending",
            Self::Receiving => "receiving",
            Self::Downloading => "downloading",
            Self::Saved => "saved",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    fn is_active(self) -> bool {
        matches!(
            self,
            Self::Preparing | Self::Waiting | Self::Sending | Self::Receiving | Self::Downloading
        )
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    pub key: Option<String>,
    pub name: String,
    pub peer: String,
    pub device: String,
    pub direction: Direction,
    pub state: TaskState,
    pub done: u64,
    pub size: u64,
    pub error: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default)]
    pub created_at: u64,
    #[serde(skip)]
    pub file_id: Option<String>,
    #[serde(skip)]
    pub sha256: String,
    #[serde(skip)]
    pub temp: Option<PathBuf>,
    #[serde(skip)]
    pub cancel: Arc<AtomicBool>,
}

impl Task {
    fn to_value(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "peer": self.peer,
            "device": self.device,
            "direction": self.direction.as_str(),
            "state": self.state.as_str(),
            "done": self.done,
            "size": self.size,
            "error": self.error,
            "path": self.path,
            "text": self.text,
            "createdAt": self.created_at,
            "canCleanPartial": self.state == TaskState::Failed
                && self.done > 0 && self.temp.is_some(),
        })
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }
}

#[derive(Debug, Default)]
pub struct TaskTable {
    tasks: Vec<Arc<Mutex<Task>>>,
    saved_history: Vec<Value>,
}

impl TaskTable {
    pub fn load(data_dir: &Path) -> Result<Self> {
        let mut tasks: Vec<Task> =
            read_json_file(&data_dir.join(HISTORY_FILE))?.unwrap_or_default();
        tasks.retain(|task| !task.state.is_active());
        let first = tasks.len().saturating_sub(MAX_TASKS);
        Ok(Self {
            tasks: tasks
                .drain(first..)
                .map(|task| Arc::new(Mutex::new(task)))
                .collect(),
            ..Self::default()
        })
    }

    pub fn save_history(&mut self, data_dir: &Path) -> Result<()> {
        let mut history = Vec::new();
        for task in &self.tasks {
            let task = task.lock().unwrap_or_else(|poison| poison.into_inner());
            if !task.state.is_active() {
                history.push(serde_json::to_value(&*task)?);
            }
        }
        if self.saved_history != history {
            write_json_file(&data_dir.join(HISTORY_FILE), &history)?;
            self.saved_history = history;
        }
        Ok(())
    }

    pub fn add(
        &mut self,
        key: Option<String>,
        name: String,
        peer: String,
        device: String,
        direction: Direction,
        size: u64,
    ) -> Arc<Mutex<Task>> {
        while self.tasks.len() >= MAX_TASKS {
            let position = self.tasks.iter().position(|task| {
                task.lock()
                    .map(|task| !task.state.is_active())
                    .unwrap_or(false)
            });
            match position {
                Some(position) => {
                    self.tasks.remove(position);
                }
                None => break,
            }
        }
        let task = Arc::new(Mutex::new(Task {
            id: random_hex(16).unwrap_or_else(|_| format!("{:032x}", now_ms())),
            key,
            name,
            peer,
            device,
            direction,
            state: TaskState::Preparing,
            done: 0,
            size,
            error: String::new(),
            path: String::new(),
            text: None,
            created_at: now_ms(),
            file_id: None,
            sha256: String::new(),
            temp: None,
            cancel: Arc::new(AtomicBool::new(false)),
        }));
        self.tasks.push(task.clone());
        task
    }

    fn record_text(
        &mut self,
        data_dir: &Path,
        peer: &str,
        device: String,
        direction: Direction,
        text: &str,
    ) -> Result<()> {
        let previous = self.tasks.clone();
        let size = text.len() as u64;
        let record = self.add(
            None,
            "文本信息".into(),
            peer.into(),
            device,
            direction,
            size,
        );
        {
            let mut record = record.lock().unwrap_or_else(|error| error.into_inner());
            record.text = Some(text.into());
            record.state = TaskState::Saved;
            record.done = size;
        }
        if let Err(error) = self.save_history(data_dir) {
            self.tasks = previous;
            return Err(error);
        }
        Ok(())
    }

    pub fn snapshot(&self) -> Vec<Value> {
        self.tasks
            .iter()
            .rev()
            .filter_map(|task| task.lock().ok().map(|task| task.to_value()))
            .collect()
    }

    pub fn cancel(&self, id: &str) -> bool {
        for task in &self.tasks {
            let Ok(mut task) = task.lock() else {
                continue;
            };
            if task.id != id {
                continue;
            }
            if task.state == TaskState::Saved {
                return true;
            }
            task.cancel.store(true, Ordering::SeqCst);
            if !task.state.is_active() {
                task.state = TaskState::Cancelled;
                if let Some(temp) = &task.temp {
                    let _ = fs::remove_file(temp);
                }
                task.done = 0;
                task.error = "已取消".to_string();
            }
            return true;
        }
        false
    }

    pub fn by_key(&self, key: &str) -> Option<Arc<Mutex<Task>>> {
        self.tasks
            .iter()
            .rev()
            .find(|task| {
                task.lock()
                    .map(|task| task.key.as_deref() == Some(key))
                    .unwrap_or(false)
            })
            .cloned()
    }

    fn active_key(&self, key: &str) -> bool {
        self.tasks.iter().any(|task| {
            task.lock()
                .map(|task| task.key.as_deref() == Some(key) && task.state.is_active())
                .unwrap_or(false)
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Receipt {
    pub key: String,
    pub path: String,
    pub size: u64,
    pub sha256: String,
    #[serde(default)]
    pub saved_ms: u64,
}

#[derive(Debug, Serialize, Deserialize)]
struct ReceiptFile {
    version: u32,
    receipts: Vec<Receipt>,
}

pub fn load_receipts(data_dir: &Path) -> Result<BTreeMap<String, Receipt>> {
    let Some(stored) = read_json_file::<ReceiptFile>(&data_dir.join(RECEIPTS_FILE))? else {
        return Ok(BTreeMap::new());
    };
    if stored.version != 1 {
        bail!("接收收据版本不受支持");
    }
    let mut receipts = BTreeMap::new();
    for receipt in stored.receipts {
        if is_lower_hex_64(&receipt.sha256)
            && Path::new(&receipt.path).is_file()
            && fs::metadata(&receipt.path)
                .map(|metadata| metadata.len() == receipt.size)
                .unwrap_or(false)
        {
            receipts.insert(receipt.key.clone(), receipt);
        }
    }
    Ok(receipts)
}

pub fn save_receipts(data_dir: &Path, receipts: &BTreeMap<String, Receipt>) -> Result<()> {
    let mut values = receipts.values().cloned().collect::<Vec<_>>();
    values.sort_by_key(|receipt| receipt.saved_ms);
    if values.len() > 2048 {
        values.drain(..values.len() - 2048);
    }
    let stored = ReceiptFile {
        version: 1,
        receipts: values,
    };
    write_json_file(&data_dir.join(RECEIPTS_FILE), &stored)
}

fn receive_key(peer_id: &str, file: &FileEntry) -> String {
    format!("recv|{peer_id}|{}|{}", file.id, file.sha256)
}

fn download_key(peer_id: &str, file: &FileEntry) -> String {
    format!("get|{peer_id}|{}|{}", file.id, file.sha256)
}

fn temp_path(
    directory: &Path,
    prefix: &str,
    peer_id: &str,
    file_id: &str,
    sha256: &str,
) -> PathBuf {
    directory.join(format!(
        ".lanfile-{prefix}-{}-{file_id}-{sha256}.part",
        &peer_id[..peer_id.len().min(16)]
    ))
}

fn authorized(inner: &Inner, peer_id: &str) -> bool {
    let state = inner.lock_state();
    state
        .group
        .as_ref()
        .is_some_and(|group| group.is_member(inner.identity.id()) && group.is_member(peer_id))
}

pub const MAX_TEXT_BYTES: usize = 4096;

pub fn is_transfer_text_valid(text: &str) -> bool {
    let whitespace = |c| matches!(c, b' ' | b'\r' | b'\n' | b'\t');
    text.len() <= MAX_TEXT_BYTES
        && !text.bytes().all(whitespace)
        && !text
            .bytes()
            .any(|c| (c < b' ' && !whitespace(c)) || c == 0x7f)
}

pub(super) fn send_text(inner: &Inner, peer_id: &str, text: &str) -> Result<Value> {
    if !is_transfer_text_valid(text) {
        bail!("请输入有效文本，且不超过 4 KB");
    }
    if !is_lower_hex_64(peer_id) || peer_id == inner.identity.id() {
        bail!("设备 ID 无效");
    }
    let (routes, device) = match peer_target(inner, peer_id, None) {
        Ok(target) => target,
        Err(TargetError::Forbidden) => bail!("对方不是设备组成员"),
        Err(_) => bail!("对方不在线，无法发送"),
    };
    let mut stream =
        connect_routes(inner, peer_id, routes).map_err(|_| anyhow::anyhow!("无法连接对方设备"))?;
    let unconfirmed = |_| anyhow::anyhow!("未收到对方确认，请先核对对方记录再重发");
    write_frame(&mut stream, &json!({"op": "text", "text": text})).map_err(unconfirmed)?;
    let response = read_frame(&mut stream).map_err(unconfirmed)?;
    if response["ok"] != true {
        match response["error"].as_str() {
            Some("bad_request") => bail!("对方不支持接收文本，请更新对方应用"),
            Some("forbidden") => bail!("对方拒绝接收，请检查配对状态"),
            Some("io" | "no_space") => bail!("对方无法保存文本"),
            Some("busy") => bail!("设备正忙，请稍后重试"),
            _ => bail!("未收到对方确认，请先核对对方记录再重发"),
        }
    }
    let history_saved = inner
        .lock_tasks()
        .record_text(&inner.data_dir, peer_id, device, Direction::Send, text)
        .is_ok();
    Ok(json!({"ok": true, "history_saved": history_saved}))
}

pub(super) fn handle_text(
    inner: &Inner,
    peer: &PeerCtx,
    request: &Value,
    stream: &mut ServerTlsStream,
) -> WireResult<()> {
    if !authorized(inner, &peer.id) {
        return Err(WireError::Forbidden);
    }
    let text = request["text"]
        .as_str()
        .filter(|text| is_transfer_text_valid(text))
        .ok_or(WireError::BadRequest)?;
    let device = inner
        .lock_state()
        .peers
        .get(&peer.id)
        .map(|peer| peer.name.clone())
        .unwrap_or_else(|| "设备".into());
    inner
        .lock_tasks()
        .record_text(&inner.data_dir, &peer.id, device, Direction::Receive, text)
        .map_err(|_| WireError::Io)?;
    write_frame(stream, &json!({"ok": true}))
}

/// Starts one background worker for a multi-file direct send. Every file has
/// its own task row and result; one failure does not mark the others failed.
pub fn start_send(inner: &Arc<Inner>, peer_id: &str, paths: &[String]) -> Result<Vec<String>> {
    if !is_lower_hex_64(peer_id) {
        bail!("设备 ID 无效");
    }
    if peer_id == inner.identity.id() {
        bail!("不能发送给本机");
    }
    let device = match peer_target(inner, peer_id, None) {
        Ok((_, device)) => device,
        Err(TargetError::Forbidden) => bail!("对方不是设备组成员"),
        Err(_) => bail!("对方不在线，无法发送"),
    };
    let mut files = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for path in paths {
        let path = PathBuf::from(path);
        if !path.is_absolute() {
            bail!("发送路径必须是绝对路径");
        }
        let canonical =
            fs::canonicalize(&path).with_context(|| format!("无法读取 {}", path.display()))?;
        if !canonical.is_file() {
            bail!("只能发送文件：{}", path.display());
        }
        let name = file_name_of(&canonical)?;
        let size = fs::metadata(&canonical)?.len();
        if !seen.insert(canonical.clone()) {
            continue;
        }
        files.push((canonical, name, size));
    }
    if files.is_empty() {
        bail!("没有可发送的文件");
    }
    let file_ids = files
        .iter()
        .map(|_| random_hex(16))
        .collect::<Result<Vec<_>>>()?;
    let tasks = {
        let mut table = inner.lock_tasks();
        files
            .iter()
            .zip(file_ids)
            .map(|((_, name, size), file_id)| {
                let task = table.add(
                    None,
                    name.clone(),
                    peer_id.to_string(),
                    device.clone(),
                    Direction::Send,
                    *size,
                );
                task.lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .file_id = Some(file_id);
                task
            })
            .collect::<Vec<_>>()
    };
    let ids = tasks
        .iter()
        .map(|task| {
            task.lock()
                .unwrap_or_else(|error| error.into_inner())
                .id
                .clone()
        })
        .collect();
    let inner = inner.clone();
    let peer_id = peer_id.to_string();
    std::thread::spawn(move || {
        for ((path, name, _size), task) in files.into_iter().zip(tasks) {
            send_one(&inner, &peer_id, &path, &name, &task);
            inner.save_transfer_history();
        }
    });
    Ok(ids)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TargetError {
    Forbidden,
    Offline,
    Changed,
}

#[derive(Debug)]
enum AttemptOutcome {
    Done,
    Retry,
    Fatal(String),
    Cancelled,
}

/// Resolves all connection hints for the same authenticated peer.
/// Membership is re-checked on every resume attempt.
fn peer_target(
    inner: &Inner,
    peer_id: &str,
    expected: Option<&FileEntry>,
) -> Result<(PeerRoutes, String), TargetError> {
    let state = inner.lock_state();
    let Some(group) = state.group.as_ref() else {
        return Err(TargetError::Forbidden);
    };
    if !group.is_member(inner.identity.id()) || !group.is_member(peer_id) {
        return Err(TargetError::Forbidden);
    }
    let Some(peer) = state.peers.get(peer_id) else {
        return Err(TargetError::Offline);
    };
    if let Some(expected) = expected
        && !peer.files.iter().any(|file| {
            file.id == expected.id && file.sha256 == expected.sha256 && file.size == expected.size
        })
    {
        return Err(TargetError::Changed);
    }
    let routes = inner.peer_routes(peer);
    if routes.iter().all(Option::is_none) {
        return Err(TargetError::Offline);
    }
    Ok((routes, peer.name.clone()))
}

fn retry_delay(attempt: u32) -> Duration {
    let shift = attempt.saturating_sub(1).min(4);
    Duration::from_millis(
        RETRY_BASE_MS
            .saturating_mul(1u64 << shift)
            .min(RETRY_MAX_MS),
    )
}

/// Waits before an automatic resume attempt, checking cancellation often.
fn retry_wait(task: &Arc<Mutex<Task>>, attempt: u32) -> bool {
    let deadline = Instant::now() + retry_delay(attempt);
    loop {
        if task_cancelled(task) {
            return false;
        }
        let now = Instant::now();
        if now >= deadline {
            return true;
        }
        std::thread::sleep((deadline - now).min(Duration::from_millis(100)));
    }
}

fn source_matches(path: &Path, snapshot: &shares::FileSnapshot) -> bool {
    fs::metadata(path)
        .map(|metadata| {
            metadata.is_file()
                && metadata.len() == snapshot.size
                && modified_ms(&metadata) == snapshot.modified_ms
        })
        .unwrap_or(false)
}

fn send_one(inner: &Arc<Inner>, peer_id: &str, path: &Path, name: &str, task: &Arc<Mutex<Task>>) {
    let file_id = {
        let task = task.lock().unwrap_or_else(|poison| poison.into_inner());
        task.file_id.clone()
    };
    let Some(file_id) = file_id.filter(|id| is_lower_hex_32(id)) else {
        return fail_task(task, "发送任务 ID 无效".to_string());
    };
    {
        let mut task = task.lock().unwrap_or_else(|poison| poison.into_inner());
        if task.cancelled() {
            task.state = TaskState::Cancelled;
            task.error = "已取消".to_string();
            return;
        }
        task.state = TaskState::Preparing;
        task.name = name.to_string();
        task.sha256.clear();
    }
    let snapshot = match shares::hash_file(path) {
        Ok(snapshot) => snapshot,
        Err(error) => return fail_task(task, format!("读取源文件失败：{error}")),
    };
    if !source_matches(path, &snapshot) {
        return fail_task(task, "源文件在准备过程中发生变化".to_string());
    }
    {
        let mut task = task.lock().unwrap_or_else(|poison| poison.into_inner());
        if task.cancelled() {
            task.state = TaskState::Cancelled;
            task.error = "已取消".to_string();
            return;
        }
        task.sha256 = snapshot.sha256.clone();
        task.size = snapshot.size;
        task.state = TaskState::Waiting;
    }

    let mut established = false;
    let mut attempt = 0u32;
    loop {
        if task_cancelled(task) {
            return cancel_send(task);
        }
        if attempt > 0 {
            if !source_matches(path, &snapshot) {
                return fail_task(task, "源文件已变化，无法继续续传".to_string());
            }
            {
                let mut task = task.lock().unwrap_or_else(|poison| poison.into_inner());
                task.state = TaskState::Waiting;
                task.error = "连接中断，正在自动续传".to_string();
            }
            if !retry_wait(task, attempt) {
                return cancel_send(task);
            }
        }
        let (routes, device) = match peer_target(inner, peer_id, None) {
            Ok(target) => target,
            Err(TargetError::Forbidden) => {
                return fail_task(task, "对方没有授权这次传输".to_string());
            }
            Err(TargetError::Changed) => {
                return fail_task(task, "源文件版本已变化".to_string());
            }
            Err(TargetError::Offline) => {
                if !established {
                    return fail_task(task, "对方不在线，无法发送".to_string());
                }
                attempt += 1;
                if attempt > RESUME_ATTEMPTS {
                    return fail_task(task, "连接中断，自动续传失败".to_string());
                }
                continue;
            }
        };
        {
            let mut task = task.lock().unwrap_or_else(|poison| poison.into_inner());
            task.device = device;
            task.error.clear();
        }
        match send_attempt(
            inner,
            peer_id,
            routes,
            path,
            name,
            &snapshot,
            &file_id,
            task,
            &mut established,
        ) {
            AttemptOutcome::Done => return,
            AttemptOutcome::Cancelled => return cancel_send(task),
            AttemptOutcome::Fatal(message) => return fail_task(task, message),
            AttemptOutcome::Retry => {
                attempt += 1;
                if attempt > RESUME_ATTEMPTS {
                    return fail_task(task, "连接中断，自动续传失败".to_string());
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn send_attempt(
    inner: &Arc<Inner>,
    peer_id: &str,
    routes: PeerRoutes,
    path: &Path,
    name: &str,
    snapshot: &shares::FileSnapshot,
    file_id: &str,
    task: &Arc<Mutex<Task>>,
    established: &mut bool,
) -> AttemptOutcome {
    let mut stream = match connect_routes(inner, peer_id, routes) {
        Ok(stream) => stream,
        Err(WireError::Forbidden) => {
            return AttemptOutcome::Fatal("TLS 身份校验失败".to_string());
        }
        Err(error) => {
            return if *established {
                AttemptOutcome::Retry
            } else {
                AttemptOutcome::Fatal(connect_message(error))
            };
        }
    };
    // The TLS connection exists: the peer may already own a resumable task.
    *established = true;
    let request = json!({
        "op": "push",
        "file": {
            "id": file_id,
            "name": name,
            "size": snapshot.size,
            "sha256": snapshot.sha256,
        },
    });
    if write_frame(&mut stream, &request).is_err() {
        return AttemptOutcome::Retry;
    }
    if task_cancelled(task) {
        return AttemptOutcome::Cancelled;
    }
    let response = match read_frame(&mut stream) {
        Ok(response) => response,
        Err(_) => return AttemptOutcome::Retry,
    };
    if response.get("ok").and_then(Value::as_bool) != Some(true) {
        if response.get("error").and_then(Value::as_str) == Some("busy") {
            return AttemptOutcome::Retry;
        }
        return AttemptOutcome::Fatal(response_error(&response, "接收端拒绝接收"));
    }
    let complete = response
        .get("complete")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let offset = response.get("offset").and_then(Value::as_u64).unwrap_or(0);
    if complete {
        let mut task = task.lock().unwrap_or_else(|poison| poison.into_inner());
        task.state = TaskState::Saved;
        task.done = task.size;
        task.error.clear();
        return AttemptOutcome::Done;
    }
    if offset > snapshot.size {
        return AttemptOutcome::Fatal("接收端返回的续传位置无效".to_string());
    }
    {
        let mut task = task.lock().unwrap_or_else(|poison| poison.into_inner());
        task.state = TaskState::Sending;
        task.done = offset;
    }

    let mut source = match File::open(path) {
        Ok(file) => file,
        Err(error) => return AttemptOutcome::Fatal(format!("打开源文件失败：{error}")),
    };
    if offset > 0 && source.seek(SeekFrom::Start(offset)).is_err() {
        return AttemptOutcome::Fatal("无法定位源文件续传位置".to_string());
    }
    let mut remaining = snapshot.size.saturating_sub(offset);
    let mut buffer = vec![0u8; BUFFER_SIZE];
    while remaining > 0 {
        if task_cancelled(task) {
            return AttemptOutcome::Cancelled;
        }
        let want = remaining.min(buffer.len() as u64) as usize;
        let read = match source.read(&mut buffer[..want]) {
            Ok(0) => return AttemptOutcome::Fatal("源文件在发送过程中被截断".to_string()),
            Ok(read) => read,
            Err(error) => return AttemptOutcome::Fatal(format!("读取源文件失败：{error}")),
        };
        if stream.write_all(&buffer[..read]).is_err() {
            return AttemptOutcome::Retry;
        }
        remaining -= read as u64;
        let mut task = task.lock().unwrap_or_else(|poison| poison.into_inner());
        task.done = task.done.saturating_add(read as u64).min(task.size);
    }
    let _ = stream.flush();
    if !source_matches(path, snapshot) {
        return AttemptOutcome::Fatal("源文件在发送过程中发生变化".to_string());
    }
    match read_frame(&mut stream) {
        Ok(value) if value.get("ok").and_then(Value::as_bool) == Some(true) => {
            let mut task = task.lock().unwrap_or_else(|poison| poison.into_inner());
            task.state = TaskState::Saved;
            task.done = task.size;
            task.error.clear();
            AttemptOutcome::Done
        }
        Ok(value) => AttemptOutcome::Fatal(response_error(&value, "接收端保存失败")),
        Err(_) => AttemptOutcome::Retry,
    }
}

/// Server side of `push`. The response offset is sent before any raw bytes;
/// the final frame is only sent after the received file has been verified and
/// moved to its final, non-overwriting name.
pub fn handle_push(
    inner: &Inner,
    peer: &PeerCtx,
    request: &Value,
    stream: &mut ServerTlsStream,
) -> WireResult<()> {
    let result = receive_push(inner, peer, request, stream);
    if result.is_err() {
        inner.save_transfer_history();
    }
    result
}

fn receive_push(
    inner: &Inner,
    peer: &PeerCtx,
    request: &Value,
    stream: &mut ServerTlsStream,
) -> WireResult<()> {
    if !authorized(inner, &peer.id) {
        return Err(WireError::Forbidden);
    }
    let value = request.get("file").ok_or(WireError::BadRequest)?;
    let file = FileEntry::parse(value).ok_or(WireError::BadRequest)?;
    file.validate().map_err(|_| WireError::BadRequest)?;

    let (receive_dir, device) = {
        let state = inner.lock_state();
        let device = state
            .peers
            .get(&peer.id)
            .map(|peer| peer.name.clone())
            .unwrap_or_else(|| "设备".to_string());
        (state.receive_dir.clone(), device)
    };
    fs::create_dir_all(&receive_dir).map_err(|error| WireError::from_io(&error))?;
    let key = receive_key(&peer.id, &file);
    {
        let table = inner.lock_tasks();
        if table.active_key(&key) {
            return Err(WireError::Busy);
        }
    }

    let receipt = inner.lock_receipts().get(&key).cloned();
    if let Some(receipt) = receipt {
        if receipt.size == file.size && receipt.sha256 == file.sha256 && receipt_matches(&receipt) {
            mark_receipt_task(inner, &key, &file, &peer.id, &device, &receipt.path);
            inner.save_transfer_history();
            return write_frame(
                stream,
                &json!({"ok": true, "offset": file.size, "complete": true}),
            );
        }
        let mut receipts = inner.lock_receipts();
        receipts.remove(&key);
        let _ = save_receipts(&inner.data_dir, &receipts);
    }

    let temp = temp_path(&receive_dir, "recv", &peer.id, &file.id, &file.sha256);
    let offset = match fs::metadata(&temp) {
        Ok(metadata) if metadata.len() <= file.size => metadata.len(),
        Ok(_) => {
            let _ = fs::remove_file(&temp);
            0
        }
        Err(_) => 0,
    };
    if let Some(available) = available_space(&receive_dir)
        && available < file.size.saturating_sub(offset)
    {
        mark_receive_failed(inner, &key, &file, &peer.id, &device, "接收目录空间不足");
        return Err(WireError::NoSpace);
    }
    let task = {
        let mut table = inner.lock_tasks();
        if table.active_key(&key) {
            return Err(WireError::Busy);
        }
        let task = match table.by_key(&key) {
            Some(task) => task,
            None => table.add(
                Some(key.clone()),
                file.name.clone(),
                peer.id.clone(),
                device.clone(),
                Direction::Receive,
                file.size,
            ),
        };
        {
            let mut task = task.lock().unwrap_or_else(|poison| poison.into_inner());
            task.state = TaskState::Receiving;
            task.done = offset;
            task.size = file.size;
            task.file_id = Some(file.id.clone());
            task.sha256 = file.sha256.clone();
            task.temp = Some(temp.clone());
            task.error.clear();
            task.path.clear();
            task.cancel.store(false, Ordering::SeqCst);
        }
        task
    };
    if let Err(error) = write_frame(
        stream,
        &json!({"ok": true, "offset": offset, "complete": false}),
    ) {
        finish_receive_error(&task, "连接中断，可重试续传".to_string());
        return Err(error);
    }

    let mut output = match OpenOptions::new().create(true).write(true).open(&temp) {
        Ok(file) => file,
        Err(error) => {
            finish_receive_error(&task, wire_message(WireError::from_io(&error), "无法写入"));
            return Err(WireError::from_io(&error));
        }
    };
    if offset > 0
        && (output.set_len(offset).is_err() || output.seek(SeekFrom::Start(offset)).is_err())
    {
        finish_receive_error(&task, "接收临时文件状态异常".to_string());
        return Err(WireError::Io);
    }
    let mut remaining = file.size.saturating_sub(offset);
    let mut buffer = vec![0u8; BUFFER_SIZE];
    while remaining > 0 {
        if task_cancelled(&task) {
            drop(output);
            let _ = fs::remove_file(&temp);
            finish_receive_cancelled(&task);
            return Err(WireError::Io);
        }
        let want = remaining.min(buffer.len() as u64) as usize;
        let read = match stream.read(&mut buffer[..want]) {
            Ok(0) => {
                finish_receive_error(&task, "连接中断，可重试续传".to_string());
                return Err(WireError::Io);
            }
            Ok(read) => read,
            Err(error) => {
                finish_receive_error(&task, "连接中断，可重试续传".to_string());
                return Err(WireError::from_io(&error));
            }
        };
        if let Err(error) = output.write_all(&buffer[..read]) {
            finish_receive_error(&task, wire_message(WireError::from_io(&error), "写入失败"));
            return Err(WireError::from_io(&error));
        }
        remaining -= read as u64;
        let mut task_guard = task.lock().unwrap_or_else(|poison| poison.into_inner());
        task_guard.done = task_guard.done.saturating_add(read as u64).min(file.size);
    }
    if let Err(error) = output.flush().and_then(|_| output.sync_all()) {
        finish_receive_error(&task, wire_message(WireError::from_io(&error), "写入失败"));
        return Err(WireError::from_io(&error));
    }
    drop(output);
    let actual = match shares::hash_file(&temp) {
        Ok(snapshot) => snapshot,
        Err(error) => {
            finish_receive_error(&task, format!("校验失败：{error}"));
            return Err(WireError::Io);
        }
    };
    if actual.size != file.size || actual.sha256 != file.sha256 {
        let _ = fs::remove_file(&temp);
        finish_receive_error(&task, "传输内容校验失败".to_string());
        return Err(WireError::Changed);
    }
    if task_cancelled(&task) {
        let _ = fs::remove_file(&temp);
        finish_receive_cancelled(&task);
        return Err(WireError::Io);
    }
    let final_path = match finalize(&receive_dir, &file.name, &temp) {
        Ok(path) => path,
        Err(error) => {
            finish_receive_error(&task, format!("保存失败：{error}"));
            return Err(WireError::from_io(&error));
        }
    };
    {
        let mut receipts = inner.lock_receipts();
        receipts.insert(
            key.clone(),
            Receipt {
                key,
                path: final_path.to_string_lossy().into_owned(),
                size: file.size,
                sha256: file.sha256.clone(),
                saved_ms: now_ms(),
            },
        );
        let _ = save_receipts(&inner.data_dir, &receipts);
    }
    {
        let mut task = task.lock().unwrap_or_else(|poison| poison.into_inner());
        task.state = TaskState::Saved;
        task.done = file.size;
        task.path = final_path.to_string_lossy().into_owned();
        task.error.clear();
    }
    inner.save_transfer_history();
    write_frame(stream, &json!({"ok": true}))
}

/// Client side of `get`. The shared source is verified by the server before
/// the file entry response; the download is hashed and finalized locally.
pub fn start_download(inner: &Arc<Inner>, peer_id: &str, file_id: &str) -> Result<()> {
    if !is_lower_hex_64(peer_id) {
        bail!("设备 ID 无效");
    }
    if !is_lower_hex_32(file_id) {
        bail!("共享文件 ID 无效");
    }
    if !authorized(inner, peer_id) {
        bail!("对方不是设备组成员");
    }
    let (device, routes, files) = {
        let state = inner.lock_state();
        let peer = state
            .peers
            .get(peer_id)
            .ok_or_else(|| anyhow::anyhow!("设备不在设备组内"))?;
        (
            peer.name.clone(),
            inner.peer_routes(peer),
            peer.files.clone(),
        )
    };
    let file = files
        .iter()
        .find(|file| file.id == file_id)
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("对方没有共享这个文件"))?;
    file.validate()?;
    if routes.iter().all(Option::is_none) {
        bail!("对方不在线，无法下载");
    }
    let key = download_key(peer_id, &file);
    let task = {
        let mut table = inner.lock_tasks();
        if table.active_key(&key) {
            bail!("这个文件正在下载");
        }
        let task = table.add(
            Some(key),
            file.name.clone(),
            peer_id.to_string(),
            device.clone(),
            Direction::Download,
            file.size,
        );
        {
            let mut task = task.lock().unwrap_or_else(|poison| poison.into_inner());
            task.file_id = Some(file.id.clone());
            task.sha256 = file.sha256.clone();
        }
        task
    };
    let inner = inner.clone();
    let peer_id = peer_id.to_string();
    std::thread::spawn(move || {
        download_one(&inner, &peer_id, &file, &task);
        inner.save_transfer_history();
    });
    Ok(())
}

fn download_one(inner: &Arc<Inner>, peer_id: &str, file: &FileEntry, task: &Arc<Mutex<Task>>) {
    let receive_dir = inner.lock_state().receive_dir.clone();
    if let Err(error) = fs::create_dir_all(&receive_dir) {
        return fail_task(task, format!("无法创建接收目录：{error}"));
    }
    let temp = temp_path(&receive_dir, "get", peer_id, &file.id, &file.sha256);
    let mut established = false;
    let mut attempt = 0u32;
    loop {
        if task_cancelled(task) {
            let _ = fs::remove_file(&temp);
            return cancel_download(task);
        }
        if attempt > 0 {
            {
                let mut task = task.lock().unwrap_or_else(|poison| poison.into_inner());
                task.state = TaskState::Waiting;
                task.error = "连接中断，正在自动续传".to_string();
            }
            if !retry_wait(task, attempt) {
                let _ = fs::remove_file(&temp);
                return cancel_download(task);
            }
        }
        let (routes, device) = match peer_target(inner, peer_id, Some(file)) {
            Ok(target) => target,
            Err(TargetError::Forbidden) => {
                return fail_task(task, "对方没有授权这次下载".to_string());
            }
            Err(TargetError::Changed) => {
                let _ = fs::remove_file(&temp);
                return fail_task(task, "来源文件版本已变化".to_string());
            }
            Err(TargetError::Offline) => {
                if !established {
                    return fail_task(task, "对方不在线，无法下载".to_string());
                }
                attempt += 1;
                if attempt > RESUME_ATTEMPTS {
                    return fail_task(task, "连接中断，自动续传失败".to_string());
                }
                continue;
            }
        };
        let offset = match fs::metadata(&temp) {
            Ok(metadata) if metadata.len() <= file.size => metadata.len(),
            Ok(_) => {
                let _ = fs::remove_file(&temp);
                return fail_task(task, "下载临时文件状态异常".to_string());
            }
            Err(_) => 0,
        };
        if let Some(available) = available_space(&receive_dir)
            && available < file.size.saturating_sub(offset)
        {
            return fail_task(task, "接收目录空间不足".to_string());
        }
        {
            let mut task = task.lock().unwrap_or_else(|poison| poison.into_inner());
            task.state = TaskState::Downloading;
            task.device = device;
            task.done = offset;
            task.temp = Some(temp.clone());
            task.error.clear();
        }
        match download_attempt(
            inner,
            peer_id,
            routes,
            &temp,
            offset,
            file,
            task,
            &mut established,
        ) {
            AttemptOutcome::Done => return,
            AttemptOutcome::Cancelled => return cancel_download(task),
            AttemptOutcome::Fatal(message) => return fail_task(task, message),
            AttemptOutcome::Retry => {
                attempt += 1;
                if attempt > RESUME_ATTEMPTS {
                    return fail_task(task, "连接中断，自动续传失败".to_string());
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn download_attempt(
    inner: &Arc<Inner>,
    peer_id: &str,
    routes: PeerRoutes,
    temp: &Path,
    offset: u64,
    file: &FileEntry,
    task: &Arc<Mutex<Task>>,
    established: &mut bool,
) -> AttemptOutcome {
    let mut stream = match connect_routes(inner, peer_id, routes) {
        Ok(stream) => stream,
        Err(WireError::Forbidden) => {
            return AttemptOutcome::Fatal("TLS 身份校验失败".to_string());
        }
        Err(error) => {
            return if *established {
                AttemptOutcome::Retry
            } else {
                AttemptOutcome::Fatal(connect_message(error))
            };
        }
    };
    *established = true;
    let request = json!({
        "op": "get",
        "id": file.id,
        "offset": offset,
        "sha256": file.sha256,
    });
    if write_frame(&mut stream, &request).is_err() {
        return AttemptOutcome::Retry;
    }
    let response = match read_frame(&mut stream) {
        Ok(response) => response,
        Err(_) => return AttemptOutcome::Retry,
    };
    if response.get("ok").and_then(Value::as_bool) != Some(true) {
        let code = response.get("error").and_then(Value::as_str);
        if matches!(code, Some("changed") | Some("not_found")) {
            let _ = fs::remove_file(temp);
        }
        return AttemptOutcome::Fatal(response_error(&response, "来源拒绝下载"));
    }
    let returned = match response.get("file").and_then(FileEntry::parse) {
        Some(returned) => returned,
        None => {
            let _ = fs::remove_file(temp);
            return AttemptOutcome::Fatal("来源返回的文件信息无效".to_string());
        }
    };
    if returned.id != file.id || returned.sha256 != file.sha256 || returned.size != file.size {
        let _ = fs::remove_file(temp);
        return AttemptOutcome::Fatal("来源文件版本已变化".to_string());
    }
    let mut output = match OpenOptions::new().create(true).write(true).open(temp) {
        Ok(output) => output,
        Err(error) => return AttemptOutcome::Fatal(format!("无法写入接收目录：{error}")),
    };
    if offset > 0
        && (output.set_len(offset).is_err() || output.seek(SeekFrom::Start(offset)).is_err())
    {
        drop(output);
        let _ = fs::remove_file(temp);
        return AttemptOutcome::Fatal("下载临时文件状态异常".to_string());
    }
    let mut remaining = file.size.saturating_sub(offset);
    let mut buffer = vec![0u8; BUFFER_SIZE];
    while remaining > 0 {
        if task_cancelled(task) {
            let _ = fs::remove_file(temp);
            return AttemptOutcome::Cancelled;
        }
        let want = remaining.min(buffer.len() as u64) as usize;
        let read = match stream.read(&mut buffer[..want]) {
            Ok(0) => return AttemptOutcome::Retry,
            Ok(read) => read,
            Err(_) => return AttemptOutcome::Retry,
        };
        if let Err(error) = output.write_all(&buffer[..read]) {
            return AttemptOutcome::Fatal(format!("写入失败：{error}"));
        }
        remaining -= read as u64;
        let mut task = task.lock().unwrap_or_else(|poison| poison.into_inner());
        task.done = task.done.saturating_add(read as u64).min(file.size);
    }
    if let Err(error) = output.flush().and_then(|_| output.sync_all()) {
        return AttemptOutcome::Fatal(format!("写入失败：{error}"));
    }
    drop(output);
    match shares::hash_file(temp) {
        Ok(snapshot) if snapshot.size == file.size && snapshot.sha256 == file.sha256 => {
            finish_download(task, &inner.lock_state().receive_dir, file, temp)
        }
        _ => {
            let _ = fs::remove_file(temp);
            AttemptOutcome::Fatal("下载内容校验失败".to_string())
        }
    }
}

fn finish_download(
    task: &Arc<Mutex<Task>>,
    receive_dir: &Path,
    file: &FileEntry,
    temp: &Path,
) -> AttemptOutcome {
    let final_path = match finalize(receive_dir, &file.name, temp) {
        Ok(path) => path,
        Err(error) => {
            return AttemptOutcome::Fatal(format!("保存失败：{error}"));
        }
    };
    let mut task = task.lock().unwrap_or_else(|poison| poison.into_inner());
    task.state = TaskState::Saved;
    task.done = file.size;
    task.path = final_path.to_string_lossy().into_owned();
    task.error.clear();
    AttemptOutcome::Done
}

/// Server side of `get`. Only currently available shares with the exact
/// requested source version are served.
pub fn handle_get(
    inner: &Inner,
    peer: &PeerCtx,
    request: &Value,
    _address: Option<std::net::SocketAddr>,
    stream: &mut ServerTlsStream,
) -> WireResult<()> {
    let id = request
        .get("id")
        .and_then(Value::as_str)
        .ok_or(WireError::BadRequest)?;
    if !is_lower_hex_32(id) {
        return Err(WireError::BadRequest);
    }
    let offset = request.get("offset").and_then(Value::as_u64).unwrap_or(0);
    let expected_sha = request
        .get("sha256")
        .and_then(Value::as_str)
        .ok_or(WireError::BadRequest)?;
    if !is_lower_hex_64(expected_sha) {
        return Err(WireError::BadRequest);
    }
    let record =
        {
            let state = inner.lock_state();
            if !state.group.as_ref().is_some_and(|group| {
                group.is_member(inner.identity.id()) && group.is_member(&peer.id)
            }) {
                return Err(WireError::Forbidden);
            }
            state.group_shares().find(|record| record.id == id).cloned()
        };
    let Some(mut record) = record else {
        return Err(WireError::NotFound);
    };
    if record.sha256 != expected_sha {
        return Err(WireError::Changed);
    }
    if shares::verify_source(&mut record).is_err() {
        return Err(WireError::Changed);
    }
    if offset > record.size {
        return Err(WireError::BadRequest);
    }
    let file = shares::entry_for(&record);
    write_frame(stream, &json!({"ok": true, "file": file.to_value()}))?;
    // After the header, raw bytes are in flight: a failure must close the
    // TLS stream instead of appending a JSON frame to the file bytes.
    let mut source = match File::open(&record.path) {
        Ok(source) => source,
        Err(_) => return Ok(()),
    };
    if offset > 0 && source.seek(SeekFrom::Start(offset)).is_err() {
        return Ok(());
    }
    let mut remaining = record.size.saturating_sub(offset);
    let mut buffer = vec![0u8; BUFFER_SIZE];
    while remaining > 0 {
        let want = remaining.min(buffer.len() as u64) as usize;
        let read = match source.read(&mut buffer[..want]) {
            Ok(0) => return Ok(()),
            Ok(read) => read,
            Err(_) => return Ok(()),
        };
        if stream.write_all(&buffer[..read]).is_err() {
            return Ok(());
        }
        remaining -= read as u64;
    }
    let _ = stream.flush();
    Ok(())
}

fn finalize(directory: &Path, name: &str, temp: &Path) -> std::io::Result<PathBuf> {
    validate_basename(name).map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    fs::create_dir_all(directory)?;
    for _ in 0..16 {
        let destination = unique_destination(directory, name)
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
        match move_no_replace(temp, &destination) {
            Ok(()) => return Ok(destination),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "同名文件过多",
    ))
}

fn receipt_matches(receipt: &Receipt) -> bool {
    shares::hash_file(Path::new(&receipt.path))
        .map(|snapshot| snapshot.size == receipt.size && snapshot.sha256 == receipt.sha256)
        .unwrap_or(false)
}

fn mark_receipt_task(
    inner: &Inner,
    key: &str,
    file: &FileEntry,
    peer_id: &str,
    device: &str,
    path: &str,
) {
    let task = {
        let mut table = inner.lock_tasks();
        table.by_key(key).unwrap_or_else(|| {
            table.add(
                Some(key.to_string()),
                file.name.clone(),
                peer_id.to_string(),
                device.to_string(),
                Direction::Receive,
                file.size,
            )
        })
    };
    let mut task = task.lock().unwrap_or_else(|poison| poison.into_inner());
    task.state = TaskState::Saved;
    task.done = file.size;
    task.size = file.size;
    task.path = path.to_string();
    task.error.clear();
}

fn mark_receive_failed(
    inner: &Inner,
    key: &str,
    file: &FileEntry,
    peer_id: &str,
    device: &str,
    message: &str,
) {
    let task = {
        let mut table = inner.lock_tasks();
        table.by_key(key).unwrap_or_else(|| {
            table.add(
                Some(key.to_string()),
                file.name.clone(),
                peer_id.to_string(),
                device.to_string(),
                Direction::Receive,
                file.size,
            )
        })
    };
    fail_task(&task, message.to_string());
}

fn fail_task(task: &Arc<Mutex<Task>>, message: String) {
    let mut task = task.lock().unwrap_or_else(|poison| poison.into_inner());
    if task.state == TaskState::Cancelled || task.cancelled() {
        task.state = TaskState::Cancelled;
        task.error = "已取消".to_string();
        return;
    }
    task.state = TaskState::Failed;
    task.error = message;
}

fn finish_receive_error(task: &Arc<Mutex<Task>>, message: String) {
    let mut task = task.lock().unwrap_or_else(|poison| poison.into_inner());
    if task.cancelled() {
        if let Some(temp) = &task.temp {
            let _ = fs::remove_file(temp);
        }
        task.done = 0;
        task.state = TaskState::Cancelled;
        task.error = "已取消".to_string();
    } else {
        task.state = TaskState::Failed;
        task.error = message;
    }
}

fn finish_receive_cancelled(task: &Arc<Mutex<Task>>) {
    let mut task = task.lock().unwrap_or_else(|poison| poison.into_inner());
    task.state = TaskState::Cancelled;
    task.error = "已取消".to_string();
    task.done = 0;
}

fn cancel_send(task: &Arc<Mutex<Task>>) {
    let mut task = task.lock().unwrap_or_else(|poison| poison.into_inner());
    task.state = TaskState::Cancelled;
    task.error = "已取消".to_string();
}

fn cancel_download(task: &Arc<Mutex<Task>>) {
    let mut task = task.lock().unwrap_or_else(|poison| poison.into_inner());
    task.state = TaskState::Cancelled;
    task.error = "已取消".to_string();
    task.done = 0;
}

fn task_cancelled(task: &Arc<Mutex<Task>>) -> bool {
    task.lock().map(|task| task.cancelled()).unwrap_or(false)
}

fn modified_ms(metadata: &fs::Metadata) -> u64 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
}

fn response_error(value: &Value, fallback: &str) -> String {
    match value.get("error").and_then(Value::as_str) {
        Some("forbidden") => "对方没有授权这次传输".to_string(),
        Some("not_found") => "对方未找到这个文件".to_string(),
        Some("changed") => "文件版本已变化".to_string(),
        Some("no_space") => "接收目录空间不足".to_string(),
        Some("busy") => "对方正忙，请稍后重试".to_string(),
        Some("io") => "对方读写失败".to_string(),
        Some("bad_request") => "传输请求无效".to_string(),
        _ => fallback.to_string(),
    }
}

fn wire_message(error: WireError, fallback: &str) -> String {
    match error {
        WireError::Forbidden => "对方没有授权".to_string(),
        WireError::NotFound => "对方未找到这个文件".to_string(),
        WireError::Changed => "文件版本已变化".to_string(),
        WireError::NoSpace => "接收目录空间不足".to_string(),
        WireError::Busy => "对方正忙，请稍后重试".to_string(),
        WireError::BadRequest => "传输请求无效".to_string(),
        WireError::Io => fallback.to_string(),
    }
}

fn connect_message(error: WireError) -> String {
    match error {
        WireError::Forbidden => "TLS 身份校验失败".to_string(),
        WireError::Io => "无法连接对方".to_string(),
        other => wire_message(other, "无法连接对方"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_and_receipt_paths_do_not_use_peer_names() {
        let directory = std::env::temp_dir();
        let path = temp_path(
            &directory,
            "recv",
            &"a".repeat(64),
            &"b".repeat(32),
            &"c".repeat(64),
        );
        let name = path.file_name().unwrap().to_string_lossy();
        assert!(name.starts_with(".lanfile-recv-"));
        assert!(name.ends_with(".part"));
    }

    #[test]
    fn cancel_keeps_saved_result_and_cleans_failed_temp() {
        let mut table = TaskTable::default();
        let saved = table.add(
            None,
            "a.txt".to_string(),
            "a".repeat(64),
            "A".to_string(),
            Direction::Send,
            3,
        );
        {
            let mut saved = saved.lock().unwrap();
            saved.state = TaskState::Saved;
            saved.path = "C:/saved/a.txt".to_string();
            saved.done = 3;
        }
        let id = {
            let saved = saved.lock().unwrap();
            saved.id.clone()
        };
        assert!(table.cancel(&id));
        {
            let saved = saved.lock().unwrap();
            assert_eq!(saved.state, TaskState::Saved);
            assert_eq!(saved.path, "C:/saved/a.txt");
        }

        let directory = std::env::temp_dir().join(format!(
            "lfs-cancel-{}-{}",
            std::process::id(),
            random_hex(4).unwrap()
        ));
        fs::create_dir_all(&directory).unwrap();
        let temp = directory.join("partial.part");
        fs::write(&temp, b"partial").unwrap();
        let failed = table.add(
            None,
            "b.txt".to_string(),
            "b".repeat(64),
            "B".to_string(),
            Direction::Receive,
            7,
        );
        {
            let mut failed = failed.lock().unwrap();
            failed.state = TaskState::Failed;
            failed.temp = Some(temp.clone());
        }
        let id = {
            let failed = failed.lock().unwrap();
            failed.id.clone()
        };
        assert!(table.cancel(&id));
        assert!(!temp.exists());
        assert_eq!(failed.lock().unwrap().state, TaskState::Cancelled);
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn terminal_history_preserves_time_peer_and_saved_path() {
        let directory = std::env::temp_dir().join(format!(
            "lfs-history-{}-{}",
            std::process::id(),
            random_hex(4).unwrap()
        ));
        fs::create_dir_all(&directory).unwrap();
        let mut table = TaskTable::default();
        let saved = table.add(
            Some("receive-key".into()),
            "received.txt".into(),
            "a".repeat(64),
            "同名设备".into(),
            Direction::Receive,
            3,
        );
        {
            let mut task = saved.lock().unwrap();
            task.state = TaskState::Saved;
            task.path = directory.join(&task.name).to_string_lossy().into_owned();
            task.done = task.size;
        }
        table.add(
            None,
            "pending.txt".into(),
            "b".repeat(64),
            "同名设备".into(),
            Direction::Send,
            6,
        );
        let expected = table.snapshot().remove(1);
        assert!(expected["createdAt"].as_u64().unwrap() > 0);
        table.save_history(&directory).unwrap();
        let loaded = TaskTable::load(&directory).unwrap();
        assert_eq!(loaded.snapshot(), vec![expected]);
        assert!(loaded.by_key("receive-key").is_some());
        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn receipts_round_trip_and_prune_missing() {
        let directory = std::env::temp_dir().join(format!(
            "lfs-receipts-{}-{}",
            std::process::id(),
            random_hex(4).unwrap()
        ));
        fs::create_dir_all(&directory).unwrap();
        let saved = directory.join("saved.txt");
        fs::write(&saved, b"hello").unwrap();
        let sha = hex_lower(&Sha256::digest(b"hello"));
        let mut receipts = BTreeMap::new();
        receipts.insert(
            "k".to_string(),
            Receipt {
                key: "k".to_string(),
                path: saved.to_string_lossy().into_owned(),
                size: 5,
                sha256: sha,
                saved_ms: now_ms(),
            },
        );
        save_receipts(&directory, &receipts).unwrap();
        let loaded = load_receipts(&directory).unwrap();
        assert_eq!(loaded.len(), 1);
        fs::remove_file(&saved).unwrap();
        assert!(load_receipts(&directory).unwrap().is_empty());
        let _ = fs::remove_dir_all(directory);
    }
}
