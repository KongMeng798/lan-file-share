//! In-process engine API used by the Win32 UI.
//!
//! Background listeners and discovery live for the life of the process; the
//! UI never opens or closes them. `snapshot` is cheap and `command` may block
//! only for operations the UI explicitly runs on a worker thread.

mod config;
mod discovery;
mod group;
mod identity;
mod pin;
mod proto;
mod shares;
mod state;
mod transfer;
mod util;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use config::{DEFAULT_TCP_PORT, EngineConfig};
use group::{Envelope, GroupStore};
use identity::{Identity, TlsContext};
pub use pin::is_pin;
use proto::{Invitation, PeerCtx, WireError};
use state::{FileEntry, PeerInfo};
pub use transfer::{MAX_TEXT_BYTES, is_transfer_text_valid};
use transfer::{Receipt, TaskTable};

#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
}

pub(super) struct Inner {
    pub data_dir: PathBuf,
    pub config: EngineConfig,
    pub identity: Identity,
    pub tls: TlsContext,
    pub tcp_port: u16,
    state: Mutex<RuntimeState>,
    invite: Mutex<Option<PendingInvite>>,
    pairing: Mutex<()>,
    pub tasks: Mutex<TaskTable>,
    receipts: Mutex<BTreeMap<String, Receipt>>,
    pub connections: AtomicUsize,
    syncing: Mutex<BTreeSet<String>>,
    receiving: AtomicBool,
}

pub(super) struct RuntimeState {
    pub name: String,
    pub group: Option<GroupStore>,
    pub peers: BTreeMap<String, PeerInfo>,
    pub shares: Vec<shares::ShareRecord>,
    pub receive_dir: PathBuf,
}

impl RuntimeState {
    fn group_shares(&self) -> impl Iterator<Item = &shares::ShareRecord> {
        self.shares
            .iter()
            .filter(|record| record.in_group(self.group.as_ref()))
    }
}

pub(super) struct PendingInvite {
    pub digest: String,
    pub root_id: String,
    pub expires_at: Instant,
    pub pin: String,
    pub attempts: u8,
}

impl PendingInvite {
    fn pin_active(&self) -> bool {
        self.expires_at > Instant::now() && self.attempts < pin::MAX_ATTEMPTS
    }
}

type PeerRoutes = [Option<SocketAddr>; 2];

impl Inner {
    fn peer_routes(&self, peer: &PeerInfo) -> PeerRoutes {
        if let Some((_, address)) = self.config.peer_hints.iter().find(|(id, _)| id == &peer.id) {
            return [Some(*address), None];
        }
        let private = peer
            .private_ip
            .map(|ip| SocketAddr::from((ip, DEFAULT_TCP_PORT)));
        if peer
            .last_hint
            .is_some_and(|t| t.elapsed() <= state::ONLINE_WINDOW)
        {
            [peer.addr, private]
        } else {
            [private, peer.addr]
        }
    }

    pub fn lock_state(&self) -> MutexGuard<'_, RuntimeState> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    pub fn lock_invite(&self) -> MutexGuard<'_, Option<PendingInvite>> {
        self.invite
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn pin_is_active(&self) -> bool {
        let state = self.lock_state();
        self.lock_invite().as_ref().is_some_and(|invite| {
            invite.pin_active()
                && state.group.as_ref().is_some_and(|group| {
                    group.root_id() == invite.root_id && group.is_member(self.identity.id())
                })
        })
    }

    pub fn lock_tasks(&self) -> MutexGuard<'_, TaskTable> {
        self.tasks
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn save_transfer_history(&self) {
        if let Err(error) = self.lock_tasks().save_history(&self.data_dir) {
            eprintln!("无法保存传输记录：{error:#}");
        }
    }

    pub fn lock_receipts(&self) -> MutexGuard<'_, BTreeMap<String, Receipt>> {
        self.receipts
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn try_pairing(&self) -> std::result::Result<MutexGuard<'_, ()>, WireError> {
        // Do not accept an incoming pairing while this device is joining a group.
        self.pairing.try_lock().map_err(|_| WireError::Busy)
    }

    fn begin_sync(&self, id: &str) -> bool {
        self.syncing
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .insert(id.to_string())
    }

    fn end_sync(&self, id: &str) {
        self.syncing
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(id);
    }
}

impl Engine {
    /// Opens the device state under `data` and starts the process-lifetime
    /// background services. Calling it again for the same directory while the
    /// first engine is alive is not supported by the UI (the second listener
    /// simply fails to bind when the same port is configured).
    pub fn open(data: PathBuf) -> Result<Self> {
        fs::create_dir_all(&data)
            .with_context(|| format!("无法创建数据目录 {}", data.display()))?;
        let config = EngineConfig::load(&data)?;
        let (identity, name) = Identity::load_or_create(&data)?;
        let group = GroupStore::load(&data)?;
        let shares = shares::load_shares(&data)?;
        let mut peers = state::load_peer_cache(&data)?;
        let receive_dir = match &config.receive_dir_override {
            Some(path) => absolute_from(&data, path),
            None => state::load_receive_dir(&data, data.join("received"))?,
        };
        fs::create_dir_all(&receive_dir)
            .with_context(|| format!("无法创建接收目录 {}", receive_dir.display()))?;

        if let Some(group) = group.as_ref() {
            for member in group.members() {
                if member != identity.id() {
                    peers
                        .entry(member.clone())
                        .or_insert_with(|| PeerInfo::new(member));
                }
            }
            for (id, address) in &config.peer_hints {
                if group.is_member(id) && id != identity.id() {
                    let peer = peers
                        .entry(id.clone())
                        .or_insert_with(|| PeerInfo::new(id.clone()));
                    peer.addr = Some(*address);
                    peer.last_hint = Some(Instant::now());
                    peer.last_hint_ms = util::now_ms();
                }
            }
        }
        let receipts = transfer::load_receipts(&data)?;
        let tasks = TaskTable::load(&data).unwrap_or_else(|error| {
            eprintln!("无法加载传输记录：{error:#}");
            TaskTable::default()
        });
        let listener = TcpListener::bind(("0.0.0.0", config.tcp_port))
            .with_context(|| format!("无法监听 TCP 端口 {}", config.tcp_port))?;
        let tcp_port = listener.local_addr().context("无法读取监听地址")?.port();
        let tls = TlsContext::new(&identity)?;
        let inner = Arc::new(Inner {
            data_dir: data,
            config,
            identity,
            tls,
            tcp_port,
            state: Mutex::new(RuntimeState {
                name,
                group,
                peers,
                shares,
                receive_dir,
            }),
            invite: Mutex::new(None),
            pairing: Mutex::new(()),
            tasks: Mutex::new(tasks),
            receipts: Mutex::new(receipts),
            connections: AtomicUsize::new(0),
            syncing: Mutex::new(BTreeSet::new()),
            receiving: AtomicBool::new(true),
        });
        {
            let state = inner.lock_state();
            let _ = state::save_peer_cache(&inner.data_dir, &state.peers);
        }
        let server_inner = inner.clone();
        std::thread::spawn(move || proto::serve_listener(server_inner, listener));
        let maintenance_inner = inner.clone();
        std::thread::spawn(move || maintenance(maintenance_inner));
        if inner.config.discovery_enabled {
            discovery::spawn(inner.clone());
        }
        Ok(Self { inner })
    }

    pub fn snapshot(&self) -> Value {
        let (name, group_joined, group_revoked, confirm_group_switch, receive_dir, peers, files) = {
            let mut state = self.inner.lock_state();
            let members: BTreeSet<String> = state
                .group
                .as_ref()
                .filter(|group| group.is_member(self.inner.identity.id()))
                .map(GroupStore::members)
                .unwrap_or_default();
            let group_joined = state
                .group
                .as_ref()
                .is_some_and(|group| group.is_member(self.inner.identity.id()));
            let mut peers = Vec::new();
            for id in &members {
                if id == self.inner.identity.id() {
                    continue;
                }
                let peer = state
                    .peers
                    .entry(id.clone())
                    .or_insert_with(|| PeerInfo::new(id.clone()));
                let online = peer.refresh_online();
                let mut value = json!({
                    "id": peer.id,
                    "name": peer.name,
                    "online": online,
                });
                if let Some(platform) = &peer.platform {
                    value["platform"] = json!(platform);
                }
                if let Some(ip) = peer.private_ip {
                    value["private_ip"] = json!(ip.to_string());
                }
                peers.push(value);
            }
            let mut files = Vec::new();
            for record in state.group_shares() {
                files.push(json!({
                    "id": record.id,
                    "name": record.name,
                    "size": record.size,
                    "peer": self.inner.identity.id(),
                    "source": state.name,
                    "online": shares::is_available(record),
                    "mine": true,
                }));
            }
            for id in &members {
                if id == self.inner.identity.id() {
                    continue;
                }
                let Some(peer) = state.peers.get_mut(id) else {
                    continue;
                };
                let online = peer.refresh_online();
                for file in &peer.files {
                    files.push(json!({
                        "id": file.id,
                        "name": file.name,
                        "size": file.size,
                        "peer": peer.id,
                        "source": peer.name,
                        "online": online,
                        "mine": false,
                    }));
                }
            }
            (
                state.name.clone(),
                group_joined,
                state.group.is_some() && !group_joined,
                state
                    .group
                    .as_ref()
                    .is_some_and(|group| group.needs_switch_confirmation(self.inner.identity.id())),
                state.receive_dir.to_string_lossy().into_owned(),
                peers,
                files,
            )
        };
        let transfers = self.inner.lock_tasks().snapshot();
        json!({
            "group": group_joined,
            "group_revoked": group_revoked,
            "confirm_group_switch": confirm_group_switch,
            "name": name,
            "directory": receive_dir,
            "receiving": group_joined && self.inner.receiving.load(Ordering::SeqCst),
            "peers": peers,
            "files": files,
            "transfers": transfers,
        })
    }

    pub fn command(&self, cmd: &str, args: Value) -> Result<Value> {
        match cmd {
            "create" => self.create(),
            "invite" => self.invite(),
            "join" => self.join(&arg_str(&args, "code")?, args["confirm_switch"] == true),
            "remove" => self.remove(&arg_str(&args, "peer")?),
            "peer_address" => {
                self.peer_address(&arg_str(&args, "peer")?, &arg_str(&args, "address")?)
            }
            "rename" => self.rename(&arg_str(&args, "name")?),
            "directory" => self.change_directory(&arg_str(&args, "path")?),
            "send" => self.send(&args),
            "send_text" => transfer::send_text(
                &self.inner,
                arg_str(&args, "peer")?,
                arg_str(&args, "text")?,
            ),
            "share" => self.share(&args),
            "unshare" => self.unshare(&arg_str(&args, "id")?),
            "download" => self.download(&args),
            "cancel" => {
                let mut tasks = self.inner.lock_tasks();
                tasks.cancel(&arg_str(&args, "id")?);
                if let Err(error) = tasks.save_history(&self.inner.data_dir) {
                    eprintln!("无法保存传输记录：{error:#}");
                }
                Ok(json!({"ok": true}))
            }
            other => bail!("未知命令 {other}"),
        }
    }

    fn create(&self) -> Result<Value> {
        let _pairing = self
            .inner
            .try_pairing()
            .map_err(|error| anyhow::anyhow!(wire_text(error, "无法创建设备组")))?;
        let mut state = self.inner.lock_state();
        if let Some(group) = state.group.as_ref() {
            if group.is_member(self.inner.identity.id()) {
                bail!("本机已创建设备组");
            }
            bail!("本机已被移出设备组，需使用新身份重新加入");
        }
        let group = GroupStore::create(&self.inner.identity)?;
        group.save(&self.inner.data_dir)?;
        state.group = Some(group);
        Ok(json!({"ok": true}))
    }

    fn invite(&self) -> Result<Value> {
        proto::create_invitation(&self.inner).map_err(|error| {
            anyhow::anyhow!(if error == WireError::NotFound {
                "请先连接 Wi-Fi 或有线局域网".to_string()
            } else {
                wire_text(error, "无法创建邀请")
            })
        })
    }

    fn check_join(&self, group: Option<&GroupStore>, confirmed: bool) -> Result<()> {
        let Some(group) = group else {
            return Ok(());
        };
        let id = self.inner.identity.id();
        if !group.can_switch_from(id) {
            bail!("当前组仍有其他成员，无法切换到另一个设备组");
        }
        if !confirmed && group.needs_switch_confirmation(id) {
            bail!("设备组状态已变化，请重新提交并确认切换");
        }
        Ok(())
    }

    fn join(&self, code: &str, confirmed: bool) -> Result<Value> {
        let _pairing = self
            .inner
            .try_pairing()
            .map_err(|error| anyhow::anyhow!(wire_text(error, "无法加入设备组")))?;
        let name = {
            let state = self.inner.lock_state();
            self.check_join(state.group.as_ref(), confirmed)?;
            state.name.clone()
        };
        let (inviter, address, response) = if pin::is_pin(code) {
            self.join_pin(code, &name)?
        } else {
            self.join_qr(code, &name)?
        };
        let events = response
            .get("events")
            .and_then(Value::as_array)
            .ok_or_else(|| anyhow::anyhow!("邀请方返回的设备组无效"))?;
        let mut envelopes = Vec::with_capacity(events.len());
        for value in events {
            envelopes.push(
                Envelope::from_value(value)
                    .ok_or_else(|| anyhow::anyhow!("邀请方返回的组成员事件无效"))?,
            );
        }
        let group =
            GroupStore::from_envelopes(envelopes, true).context("邀请方返回的设备组未通过验证")?;
        if !group.is_member(&inviter) || !group.is_member(self.inner.identity.id()) {
            bail!("邀请未能验证双方的成员身份");
        }
        let inviter_name = response
            .get("name")
            .and_then(Value::as_str)
            .map(util::sanitize_name)
            .unwrap_or_else(|| "设备".to_string());
        let platform = response
            .get("platform")
            .and_then(Value::as_str)
            .filter(|value| *value == "windows" || *value == "android")
            .map(str::to_string);
        {
            let mut state = self.inner.lock_state();
            self.check_join(state.group.as_ref(), confirmed)?;
            let group = match &state.group {
                Some(current) => current.join_offer(group)?,
                None => group,
            };
            if !group.is_member(&inviter) {
                bail!("邀请方不在返回的设备组中");
            }
            if !group.is_member(self.inner.identity.id()) {
                bail!("邀请没有把本机加入设备组，请使用另一个设备组的配对码");
            }
            group.save(&self.inner.data_dir)?;
            state.group = Some(group);
            *self.inner.lock_invite() = None;
            let peer = state
                .peers
                .entry(inviter.clone())
                .or_insert_with(|| PeerInfo::new(inviter.clone()));
            peer.name = inviter_name;
            peer.platform = platform;
            peer.addr = Some(address);
            peer.mark_authenticated();
            if let Err(error) = state::save_peer_cache(&self.inner.data_dir, &state.peers) {
                eprintln!("无法保存已配对设备的信息：{error:#}");
            }
        }
        let inner = self.inner.clone();
        std::thread::spawn(move || {
            let _ = sync_peer(&inner, &inviter);
        });
        Ok(json!({"ok": true}))
    }

    fn join_pin(&self, code: &str, name: &str) -> Result<(String, SocketAddr, Value)> {
        let candidates = discovery::find_inviters(&self.inner)
            .map_err(|_| anyhow::anyhow!("无法在局域网查找配对设备"))?;
        let mut rejected = false;
        for (id, address) in candidates {
            match pin::request(&self.inner, &id, address, code, name) {
                Ok(result) => return Ok((id, address, result)),
                Err(WireError::Forbidden | WireError::Busy) => rejected = true,
                Err(_) => {}
            }
        }
        if rejected {
            bail!("配对码错误或已失效，请让对方重新生成");
        }
        bail!("找不到配对设备。请确认同网，并让对方重新生成配对码。");
    }

    fn join_qr(&self, code: &str, name: &str) -> Result<(String, SocketAddr, Value)> {
        let invite =
            Invitation::parse(code).map_err(|_| anyhow::anyhow!("请输入对方显示的 6 位配对码"))?;
        let address = invite
            .address()
            .map_err(|error| anyhow::anyhow!(wire_text(error, "邀请地址无效")))?;
        let mut stream = proto::connect_pinned(&self.inner, &invite.id, address)
            .map_err(|error| anyhow::anyhow!(wire_text(error, "无法连接邀请方")))?;
        proto::write_frame(
            &mut stream,
            &json!({
                "op": "pair", "token": invite.token, "name": name, "platform": "windows",
            }),
        )
        .map_err(|error| anyhow::anyhow!(wire_text(error, "邀请请求发送失败")))?;
        let response = proto::read_frame(&mut stream)
            .map_err(|error| anyhow::anyhow!(wire_text(error, "邀请方未响应")))?;
        if proto::require_ok(&response).is_err() {
            bail!(response_error(&response, "邀请已失效或被拒绝"));
        }
        Ok((invite.id, address, response))
    }

    fn peer_address(&self, id: &str, input: &str) -> Result<Value> {
        let private_ip = match input.trim() {
            "" => None,
            ip => Some(state::parse_private_ip(ip).context("请输入对方的 Tailscale IPv4 地址")?),
        };
        let mut state = self.inner.lock_state();
        if id == self.inner.identity.id()
            || !state.group.as_ref().is_some_and(|group| {
                group.is_member(self.inner.identity.id()) && group.is_member(id)
            })
        {
            bail!("只能为已配对的设备设置私网地址");
        }
        let peer = state
            .peers
            .entry(id.to_string())
            .or_insert_with(|| PeerInfo::new(id.to_string()));
        let previous = peer.private_ip;
        peer.private_ip = private_ip;
        if let Err(error) = state::save_peer_cache(&self.inner.data_dir, &state.peers) {
            if let Some(peer) = state.peers.get_mut(id) {
                peer.private_ip = previous;
            }
            return Err(error);
        }
        Ok(json!({"ok": true}))
    }

    fn remove(&self, peer_id: &str) -> Result<Value> {
        if !util::is_lower_hex_64(peer_id) {
            bail!("设备 ID 无效");
        }
        if peer_id == self.inner.identity.id() {
            bail!("不能移除本机");
        }
        let (routes, events, name) = {
            let mut state = self.inner.lock_state();
            let Some(group) = state.group.as_ref() else {
                bail!("本机尚未加入设备组");
            };
            if !group.is_member(self.inner.identity.id()) {
                bail!("本机不在设备组内");
            }
            if !group.is_member(peer_id) {
                bail!("目标不在设备组内");
            }
            let mut updated = group.clone();
            updated
                .remove_member(&self.inner.identity, peer_id)
                .map_err(|error| anyhow::anyhow!("{error}"))?;
            updated.save(&self.inner.data_dir)?;
            state.group = Some(updated.clone());
            let routes = state
                .peers
                .remove(peer_id)
                .map(|peer| self.inner.peer_routes(&peer))
                .unwrap_or_default();
            state::save_peer_cache(&self.inner.data_dir, &state.peers)?;
            (routes, updated.envelopes(), state.name.clone())
        };
        let inner = self.inner.clone();
        let peer = peer_id.to_string();
        std::thread::spawn(move || {
            let _ = send_events_once(&inner, &peer, routes, &events, &name);
        });
        // Remaining members learn the removal without waiting for the next
        // maintenance tick.
        let inner = self.inner.clone();
        std::thread::spawn(move || {
            let peers = {
                let state = inner.lock_state();
                state
                    .group
                    .as_ref()
                    .map(GroupStore::members)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|id| id != inner.identity.id())
                    .collect::<Vec<_>>()
            };
            for peer in peers {
                let _ = sync_peer(&inner, &peer);
            }
        });
        Ok(json!({"ok": true}))
    }

    fn rename(&self, name: &str) -> Result<Value> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            bail!("名称不能为空");
        }
        let clean = util::sanitize_name(trimmed);
        self.inner.identity.save_name(&clean)?;
        {
            let mut state = self.inner.lock_state();
            state.name = clean;
        }
        let inner = self.inner.clone();
        std::thread::spawn(move || {
            let peers = {
                let state = inner.lock_state();
                state
                    .group
                    .as_ref()
                    .map(GroupStore::members)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|id| id != inner.identity.id())
                    .collect::<Vec<_>>()
            };
            for peer in peers {
                let _ = sync_peer(&inner, &peer);
            }
        });
        Ok(json!({"ok": true}))
    }

    fn change_directory(&self, path: &str) -> Result<Value> {
        let path = PathBuf::from(path);
        if !path.is_absolute() {
            bail!("接收目录必须是绝对路径");
        }
        fs::create_dir_all(&path).with_context(|| format!("无法创建目录 {}", path.display()))?;
        let canonical = fs::canonicalize(&path)?;
        if !canonical.is_dir() {
            bail!("接收目录不是文件夹");
        }
        {
            let mut state = self.inner.lock_state();
            state.receive_dir = canonical.clone();
        }
        state::save_receive_dir(&self.inner.data_dir, &canonical)?;
        Ok(json!({"ok": true}))
    }

    fn share(&self, args: &Value) -> Result<Value> {
        let paths = arg_strings(args, "paths")?;
        if paths.is_empty() {
            bail!("没有选择文件");
        }
        let group_id = self
            .inner
            .lock_state()
            .group
            .as_ref()
            .map(|group| group.root_id().to_string());
        let mut prepared = Vec::new();
        for path in paths {
            let path = PathBuf::from(path);
            if !path.is_absolute() {
                bail!("共享路径必须是绝对路径");
            }
            let canonical =
                fs::canonicalize(&path).with_context(|| format!("无法读取 {}", path.display()))?;
            let snapshot = shares::hash_file(&canonical)?;
            prepared.push((canonical, snapshot));
        }
        let mut state = self.inner.lock_state();
        let group = state.group.clone();
        if group.as_ref().map(GroupStore::root_id) != group_id.as_deref()
            || group
                .as_ref()
                .is_some_and(|group| !group.is_member(self.inner.identity.id()))
        {
            bail!("设备组已变化，请重新选择要共享的文件");
        }
        for (path, snapshot) in prepared {
            if state.shares.len() >= state::MAX_FILES_PER_PEER
                && !state
                    .shares
                    .iter()
                    .any(|record| Path::new(&record.path) == path)
            {
                bail!("共享文件数量已达上限");
            }
            shares::upsert_share(
                &mut state.shares,
                &path,
                &snapshot,
                util::random_hex(16)?,
                group.as_ref(),
            )?;
        }
        shares::save_shares(&self.inner.data_dir, &state.shares)?;
        Ok(json!({"ok": true}))
    }

    fn unshare(&self, id: &str) -> Result<Value> {
        if !util::is_lower_hex_32(id) {
            bail!("共享文件 ID 无效");
        }
        let mut state = self.inner.lock_state();
        if !shares::remove_share(&mut state.shares, id) {
            bail!("未找到共享条目");
        }
        shares::save_shares(&self.inner.data_dir, &state.shares)?;
        Ok(json!({"ok": true}))
    }

    fn send(&self, args: &Value) -> Result<Value> {
        let peer = arg_str(args, "peer")?;
        let paths = arg_strings(args, "paths")?;
        let ids = transfer::start_send(&self.inner, peer, &paths)?;
        Ok(json!({"ok": true, "transfer_ids": ids}))
    }

    fn download(&self, args: &Value) -> Result<Value> {
        let peer = arg_str(args, "peer")?;
        let id = arg_str(args, "id")?;
        transfer::start_download(&self.inner, peer, id)?;
        Ok(json!({"ok": true}))
    }
}

fn arg_str<'a>(args: &'a Value, name: &str) -> Result<&'a str> {
    args.get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("缺少参数 {name}"))
}

fn arg_strings(args: &Value, name: &str) -> Result<Vec<String>> {
    let values = args
        .get(name)
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("缺少参数 {name}"))?;
    let mut result = Vec::with_capacity(values.len());
    for value in values {
        let text = value
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("参数 {name} 必须是字符串数组"))?;
        result.push(text.to_string());
    }
    Ok(result)
}

fn absolute_from(data_dir: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        data_dir.join(path)
    }
}

/// One authenticated sync. The offered event set is merged tentatively; only
/// a result that authorizes both this device and the TLS peer is committed.
pub(super) fn sync_peer(inner: &Arc<Inner>, peer_id: &str) -> proto::WireResult<()> {
    if !util::is_lower_hex_64(peer_id) {
        return Err(WireError::BadRequest);
    }
    let (routes, events, name, files) = {
        let state = inner.lock_state();
        let Some(group) = state.group.as_ref() else {
            return Err(WireError::Forbidden);
        };
        if !group.is_member(inner.identity.id()) || !group.is_member(peer_id) {
            return Err(WireError::Forbidden);
        }
        let Some(peer) = state.peers.get(peer_id) else {
            return Err(WireError::NotFound);
        };
        let routes = inner.peer_routes(peer);
        let files = state
            .group_shares()
            .filter(|record| shares::is_available(record))
            .map(shares::entry_for)
            .collect::<Vec<_>>();
        (routes, group.envelopes(), state.name.clone(), files)
    };
    let mut stream = proto::connect_routes(inner, peer_id, routes)?;
    proto::write_frame(
        &mut stream,
        &json!({
            "op": "sync",
            "events": events.iter().map(Envelope::to_value).collect::<Vec<_>>(),
            "name": name,
            "files": files.iter().map(FileEntry::to_value).collect::<Vec<_>>(),
            "platform": "windows",
        }),
    )?;
    let response = proto::read_frame(&mut stream)?;
    if response.get("ok").and_then(Value::as_bool) != Some(true) {
        mark_forbidden(inner, peer_id);
        return Err(response_error_code(&response));
    }
    let mut offered = Vec::new();
    if let Some(values) = response.get("events").and_then(Value::as_array) {
        for value in values {
            if let Some(envelope) = Envelope::from_value(value) {
                offered.push(envelope);
            }
        }
    }
    let peer_name = response
        .get("name")
        .and_then(Value::as_str)
        .map(util::sanitize_name);
    let platform = response
        .get("platform")
        .and_then(Value::as_str)
        .filter(|value| *value == "windows" || *value == "android")
        .map(str::to_string);
    let mut incoming_files = Vec::new();
    if let Some(values) = response.get("files").and_then(Value::as_array) {
        for value in values.iter().take(state::MAX_FILES_PER_PEER) {
            if let Some(entry) = FileEntry::parse(value) {
                incoming_files.push(entry);
            }
        }
    }
    let mut state = inner.lock_state();
    let Some(group) = state.group.as_ref() else {
        return Err(WireError::Forbidden);
    };
    let mut merged = group.clone();
    merged.merge(&offered).map_err(|_| WireError::BadRequest)?;
    if !merged.is_member(peer_id) {
        // The responder is not authorized by the signed closure.
        return Err(WireError::Forbidden);
    }
    let self_member = merged.is_member(inner.identity.id());
    let group_changed = merged.event_count() != group.event_count();
    if group_changed {
        merged.save(&inner.data_dir).map_err(|_| WireError::Io)?;
        state.group = Some(merged);
    }
    if !self_member {
        if group_changed {
            let _ = state::save_peer_cache(&inner.data_dir, &state.peers);
        }
        return Err(WireError::Forbidden);
    }
    let mut peers_changed = false;
    {
        let peer = state
            .peers
            .entry(peer_id.to_string())
            .or_insert_with(|| PeerInfo::new(peer_id.to_string()));
        if let Some(name) = peer_name
            && peer.name != name
        {
            peer.name = name;
            peers_changed = true;
        }
        if let Some(platform) = platform
            && peer.platform.as_deref() != Some(platform.as_str())
        {
            peer.platform = Some(platform);
            peers_changed = true;
        }
        if peer.update_files(incoming_files) {
            peers_changed = true;
        }
        peer.mark_authenticated();
    }
    if peers_changed || group_changed {
        let _ = state::save_peer_cache(&inner.data_dir, &state.peers);
    }
    Ok(())
}

fn mark_forbidden(inner: &Arc<Inner>, peer_id: &str) {
    let mut state = inner.lock_state();
    if let Some(peer) = state.peers.get_mut(peer_id) {
        peer.forbidden = true;
        peer.online = false;
    }
}

fn send_events_once(
    inner: &Arc<Inner>,
    peer_id: &str,
    routes: PeerRoutes,
    events: &[Envelope],
    name: &str,
) -> proto::WireResult<()> {
    let mut stream = proto::connect_routes(inner, peer_id, routes)?;
    proto::write_frame(
        &mut stream,
        &json!({
            "op": "sync",
            "events": events.iter().map(Envelope::to_value).collect::<Vec<_>>(),
            "name": name,
            "files": [],
            "platform": "windows",
        }),
    )?;
    let _ = proto::read_frame(&mut stream)?;
    Ok(())
}

fn maintenance(inner: Arc<Inner>) {
    loop {
        std::thread::sleep(Duration::from_secs(3));
        tick(&inner);
    }
}

fn tick(inner: &Arc<Inner>) {
    {
        let mut slot = inner.lock_invite();
        if slot
            .as_ref()
            .is_some_and(|invite| invite.expires_at <= Instant::now())
        {
            *slot = None;
        }
    }
    let mut targets = Vec::new();
    let peers_changed = {
        let mut state = inner.lock_state();
        let members: BTreeSet<String> = state
            .group
            .as_ref()
            .filter(|group| group.is_member(inner.identity.id()))
            .map(GroupStore::members)
            .unwrap_or_default();
        let before = state.peers.len();
        state
            .peers
            .retain(|id, _| members.contains(id) && id != inner.identity.id());
        let mut changed = state.peers.len() != before;
        for id in &members {
            if id == inner.identity.id() {
                continue;
            }
            if !state.peers.contains_key(id) {
                state.peers.insert(id.clone(), PeerInfo::new(id.clone()));
                changed = true;
            }
        }
        let now = Instant::now();
        for (id, peer) in state.peers.iter_mut() {
            peer.refresh_online();
            if !members.contains(id) {
                continue;
            }
            if inner.peer_routes(peer).iter().all(Option::is_none) {
                continue;
            }
            if peer
                .last_sync_attempt
                .is_some_and(|last| now.duration_since(last) < Duration::from_secs(2))
            {
                continue;
            }
            if !inner.begin_sync(id) {
                continue;
            }
            peer.last_sync_attempt = Some(now);
            targets.push(id.clone());
        }
        changed
    };
    if peers_changed {
        let state = inner.lock_state();
        let _ = state::save_peer_cache(&inner.data_dir, &state.peers);
    }
    for id in targets {
        let inner = inner.clone();
        std::thread::spawn(move || {
            let _ = sync_peer(&inner, &id);
            inner.end_sync(&id);
        });
    }
}

fn response_error_code(value: &Value) -> WireError {
    match value.get("error").and_then(Value::as_str) {
        Some("forbidden") => WireError::Forbidden,
        Some("not_found") => WireError::NotFound,
        Some("changed") => WireError::Changed,
        Some("no_space") => WireError::NoSpace,
        Some("busy") => WireError::Busy,
        Some("bad_request") => WireError::BadRequest,
        _ => WireError::Io,
    }
}

fn response_error(value: &Value, fallback: &str) -> String {
    let code = response_error_code(value);
    if code == WireError::Io {
        return value
            .get("error")
            .and_then(Value::as_str)
            .map(|_| fallback.to_string())
            .unwrap_or_else(|| fallback.to_string());
    }
    wire_text(code, fallback)
}

fn wire_text(error: WireError, fallback: &str) -> String {
    match error {
        WireError::Forbidden => "对方未授权".to_string(),
        WireError::NotFound => "未找到".to_string(),
        WireError::Changed => "内容已变化".to_string(),
        WireError::NoSpace => "空间不足".to_string(),
        WireError::Busy => "对方正忙".to_string(),
        WireError::BadRequest => "请求无效".to_string(),
        WireError::Io => fallback.to_string(),
    }
}

#[allow(dead_code)]
fn _peer_ctx_shape(_: &PeerCtx) {}
