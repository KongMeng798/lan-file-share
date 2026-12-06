//! 应用状态、输入处理和命令编排。所有耗时工作交给 `engine` 的后台线程。

use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lan_file_share::Engine;
use serde_json::{Value, json};
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    CreateSolidBrush, DeleteObject, HBRUSH, InvalidateRect, ScreenToClient, SetBkColor,
    SetTextColor,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, GetKeyState, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_CONTROL,
    VK_DOWN, VK_END, VK_ESCAPE, VK_F5, VK_HOME, VK_NEXT, VK_PRIOR, VK_RETURN, VK_SHIFT, VK_SPACE,
    VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, ICON_BIG, ICON_SMALL, IsIconic, KillTimer, PostQuitMessage, SW_HIDE, SW_RESTORE,
    SW_SHOW, SWP_NOACTIVATE, SWP_NOZORDER, SendMessageW, SetForegroundWindow, SetTimer,
    SetWindowPos, ShowWindow, WM_SETICON,
};

use super::dragdrop::{self, DropBridge, DropMode};
use super::edits::{self, Edits};
use super::engine::{self, CommandOutcome, CommandQueue, CommandTag, SnapshotCache, StartupSlot};
use super::layout::{Hit, Layout};
use super::model::{Peer, Snapshot, Transfer, file_key, friendly_error};
use super::theme::{CONTENT_PAD, Fonts, INK, Point, Rect, SURFACE, TRANSFER_BAR_H, scale_f};
use super::tray::{self, Tray, TrayAction};
use super::{WM_APP_SNAPSHOT, WM_APP_STARTUP, tray_text};
use super::{update, win32};

pub const TIMER_ID: usize = 1;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum View {
    Shared,
    Direct(String),
    Transfers,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Modal {
    AddDevice,
    Remove,
    PrivateIp,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AddTab {
    Invite,
    Join,
}

#[derive(Clone, Debug)]
pub enum InviteStatus {
    Loading,
    Ready,
    Error(String),
}

pub struct Invite {
    pub status: InviteStatus,
    pub code: String,
    pub at: Instant,
    pub qr: Option<QrData>,
}

pub struct QrData {
    pub width: usize,
    pub modules: Vec<bool>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Error,
}

pub struct Toast {
    pub text: String,
    pub kind: ToastKind,
    pub until: Instant,
}

pub enum UpdateState {
    Idle,
    Checking,
    Available(update::Release),
    Downloading(update::Release),
    Ready(update::Release),
}

impl UpdateState {
    pub fn busy(&self) -> bool {
        matches!(self, Self::Checking | Self::Downloading(_))
    }
}

pub struct App {
    pub hwnd: HWND,
    pub dpi: u32,
    pub width_dip: f32,
    pub height_dip: f32,
    pub layout: Layout,
    pub data_dir: PathBuf,

    pub engine: Option<Engine>,
    pub starting: bool,
    pub startup_error: Option<String>,
    pub snap: Snapshot,
    pub snap_loaded: bool,
    pub view: View,
    pub last_view: View,
    pub selected_peer: Option<String>,
    pub rail_collapsed: bool,

    pub modal: Option<Modal>,
    pub add_tab: AddTab,
    pub invite: Option<Invite>,
    pub join_text: String,
    pub joining: bool,
    pub join_error: Option<String>,
    pub creating: bool,
    pub name_text: String,
    pub name_dirty: bool,
    pub rename_busy: bool,
    pub update: UpdateState,
    text_draft: Option<(String, String)>,
    text_sending: bool,
    pub remove_peer: Option<Peer>,
    pub private_peer: Option<Peer>,
    private_busy: bool,
    pub removing: bool,

    pub scroll_peers: f32,
    pub scroll_shared: f32,
    pub scroll_transfers: f32,
    pub scroll_settings: f32,

    pub hover: Option<Hit>,
    pub focus: Option<Hit>,
    pub pressed: Option<Hit>,
    pub keyboard_mode: bool,
    pub mouse_tracked: bool,

    pub toast: Option<Toast>,
    pub dragging: bool,
    pub drag_count: usize,
    pub drop_bridge: Option<Arc<DropBridge>>,
    pub drop_target: *mut c_void,
    pub drop_registered: bool,

    pub tray: Option<Tray>,
    pub last_tray_tip: String,
    pub tray_balloon_shown: bool,
    pub hicon_big: isize,
    pub hicon_small: isize,

    pub fonts: Option<Fonts>,
    pub edits: Edits,
    pub backbuffer: Option<super::paint::BackBuffer>,
    pub white_brush: HBRUSH,

    pub tick: u64,
    pub spinner: f32,
    pub started: Instant,
    pub last_second: u64,
    pub syncing_text: bool,

    pub stop: Arc<AtomicBool>,
    pub snapshot_cache: SnapshotCache,
    pub command_queue: CommandQueue,
    pub startup_slot: StartupSlot,
    pub poller_started: bool,
    pub exiting: bool,
}

impl App {
    pub fn new(data_dir: PathBuf) -> Box<Self> {
        Box::new(Self {
            hwnd: null_mut(),
            dpi: 96,
            width_dip: 0.0,
            height_dip: 0.0,
            layout: Layout::empty(),
            data_dir,
            engine: None,
            starting: true,
            startup_error: None,
            snap: Snapshot::default(),
            snap_loaded: false,
            view: View::Shared,
            last_view: View::Shared,
            selected_peer: None,
            rail_collapsed: false,
            modal: None,
            add_tab: AddTab::Invite,
            invite: None,
            join_text: String::new(),
            joining: false,
            join_error: None,
            creating: false,
            name_text: String::new(),
            name_dirty: false,
            rename_busy: false,
            update: UpdateState::Idle,
            text_draft: None,
            text_sending: false,
            remove_peer: None,
            private_peer: None,
            private_busy: false,
            removing: false,
            scroll_peers: 0.0,
            scroll_shared: 0.0,
            scroll_transfers: 0.0,
            scroll_settings: 0.0,
            hover: None,
            focus: None,
            pressed: None,
            keyboard_mode: false,
            mouse_tracked: false,
            toast: None,
            dragging: false,
            drag_count: 0,
            drop_bridge: None,
            drop_target: null_mut(),
            drop_registered: false,
            tray: None,
            last_tray_tip: String::new(),
            tray_balloon_shown: false,
            hicon_big: 0,
            hicon_small: 0,
            fonts: None,
            edits: Edits::default(),
            backbuffer: None,
            white_brush: null_mut(),
            tick: 0,
            spinner: 0.0,
            started: Instant::now(),
            last_second: 0,
            syncing_text: false,
            stop: Arc::new(AtomicBool::new(false)),
            snapshot_cache: Arc::new(Mutex::new(None)),
            command_queue: Arc::new(Mutex::new(Vec::new())),
            startup_slot: Arc::new(Mutex::new(None)),
            poller_started: false,
            exiting: false,
        })
    }

    pub fn width_dip(&self) -> f32 {
        self.width_dip
    }

    pub fn height_dip(&self) -> f32 {
        self.height_dip
    }

    pub fn ready(&self) -> bool {
        !self.starting && self.startup_error.is_none() && self.engine.is_some()
    }

    pub fn invite_expired(&self) -> bool {
        self.invite.as_ref().is_some_and(|i| {
            matches!(i.status, InviteStatus::Ready) && i.at.elapsed() >= Duration::from_secs(300)
        })
    }

    pub fn invite_ready(&self) -> bool {
        self.invite
            .as_ref()
            .is_some_and(|i| matches!(i.status, InviteStatus::Ready) && !i.code.is_empty())
            && !self.invite_expired()
    }

    pub fn invite_qr(&self) -> Option<&QrData> {
        self.invite.as_ref().and_then(|i| i.qr.as_ref())
    }

    pub fn invite_code(&self) -> Option<&str> {
        self.invite
            .as_ref()
            .map(|i| i.code.as_str())
            .filter(|c| !c.is_empty())
    }

    pub fn invite_error(&self) -> Option<&str> {
        self.invite.as_ref().and_then(|i| match &i.status {
            InviteStatus::Error(text) => Some(text.as_str()),
            _ => None,
        })
    }

    pub fn invite_loading(&self) -> bool {
        self.invite
            .as_ref()
            .map(|i| matches!(i.status, InviteStatus::Loading))
            .unwrap_or(true)
    }

    pub fn selected_peer_online(&self) -> Option<&Peer> {
        match &self.view {
            View::Direct(id) => self.snap.peer(id),
            _ => None,
        }
    }

    pub fn on_create(&mut self, hwnd: HWND) {
        self.hwnd = hwnd;
        self.dpi = win32::dpi_of(hwnd);
        self.update_size();
        self.fonts = Some(Fonts::new(self.dpi));
        unsafe {
            self.white_brush = CreateSolidBrush(SURFACE.colorref());
        }
        self.install_controls();
        unsafe {
            SetTimer(hwnd, TIMER_ID, 100, None);
        }
        self.start_engine();
        self.refresh_layout();
        self.invalidate();
    }

    fn install_controls(&mut self) {
        let big = tray::make_app_icon(32);
        let small = tray::make_app_icon(16);
        self.hicon_big = big;
        self.hicon_small = small;
        unsafe {
            SendMessageW(self.hwnd, WM_SETICON, ICON_BIG as usize, big as isize);
            SendMessageW(self.hwnd, WM_SETICON, ICON_SMALL as usize, small as isize);
        }

        let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
        if let Some(fonts) = &self.fonts {
            let font = fonts.body as isize;
            self.edits = unsafe { Edits::create(self.hwnd, instance, font, self.dpi) };
        }

        let bridge = DropBridge::new(self.hwnd);
        self.drop_bridge = Some(bridge.clone());
        if let Some(target) = dragdrop::register(self.hwnd, bridge) {
            self.drop_target = target;
            self.drop_registered = true;
        } else {
            self.toast_now("拖放初始化失败，仍可使用「选文件」", ToastKind::Error);
        }
        self.sync_drop_mode();

        self.tray = Some(Tray::new(self.hwnd, small, "Lan File Share · 正在启动"));
        self.last_tray_tip = "Lan File Share · 正在启动".into();
    }

    fn start_engine(&mut self) {
        self.starting = true;
        self.startup_error = None;
        self.snap_loaded = false;
        if let Ok(mut slot) = self.startup_slot.lock() {
            *slot = None;
        }
        engine::open_engine(
            self.hwnd,
            self.data_dir.clone(),
            self.startup_slot.clone(),
            WM_APP_STARTUP,
        );
    }

    pub fn on_startup_result(&mut self) {
        let result = self
            .startup_slot
            .lock()
            .ok()
            .and_then(|mut slot| slot.take());
        match result {
            Some(Ok(engine)) => {
                self.starting = false;
                self.startup_error = None;
                self.engine = Some(engine.clone());
                lan_file_share::local_mcp::start(engine.clone(), self.data_dir.clone());
                if !self.poller_started {
                    self.poller_started = true;
                    engine::spawn_poller(
                        engine.clone(),
                        self.hwnd,
                        self.stop.clone(),
                        self.snapshot_cache.clone(),
                        WM_APP_SNAPSHOT,
                    );
                }
                engine::refresh_once(
                    engine,
                    self.hwnd,
                    self.snapshot_cache.clone(),
                    WM_APP_SNAPSHOT,
                );
                self.set_tray_tip("Lan File Share · 正在读取状态");
            }
            Some(Err(error)) => {
                self.starting = false;
                self.engine = None;
                self.startup_error = Some(error);
                self.set_tray_tip("Lan File Share · 启动失败");
            }
            None => {}
        }
        self.refresh_layout();
        self.invalidate();
    }

    pub fn on_snapshot(&mut self) {
        let value = self
            .snapshot_cache
            .lock()
            .ok()
            .and_then(|mut cache| cache.take());
        let Some(value) = value else {
            return;
        };
        let next = Snapshot::parse(&value);
        if next.name != self.snap.name && !self.name_dirty && !self.edits.name_focused() {
            self.name_text = next.name.clone();
        }
        let first_pair = if self.snap.peers.is_empty()
            && self.modal == Some(Modal::AddDevice)
            && self.add_tab == AddTab::Invite
            && self.invite_ready()
            && next.peers.len() == 1
        {
            Some((next.peers[0].id.clone(), next.peers[0].online))
        } else {
            None
        };
        self.snap = next;
        self.snap_loaded = true;
        if let Some((id, online)) = first_pair {
            self.modal = None;
            self.invite = None;
            self.set_view(View::Direct(id));
            let message = if online {
                "配对成功，选文件即可发送"
            } else {
                "配对成功，等待设备上线"
            };
            self.toast_now(message, ToastKind::Success);
        }
        if let View::Direct(id) = self.view.clone() {
            if self.snap.peer(&id).is_none() {
                self.view = View::Shared;
            }
        }
        if !self.snap.group && matches!(self.modal, Some(Modal::Remove)) {
            self.modal = None;
            self.remove_peer = None;
        }
        if let Some(peer) = &self.remove_peer {
            if self.snap.peer(&peer.id).is_none() {
                self.modal = None;
                self.remove_peer = None;
            }
        }
        if self
            .private_peer
            .as_ref()
            .is_some_and(|p| self.snap.peer(&p.id).is_none())
        {
            self.close_modal();
        }
        self.set_tray_tip(&format!("Lan File Share · {}", tray_text(&self.snap)));
        self.update_title();
        self.refresh_layout();
        self.invalidate();
    }

    pub fn on_command_done(&mut self) {
        let outcomes: Vec<CommandOutcome> = self
            .command_queue
            .lock()
            .map(|mut queue| std::mem::take(&mut *queue))
            .unwrap_or_default();
        if outcomes.is_empty() {
            return;
        }
        for outcome in outcomes {
            self.apply_outcome(outcome);
        }
        if let Some(engine) = &self.engine {
            engine::refresh_once(
                engine.clone(),
                self.hwnd,
                self.snapshot_cache.clone(),
                WM_APP_SNAPSHOT,
            );
        }
        self.refresh_layout();
        self.invalidate();
    }

    fn apply_outcome(&mut self, outcome: CommandOutcome) {
        match outcome.tag {
            CommandTag::Create => {
                self.creating = false;
                match outcome.result {
                    Ok(_) => self.show_invite_modal(),
                    Err(error) => self.toast_now(
                        &format!("创建失败：{}", friendly_error(&error)),
                        ToastKind::Error,
                    ),
                }
            }
            CommandTag::Invite(requested_at) => {
                if !self
                    .invite
                    .as_ref()
                    .is_some_and(|invite| invite.at == requested_at)
                {
                    return;
                }
                match outcome.result {
                    Ok(value) => {
                        let code = value
                            .get("code")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        if !lan_file_share::is_pin(&code) {
                            let message = "未能生成配对码".to_string();
                            self.invite = Some(Invite {
                                status: InviteStatus::Error(message),
                                code: String::new(),
                                at: Instant::now(),
                                qr: None,
                            });
                        } else {
                            let qr = value["qr"].as_str().and_then(build_qr);
                            self.invite = Some(Invite {
                                status: InviteStatus::Ready,
                                code,
                                at: Instant::now(),
                                qr,
                            });
                            if self.modal == Some(Modal::AddDevice)
                                && self.add_tab == AddTab::Invite
                            {
                                self.focus = Some(Hit::CopyInvite);
                            }
                        }
                    }
                    Err(error) => {
                        self.invite = Some(Invite {
                            status: InviteStatus::Error(friendly_error(&error)),
                            code: String::new(),
                            at: Instant::now(),
                            qr: None,
                        });
                    }
                }
            }
            CommandTag::Join => {
                self.joining = false;
                match outcome.result {
                    Ok(_) => {
                        self.invite = None;
                        self.modal = None;
                        self.add_tab = AddTab::Invite;
                        self.join_error = None;
                        self.focus = None;
                        self.set_view(View::Shared);
                        self.toast_now("已加入设备组", ToastKind::Success);
                    }
                    Err(error) => {
                        let message = friendly_error(&error);
                        if self.modal == Some(Modal::AddDevice) {
                            self.join_error = Some(message);
                        } else {
                            self.toast_now(&format!("加入失败：{message}"), ToastKind::Error);
                        }
                    }
                }
            }
            CommandTag::Remove { name } => {
                self.removing = false;
                match outcome.result {
                    Ok(_) => {
                        self.modal = None;
                        self.remove_peer = None;
                        self.focus = None;
                        self.toast_now(&format!("已移除 {name}"), ToastKind::Success);
                    }
                    Err(error) => {
                        self.toast_now(
                            &format!("移除失败：{}", friendly_error(&error)),
                            ToastKind::Error,
                        );
                    }
                }
            }
            CommandTag::Rename => {
                self.rename_busy = false;
                match outcome.result {
                    Ok(_) => {
                        self.name_dirty = false;
                        self.toast_now("设备名称已保存", ToastKind::Success);
                    }
                    Err(error) => {
                        self.name_dirty = true;
                        self.toast_now(
                            &format!("保存名称失败：{}", friendly_error(&error)),
                            ToastKind::Error,
                        );
                    }
                }
            }
            CommandTag::PrivateIp => {
                self.private_busy = false;
                match outcome.result {
                    Ok(_) => {
                        if self.modal == Some(Modal::PrivateIp) {
                            self.close_modal();
                        }
                        self.toast_now("私网地址已保存", ToastKind::Success);
                    }
                    Err(error) => self.toast_now(&error, ToastKind::Error),
                }
            }
            CommandTag::Directory => match outcome.result {
                Ok(_) => self.toast_now("接收目录已更新", ToastKind::Success),
                Err(error) => self.toast_now(
                    &format!("更改目录失败：{}", friendly_error(&error)),
                    ToastKind::Error,
                ),
            },
            CommandTag::CheckUpdate => {
                self.update = UpdateState::Idle;
                match outcome.result.and_then(|value| {
                    serde_json::from_value::<Option<update::Release>>(value)
                        .map_err(|_| "无法读取更新信息".into())
                }) {
                    Ok(Some(release)) => {
                        self.toast_now(&format!("发现新版 {}", release.tag), ToastKind::Success);
                        self.update = UpdateState::Available(release);
                    }
                    Ok(None) => self.toast_now("当前已是最新版本", ToastKind::Success),
                    Err(error) => self.toast_now(&error, ToastKind::Error),
                }
            }
            CommandTag::DownloadUpdate => {
                if let UpdateState::Downloading(release) = &self.update {
                    match outcome.result {
                        Ok(_) => {
                            self.update = UpdateState::Ready(release.clone());
                            self.install_update();
                            if self.exiting {
                                return;
                            }
                        }
                        Err(error) => {
                            self.update = UpdateState::Available(release.clone());
                            self.toast_now(&format!("下载更新失败：{error}"), ToastKind::Error);
                        }
                    }
                }
            }
            CommandTag::SendText => {
                self.text_sending = false;
                match outcome.result {
                    Ok(value) => {
                        if self
                            .text_draft
                            .as_ref()
                            .is_some_and(|(id, _)| self.view == View::Direct(id.clone()))
                        {
                            self.scroll_transfers = 0.0;
                        }
                        self.text_draft = None;
                        let message = if value["history_saved"] == true {
                            "文本已送达"
                        } else {
                            "文本已送达，但未能保存本机记录"
                        };
                        self.toast_now(message, ToastKind::Success);
                    }
                    Err(error) => self.toast_now(&friendly_error(&error), ToastKind::Error),
                }
            }
            CommandTag::Send {
                count,
                peer_id,
                peer_name,
            } => match outcome.result {
                Ok(_) => {
                    if self.view == View::Direct(peer_id) {
                        self.scroll_transfers = 0.0;
                    }
                    self.toast_now(
                        &format!("已提交 {count} 个文件给 {peer_name}"),
                        ToastKind::Info,
                    );
                }
                Err(error) => self.toast_now(
                    &format!("发送失败：{}", friendly_error(&error)),
                    ToastKind::Error,
                ),
            },
            CommandTag::Share { count } => match outcome.result {
                Ok(_) => self.toast_now(&format!("已共享 {count} 个文件"), ToastKind::Success),
                Err(error) => self.toast_now(
                    &format!("共享失败：{}", friendly_error(&error)),
                    ToastKind::Error,
                ),
            },
            CommandTag::Download { name } => match outcome.result {
                Ok(_) => self.toast_now(&format!("已开始下载 {name}"), ToastKind::Success),
                Err(error) => self.toast_now(
                    &format!("下载失败：{}", friendly_error(&error)),
                    ToastKind::Error,
                ),
            },
            CommandTag::Cancel => match outcome.result {
                Ok(_) => self.toast_now("已取消该传输", ToastKind::Info),
                Err(error) => self.toast_now(
                    &format!("取消失败：{}", friendly_error(&error)),
                    ToastKind::Error,
                ),
            },
        }
    }

    pub fn set_view(&mut self, view: View) {
        if let View::Direct(id) = &view {
            if self.snap.peer(id).is_none() {
                return;
            }
            self.selected_peer = Some(id.clone());
        }
        if !matches!(view, View::Transfers) {
            self.last_view = view.clone();
        }
        if self.view != view && matches!(view, View::Direct(_) | View::Transfers) {
            self.scroll_transfers = 0.0;
        }
        self.view = view;
        self.focus = None;
        self.hover = None;
        self.pressed = None;
        self.update_title();
        self.refresh_layout();
        self.invalidate();
    }

    pub fn toggle_transfers(&mut self) {
        if matches!(self.view, View::Transfers) {
            let back = self.last_view.clone();
            self.set_view(back);
        } else {
            let current = self.view.clone();
            if !matches!(current, View::Transfers) {
                self.last_view = current;
            }
            self.set_view(View::Transfers);
        }
    }

    pub fn update_title(&mut self) {
        if self.hwnd.is_null() {
            return;
        }
        let title = if !self.ready() || !self.snap_loaded || !self.snap.group {
            "Lan File Share".to_string()
        } else {
            match &self.view {
                View::Shared => "Lan File Share - 组内共享".into(),
                View::Direct(id) => {
                    let name = self
                        .snap
                        .peer(id)
                        .map(|p| p.name.as_str())
                        .unwrap_or("设备");
                    format!("Lan File Share - 与 {name} 的传输")
                }
                View::Transfers => "Lan File Share - 传输".into(),
                View::Settings => "Lan File Share - 设置".into(),
            }
        };
        win32::set_text(self.hwnd, &title);
    }

    fn set_tray_tip(&mut self, tip: &str) {
        if tip == self.last_tray_tip {
            return;
        }
        self.last_tray_tip = tip.to_string();
        if let Some(tray) = &mut self.tray {
            tray.update_tip(tip);
        }
    }

    pub fn refresh_layout(&mut self) {
        let first = self.compute_layout();
        let mut changed = false;
        if self.scroll_peers > first.max_scroll_peers {
            self.scroll_peers = first.max_scroll_peers;
            changed = true;
        }
        if self.scroll_peers < 0.0 {
            self.scroll_peers = 0.0;
            changed = true;
        }
        if self.scroll_shared > first.max_scroll_shared {
            self.scroll_shared = first.max_scroll_shared;
            changed = true;
        }
        if self.scroll_shared < 0.0 {
            self.scroll_shared = 0.0;
            changed = true;
        }
        if self.scroll_transfers > first.max_scroll_transfers {
            self.scroll_transfers = first.max_scroll_transfers;
            changed = true;
        }
        if self.scroll_transfers < 0.0 {
            self.scroll_transfers = 0.0;
            changed = true;
        }
        if self.scroll_settings > first.max_scroll_settings {
            self.scroll_settings = first.max_scroll_settings;
            changed = true;
        }
        if self.scroll_settings < 0.0 {
            self.scroll_settings = 0.0;
            changed = true;
        }
        self.layout = if changed {
            self.compute_layout()
        } else {
            first
        };
        let focusables = self.layout.focusables(self);
        if let Some(focus) = &self.focus {
            if !focusables.contains(focus) {
                self.focus = None;
            }
        }
        self.sync_edits();
        self.sync_drop_mode();
        self.update_title();
    }

    pub fn sync_drop_mode(&mut self) {
        let Some(bridge) = &self.drop_bridge else {
            return;
        };
        let mode = if !self.ready() || !self.snap_loaded {
            DropMode::None
        } else if !self.snap.group {
            DropMode::Blocked {
                text: "先创建或加入设备组".into(),
            }
        } else if self.modal.is_some() {
            DropMode::Blocked {
                text: "请先关闭当前对话框".into(),
            }
        } else {
            match &self.view {
                View::Shared => DropMode::Share,
                View::Direct(id) => match self.snap.peer(id) {
                    Some(peer) if peer.online => DropMode::Send {
                        peer: peer.id.clone(),
                        name: peer.name.clone(),
                    },
                    Some(peer) => DropMode::Blocked {
                        text: format!("{} 当前离线，无法发送", peer.name),
                    },
                    None => DropMode::Blocked {
                        text: "请先选择设备".into(),
                    },
                },
                View::Transfers | View::Settings => DropMode::Blocked {
                    text: "在左侧选择设备，或打开组内共享".into(),
                },
            }
        };
        bridge.set_mode(mode);
    }

    pub fn sync_edits(&mut self) {
        let name_visible = self.ready()
            && self.snap_loaded
            && matches!(self.view, View::Settings)
            && self.modal.is_none();
        if name_visible {
            if let Some(settings) = self.layout.settings() {
                let (x, y, w, h) = settings.name_edit.px(self.dpi);
                self.edits.place(self.edits.name, x, y, w, h);
                self.edits.show(self.edits.name);
                if !self.edits.name_focused() && !self.name_dirty {
                    let current = self.edits.name_text();
                    if current != self.name_text {
                        self.syncing_text = true;
                        self.edits.set_name(&self.name_text);
                        self.syncing_text = false;
                    }
                }
            }
        } else {
            self.edits.hide(self.edits.name);
        }

        let join_visible = self.modal == Some(Modal::AddDevice) && self.add_tab == AddTab::Join;
        if join_visible {
            if let Some(join) = self.layout.modal.as_ref().and_then(|m| m.join.as_ref()) {
                let (x, y, w, h) = join.edit.px(self.dpi);
                self.edits.place(self.edits.join, x, y, w, h);
                self.edits.show(self.edits.join);
            }
        } else {
            self.edits.hide(self.edits.join);
        }
        if let Some(private) = self
            .layout
            .modal
            .as_ref()
            .and_then(|m| m.private_ip.as_ref())
        {
            let (x, y, w, h) = private.edit.px(self.dpi);
            self.edits.place(self.edits.private_ip, x, y, w, h);
            self.edits.show(self.edits.private_ip);
        } else {
            self.edits.hide(self.edits.private_ip);
        }
    }

    pub fn apply_edit_font(&self) {
        if let Some(fonts) = &self.fonts {
            unsafe {
                SendMessageW(self.edits.name, 0x0030, fonts.body as usize, 1);
                SendMessageW(self.edits.join, 0x0030, fonts.body as usize, 1);
                SendMessageW(self.edits.private_ip, 0x0030, fonts.body as usize, 1);
            }
        }
    }

    pub fn on_size(&mut self) {
        self.update_size();
        self.refresh_layout();
        self.invalidate();
    }

    fn update_size(&mut self) {
        let (w, h) = win32::client_size(self.hwnd);
        self.width_dip = w as f32 * 96.0 / self.dpi as f32;
        self.height_dip = h as f32 * 96.0 / self.dpi as f32;
    }

    pub fn on_dpi_changed(&mut self, dpi: u32) {
        self.dpi = dpi;
        self.fonts = Some(Fonts::new(dpi));
        self.apply_edit_font();
        self.update_size();
        self.refresh_layout();
        self.invalidate();
    }

    pub fn invalidate(&self) {
        if !self.hwnd.is_null() {
            unsafe {
                InvalidateRect(self.hwnd, null_mut(), 0);
            }
        }
    }

    pub fn on_timer(&mut self) {
        self.tick = self.tick.wrapping_add(1);
        self.spinner = (self.spinner + 14.0) % 360.0;
        let mut redraw = false;
        if self.starting {
            redraw = true;
        }
        if let Some(toast) = &self.toast {
            if toast.until <= Instant::now() {
                self.toast = None;
                redraw = true;
            }
        }
        let second = self.started.elapsed().as_secs();
        if second != self.last_second {
            self.last_second = second;
            if let Some(invite) = self
                .layout
                .modal
                .as_ref()
                .and_then(|modal| modal.invite.as_ref())
            {
                redraw |= invite.loading;
                if invite.expired != self.invite_expired() {
                    let copy_focused = self.focus == Some(Hit::CopyInvite);
                    self.refresh_layout();
                    if copy_focused {
                        self.focus = Some(Hit::RegenerateInvite);
                    }
                    redraw = true;
                }
            }
        }
        if redraw {
            self.invalidate();
        }
    }

    pub fn toast_now(&mut self, text: &str, kind: ToastKind) {
        self.toast = Some(Toast {
            text: text.to_string(),
            kind,
            until: Instant::now() + Duration::from_secs(4),
        });
        self.invalidate();
    }

    pub fn on_mouse_move(&mut self, x: i32, y: i32) {
        if !self.mouse_tracked {
            let mut track = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            unsafe {
                TrackMouseEvent(&mut track);
            }
            self.mouse_tracked = true;
        }
        let point = win32::to_dip(self.hwnd, x, y, self.dpi);
        let hit = self.layout.hit_test(point);
        if hit != self.hover {
            self.hover = hit;
            self.invalidate();
        }
    }

    pub fn on_mouse_leave(&mut self) {
        self.mouse_tracked = false;
        if self.hover.is_some() {
            self.hover = None;
            self.invalidate();
        }
    }

    pub fn on_lbutton_down(&mut self, x: i32, y: i32) {
        let point = win32::to_dip(self.hwnd, x, y, self.dpi);
        let hit = self.layout.hit_test(point);
        self.keyboard_mode = false;
        self.pressed = hit.clone();
        self.focus = match &hit {
            Some(Hit::ModalBackdrop) => None,
            other => other.clone(),
        };
        if !matches!(
            hit,
            Some(Hit::NameEdit) | Some(Hit::JoinEdit) | Some(Hit::PrivateEdit)
        ) {
            unsafe {
                SetFocus(self.hwnd);
            }
        }
        self.invalidate();
    }

    pub fn on_lbutton_up(&mut self, x: i32, y: i32) {
        let point = win32::to_dip(self.hwnd, x, y, self.dpi);
        let hit = self.layout.hit_test(point);
        let pressed = self.pressed.take();
        if pressed.is_some() && pressed == hit {
            if let Some(hit) = hit {
                self.activate(hit);
            }
        }
        self.invalidate();
    }

    pub fn on_double_click(&mut self, x: i32, y: i32) {
        let point = win32::to_dip(self.hwnd, x, y, self.dpi);
        if let Some(hit) = self.layout.hit_test(point) {
            self.activate(hit);
        }
    }

    pub fn on_wheel(&mut self, wparam: usize, lparam: isize) {
        if self.modal.is_some() {
            return;
        }
        let mut pt = POINT {
            x: (lparam & 0xFFFF) as u16 as i16 as i32,
            y: ((lparam >> 16) & 0xFFFF) as u16 as i16 as i32,
        };
        unsafe {
            ScreenToClient(self.hwnd, &mut pt);
        }
        let point = win32::to_dip(self.hwnd, pt.x, pt.y, self.dpi);
        let delta = ((wparam >> 16) & 0xFFFF) as u16 as i16 as i32;
        let amount = -(delta as f32 / 120.0) * 64.0;
        if self.layout.peers_area.contains(point) {
            self.scroll_peers =
                (self.scroll_peers + amount).clamp(0.0, self.layout.max_scroll_peers);
        } else {
            match &self.view {
                View::Shared => {
                    self.scroll_shared =
                        (self.scroll_shared + amount).clamp(0.0, self.layout.max_scroll_shared);
                }
                View::Direct(_) | View::Transfers => {
                    self.scroll_transfers = (self.scroll_transfers + amount)
                        .clamp(0.0, self.layout.max_scroll_transfers);
                }
                View::Settings => {
                    self.scroll_settings =
                        (self.scroll_settings + amount).clamp(0.0, self.layout.max_scroll_settings);
                }
            }
        }
        self.refresh_layout();
        self.invalidate();
    }

    pub fn page_scroll(&mut self, direction: i32) {
        let page = match &self.view {
            View::Shared => self.layout.shared().map(|p| p.list.h).unwrap_or(200.0),
            View::Direct(_) | View::Transfers => {
                self.layout.transfers().map(|p| p.list.h).unwrap_or(200.0)
            }
            View::Settings => self
                .layout
                .settings()
                .map(|p| p.viewport.h)
                .unwrap_or(200.0),
        };
        let amount = direction as f32 * (page - 48.0).max(0.0);
        match &self.view {
            View::Shared => {
                self.scroll_shared =
                    (self.scroll_shared + amount).clamp(0.0, self.layout.max_scroll_shared);
            }
            View::Direct(_) | View::Transfers => {
                self.scroll_transfers =
                    (self.scroll_transfers + amount).clamp(0.0, self.layout.max_scroll_transfers);
            }
            View::Settings => {
                self.scroll_settings =
                    (self.scroll_settings + amount).clamp(0.0, self.layout.max_scroll_settings);
            }
        }
        self.refresh_layout();
        self.invalidate();
    }

    pub fn scroll_home_end(&mut self, end: bool) {
        match &self.view {
            View::Shared => {
                self.scroll_shared = if end {
                    self.layout.max_scroll_shared
                } else {
                    0.0
                }
            }
            View::Direct(_) | View::Transfers => {
                self.scroll_transfers = if end {
                    self.layout.max_scroll_transfers
                } else {
                    0.0
                }
            }
            View::Settings => {
                self.scroll_settings = if end {
                    self.layout.max_scroll_settings
                } else {
                    0.0
                }
            }
        }
        self.refresh_layout();
        self.invalidate();
    }

    pub fn cycle_focus(&mut self, reverse: bool) {
        let hits = self.layout.focusables(self);
        if hits.is_empty() {
            self.focus = None;
            return;
        }
        let index = self
            .focus
            .as_ref()
            .and_then(|current| hits.iter().position(|hit| hit == current));
        let next = match index {
            Some(index) if reverse => (index + hits.len() - 1) % hits.len(),
            Some(index) => (index + 1) % hits.len(),
            None if reverse => hits.len() - 1,
            None => 0,
        };
        let target = hits[next].clone();
        self.focus = Some(target.clone());
        self.keyboard_mode = true;
        if target == Hit::NameEdit {
            self.edits.focus_name();
        } else if target == Hit::JoinEdit {
            self.edits.focus_join();
        } else if target == Hit::PrivateEdit {
            unsafe {
                SetFocus(self.edits.private_ip);
            }
        } else {
            unsafe {
                SetFocus(self.hwnd);
            }
        }
        self.invalidate();
    }

    pub fn activate_focused(&mut self) {
        if let Some(hit) = self.focus.clone() {
            self.activate(hit);
        }
    }

    pub fn activate(&mut self, hit: Hit) {
        match hit {
            Hit::ToggleRail => {
                self.rail_collapsed = !self.rail_collapsed;
                self.refresh_layout();
                self.invalidate();
            }
            Hit::NavGroup => self.set_view(View::Shared),
            Hit::Peer(id) => self.set_view(View::Direct(id)),
            Hit::AddDevice => self.open_add_modal(AddTab::Invite),
            Hit::Settings => self.set_view(View::Settings),
            Hit::TransferBar => self.toggle_transfers(),
            Hit::SelectFiles | Hit::DropZone => {
                if !self.ready() || !self.snap.group || self.modal.is_some() {
                    return;
                }
                if matches!(self.view, View::Shared) {
                    self.pick_and_share();
                } else if let View::Direct(id) = self.view.clone() {
                    if self.snap.peer(&id).map(|p| p.online).unwrap_or(false) {
                        self.pick_and_send(&id);
                    } else {
                        self.toast_now("设备离线，未开始发送", ToastKind::Error);
                    }
                }
            }
            Hit::SendText => self.compose_text(),
            Hit::ShareFiles => self.pick_and_share(),
            Hit::Download(peer, id) => self.start_download(&peer, &id),
            Hit::OpenTransfer(id) => {
                if let Some(text) = self
                    .snap
                    .transfers
                    .iter()
                    .find(|t| t.id == id)
                    .and_then(|t| t.text.clone())
                {
                    match super::dialogs::text_dialog(self.hwnd, "文本信息", &text, true) {
                        Ok(Some(text)) => match super::dialogs::copy_text(self.hwnd, &text) {
                            Ok(()) => self.toast_now("已复制文本", ToastKind::Success),
                            Err(error) => self.toast_now(&error, ToastKind::Error),
                        },
                        Ok(None) => {}
                        Err(error) => self.toast_now(&error, ToastKind::Error),
                    }
                    return;
                }
                if let Some(directory) = self
                    .snap
                    .transfers
                    .iter()
                    .find(|t| t.id == id)
                    .and_then(|transfer| transfer.saved_folder())
                {
                    if !super::dialogs::open_folder(self.hwnd, directory) {
                        self.toast_now(
                            "无法打开文件夹，请检查目录是否已移动或无权访问",
                            ToastKind::Error,
                        );
                    }
                }
            }
            Hit::CancelTransfer(id) => {
                self.toast_now("正在取消…", ToastKind::Info);
                self.fire(CommandTag::Cancel, "cancel", json!({ "id": id }));
            }
            Hit::CreateGroup => self.create_group(),
            Hit::OpenJoin => self.open_add_modal(AddTab::Join),
            Hit::RetryStartup => {
                self.start_engine();
                self.refresh_layout();
                self.invalidate();
            }
            Hit::QuitStartup => self.request_exit(),
            Hit::ChangeDir => self.change_directory(),
            Hit::CheckUpdate => self.check_update(),
            Hit::SaveName => self.commit_name(),
            Hit::NameEdit => {
                self.focus = Some(Hit::NameEdit);
                self.edits.focus_name();
            }
            Hit::RemovePeer(id) => self.open_remove_modal(&id),
            Hit::PrivatePeer(id) => self.open_private_ip(&id),
            Hit::PrivateEdit => unsafe {
                SetFocus(self.edits.private_ip);
            },
            Hit::PrivateSave => self.save_private_ip(),
            Hit::ModalClose | Hit::JoinCancel | Hit::RemoveCancel | Hit::ModalBackdrop => {
                self.close_modal()
            }
            Hit::TabInvite => {
                if !self.snap.group {
                    self.create_group();
                    return;
                }
                self.add_tab = AddTab::Invite;
                self.ensure_invite();
                self.focus = if self.invite_ready() {
                    Some(Hit::CopyInvite)
                } else {
                    Some(Hit::TabInvite)
                };
                self.refresh_layout();
                self.invalidate();
            }
            Hit::TabJoin => {
                self.add_tab = AddTab::Join;
                self.join_error = None;
                self.syncing_text = true;
                self.edits.set_join("");
                self.syncing_text = false;
                self.join_text.clear();
                self.focus = None;
                self.refresh_layout();
                self.edits.focus_join();
                self.invalidate();
            }
            Hit::CopyInvite => self.copy_invite(),
            Hit::RegenerateInvite => self.start_invite(),
            Hit::JoinEdit => {
                self.focus = Some(Hit::JoinEdit);
                self.edits.focus_join();
            }
            Hit::JoinSubmit => self.submit_join(),
            Hit::RemoveConfirm => self.confirm_remove(),
        }
    }

    pub fn create_group(&mut self) {
        if self.creating || !self.ready() {
            return;
        }
        self.creating = true;
        self.fire(CommandTag::Create, "create", json!({}));
        self.refresh_layout();
        self.invalidate();
    }

    pub fn open_add_modal(&mut self, tab: AddTab) {
        if !self.ready() || (tab == AddTab::Invite && !self.snap.group) {
            return;
        }
        if tab == AddTab::Invite {
            self.show_invite_modal();
            return;
        }
        self.modal = Some(Modal::AddDevice);
        self.add_tab = AddTab::Join;
        self.join_error = None;
        self.joining = false;
        self.syncing_text = true;
        self.edits.set_join("");
        self.syncing_text = false;
        self.join_text.clear();
        self.focus = None;
        self.refresh_layout();
        self.edits.focus_join();
        self.invalidate();
    }

    fn show_invite_modal(&mut self) {
        self.modal = Some(Modal::AddDevice);
        self.add_tab = AddTab::Invite;
        self.join_error = None;
        self.ensure_invite();
        self.focus = if self.invite_ready() {
            Some(Hit::CopyInvite)
        } else {
            Some(Hit::TabInvite)
        };
        self.refresh_layout();
        self.invalidate();
    }

    fn ensure_invite(&mut self) {
        if self.invite_ready() {
            return;
        }
        if self.invite_loading() && self.invite.is_some() && !self.invite_expired() {
            return;
        }
        self.start_invite();
    }

    pub fn start_invite(&mut self) {
        if !self.ready() {
            return;
        }
        let requested_at = Instant::now();
        self.invite = Some(Invite {
            status: InviteStatus::Loading,
            code: String::new(),
            at: requested_at,
            qr: None,
        });
        if !self.fire(CommandTag::Invite(requested_at), "invite", json!({})) {
            self.invite = Some(Invite {
                status: InviteStatus::Error("传输核心尚未就绪".into()),
                code: String::new(),
                at: requested_at,
                qr: None,
            });
        }
        self.refresh_layout();
        self.invalidate();
    }

    pub fn copy_invite(&mut self) {
        if !self.invite_ready() {
            return;
        }
        let code = self.invite_code().unwrap_or_default().to_string();
        match super::dialogs::copy_text(self.hwnd, &code) {
            Ok(()) => self.toast_now("配对码已复制", ToastKind::Success),
            Err(error) => self.toast_now(&error, ToastKind::Error),
        }
    }

    pub fn join_ready(&self) -> bool {
        !self.joining && lan_file_share::is_pin(self.join_text.trim())
    }

    pub fn submit_join(&mut self) {
        if self.joining {
            return;
        }
        let code = self.edits.join_text().trim().to_string();
        if !lan_file_share::is_pin(&code) {
            return;
        }
        let confirm_switch = self.snap.confirm_group_switch;
        if confirm_switch && !super::dialogs::confirm_group_switch(self.hwnd) {
            return;
        }
        self.join_text = code.clone();
        self.joining = true;
        self.join_error = None;
        self.fire(
            CommandTag::Join,
            "join",
            json!({ "code": code, "confirm_switch": confirm_switch }),
        );
        self.refresh_layout();
        self.invalidate();
    }

    fn open_private_ip(&mut self, id: &str) {
        if self.private_busy || self.edits.private_ip.is_null() {
            return;
        }
        let Some(peer) = self.snap.peer(id).cloned() else {
            return;
        };
        win32::set_text(self.edits.private_ip, &peer.private_ip);
        self.private_peer = Some(peer);
        self.modal = Some(Modal::PrivateIp);
        self.focus = Some(Hit::PrivateEdit);
        self.refresh_layout();
        unsafe {
            SetFocus(self.edits.private_ip);
        }
        self.invalidate();
    }

    fn save_private_ip(&mut self) {
        if self.private_busy {
            return;
        }
        let Some(peer) = &self.private_peer else {
            return;
        };
        let address = win32::get_text(self.edits.private_ip);
        self.private_busy = self.fire(
            CommandTag::PrivateIp,
            "peer_address",
            json!({"peer":peer.id,"address":address}),
        );
    }

    pub fn open_remove_modal(&mut self, peer_id: &str) {
        let Some(peer) = self.snap.peer(peer_id).cloned() else {
            return;
        };
        self.remove_peer = Some(peer);
        self.removing = false;
        self.modal = Some(Modal::Remove);
        self.focus = Some(Hit::RemoveCancel);
        self.refresh_layout();
        self.invalidate();
    }

    pub fn confirm_remove(&mut self) {
        if self.removing {
            return;
        }
        let Some(peer) = self.remove_peer.clone() else {
            return;
        };
        self.removing = true;
        self.fire(
            CommandTag::Remove {
                name: peer.name.clone(),
            },
            "remove",
            json!({ "peer": peer.id }),
        );
        self.refresh_layout();
        self.invalidate();
    }

    pub fn close_modal(&mut self) {
        if self.modal.is_none() {
            return;
        }
        self.modal = None;
        self.add_tab = AddTab::Invite;
        self.join_error = None;
        self.remove_peer = None;
        self.private_peer = None;
        self.focus = None;
        self.pressed = None;
        unsafe {
            SetFocus(self.hwnd);
        }
        self.refresh_layout();
        self.invalidate();
    }

    pub fn commit_name(&mut self) {
        if self.rename_busy || !self.ready() {
            return;
        }
        let text = self.edits.name_text().trim().to_string();
        if text.is_empty() {
            self.syncing_text = true;
            self.edits.set_name(&self.snap.name);
            self.syncing_text = false;
            self.name_text = self.snap.name.clone();
            self.name_dirty = false;
            self.toast_now("设备名称不能为空", ToastKind::Error);
            self.refresh_layout();
            return;
        }
        if text == self.snap.name {
            self.name_dirty = false;
            self.refresh_layout();
            return;
        }
        self.name_text = text.clone();
        self.name_dirty = true;
        self.rename_busy = true;
        self.fire(CommandTag::Rename, "rename", json!({ "name": text }));
        self.toast_now("正在保存设备名称…", ToastKind::Info);
        self.refresh_layout();
        self.invalidate();
    }

    pub fn change_directory(&mut self) {
        if !self.ready() {
            return;
        }
        match super::dialogs::pick_folder(self.hwnd) {
            Ok(Some(path)) => {
                let text = path.to_string_lossy().to_string();
                if self.fire(CommandTag::Directory, "directory", json!({ "path": text })) {
                    self.toast_now("正在更新接收目录…", ToastKind::Info);
                }
            }
            Ok(None) => {}
            Err(error) => self.toast_now(&error, ToastKind::Error),
        }
    }

    pub fn pick_and_share(&mut self) {
        if !self.ready() || !self.snap.group {
            return;
        }
        match super::dialogs::pick_files(self.hwnd) {
            Ok(paths) if !paths.is_empty() => self.begin_share(paths),
            Ok(_) => {}
            Err(error) => self.toast_now(&error, ToastKind::Error),
        }
    }

    pub fn pick_and_send(&mut self, peer_id: &str) {
        if !self.ready() {
            return;
        }
        let Some(peer) = self.snap.peer(peer_id) else {
            return;
        };
        if !peer.online {
            self.toast_now("设备离线，未开始发送", ToastKind::Error);
            return;
        }
        match super::dialogs::pick_files(self.hwnd) {
            Ok(paths) if !paths.is_empty() => self.begin_send(peer_id, paths),
            Ok(_) => {}
            Err(error) => self.toast_now(&error, ToastKind::Error),
        }
    }

    fn compose_text(&mut self) {
        let View::Direct(id) = self.view.clone() else {
            return;
        };
        let Some(peer) = self.snap.peer(&id).filter(|peer| peer.online) else {
            return;
        };
        if self.text_sending {
            self.toast_now("正在等待上条文本的送达结果", ToastKind::Info);
            return;
        }
        let draft = self
            .text_draft
            .as_ref()
            .filter(|(peer, _)| peer == &id)
            .map(|(_, text)| text.as_str())
            .unwrap_or("");
        match super::dialogs::text_dialog(
            self.hwnd,
            &format!("发送文本给 {}", peer.name),
            draft,
            false,
        ) {
            Ok(Some(text)) => {
                self.text_draft = Some((id.clone(), text.clone()));
                self.text_sending = self.fire(
                    CommandTag::SendText,
                    "send_text",
                    json!({"peer": id, "text": text}),
                );
                if self.text_sending {
                    self.toast_now("正在发送文本…", ToastKind::Info);
                }
            }
            Ok(None) => {}
            Err(error) => self.toast_now(&error, ToastKind::Error),
        }
    }

    pub fn begin_share(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() || !self.ready() {
            return;
        }
        let count = paths.len();
        let strings: Vec<String> = paths
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        if self.fire(
            CommandTag::Share { count },
            "share",
            json!({ "paths": strings }),
        ) {
            self.toast_now(&format!("正在共享 {count} 个文件…"), ToastKind::Info);
        }
    }

    pub fn begin_send(&mut self, peer_id: &str, paths: Vec<PathBuf>) {
        if paths.is_empty() || !self.ready() {
            return;
        }
        let Some(peer) = self.snap.peer(peer_id) else {
            return;
        };
        if !peer.online {
            self.toast_now("设备离线，未开始发送", ToastKind::Error);
            return;
        }
        let count = paths.len();
        let name = peer.name.clone();
        let peer_id = peer.id.clone();
        let strings: Vec<String> = paths
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        if self.fire(
            CommandTag::Send {
                count,
                peer_id: peer_id.clone(),
                peer_name: name.clone(),
            },
            "send",
            json!({ "peer": peer_id, "paths": strings }),
        ) {
            self.toast_now(
                &format!("正在准备发送 {count} 个文件给 {name}…"),
                ToastKind::Info,
            );
        }
    }

    fn start_download(&mut self, peer_id: &str, id: &str) {
        let Some(file) = self
            .snap
            .files
            .iter()
            .find(|f| f.peer == peer_id && f.id == id)
        else {
            return;
        };
        if file.mine || !file.online {
            self.toast_now("来源离线或为本机共享，无法下载", ToastKind::Error);
            return;
        }
        let name = file.name.clone();
        if self.fire(
            CommandTag::Download { name: name.clone() },
            "download",
            json!({ "peer": peer_id, "id": id }),
        ) {
            self.toast_now(&format!("正在开始下载 {name}…"), ToastKind::Info);
        }
    }

    fn check_update(&mut self) {
        let (tag, job): (_, Box<dyn FnOnce() -> anyhow::Result<Value> + Send>) = match &self.update
        {
            UpdateState::Idle => {
                self.update = UpdateState::Checking;
                (
                    CommandTag::CheckUpdate,
                    Box::new(|| Ok(serde_json::to_value(update::latest()?)?)),
                )
            }
            UpdateState::Available(release) => {
                let release = release.clone();
                let data = self.data_dir.clone();
                self.update = UpdateState::Downloading(release.clone());
                (
                    CommandTag::DownloadUpdate,
                    Box::new(move || {
                        update::download(&data, &release)?;
                        Ok(Value::Null)
                    }),
                )
            }
            UpdateState::Ready(_) => return self.install_update(),
            _ => return,
        };
        self.invalidate();
        engine::run_background(self.hwnd, self.command_queue.clone(), tag, job);
    }

    fn install_update(&mut self) {
        let UpdateState::Ready(release) = &self.update else {
            return;
        };
        let active = self
            .engine
            .as_ref()
            .is_some_and(|engine| Snapshot::parse(&engine.snapshot()).active_transfers() > 0);
        if active || self.text_sending {
            self.toast_now("已下载更新，传输结束后请选择安装更新", ToastKind::Info);
            return;
        }
        match update::start_install(&self.data_dir, release) {
            Ok(()) => self.exit_now(),
            Err(error) => self.toast_now(&format!("无法安装更新：{error}"), ToastKind::Error),
        }
    }

    fn fire(&mut self, tag: CommandTag, command: &'static str, args: Value) -> bool {
        let Some(engine) = &self.engine else {
            self.toast_now("传输核心尚未就绪", ToastKind::Error);
            return false;
        };
        engine::dispatch(
            engine.clone(),
            self.hwnd,
            self.command_queue.clone(),
            tag,
            command,
            args,
        );
        true
    }

    pub fn on_drag_enter(&mut self) {
        self.dragging = true;
        self.drag_count = self
            .drop_bridge
            .as_ref()
            .map(|bridge| bridge.path_count())
            .unwrap_or(0);
        self.invalidate();
    }

    pub fn on_drag_leave(&mut self) {
        self.dragging = false;
        self.drag_count = 0;
        self.invalidate();
    }

    pub fn on_drop_files(&mut self) {
        self.dragging = false;
        self.drag_count = 0;
        let Some(bridge) = &self.drop_bridge else {
            return;
        };
        let paths = bridge.take_pending();
        if paths.is_empty() {
            return;
        }
        if !self.ready() || !self.snap.group || self.modal.is_some() {
            self.toast_now("请先选择设备或组内共享", ToastKind::Error);
            return;
        }
        match self.view.clone() {
            View::Shared => self.begin_share(paths),
            View::Direct(id) => self.begin_send(&id, paths),
            View::Transfers | View::Settings => {
                self.toast_now("在左侧选择设备，或打开组内共享", ToastKind::Error)
            }
        }
    }

    pub fn on_name_changed(&mut self) {
        if self.syncing_text {
            return;
        }
        self.name_text = self.edits.name_text();
        self.name_dirty = self.name_text.trim() != self.snap.name;
        self.refresh_layout();
        self.invalidate();
    }

    pub fn on_join_changed(&mut self) {
        if self.syncing_text {
            return;
        }
        self.join_text = self.edits.join_text();
        self.refresh_layout();
        self.invalidate();
    }

    pub fn on_edit_enter(&mut self, role: usize) {
        if role == edits::ROLE_NAME {
            self.commit_name();
        } else if role == edits::ROLE_JOIN {
            self.submit_join();
        } else if role == edits::ROLE_PRIVATE {
            self.save_private_ip();
        }
    }

    pub fn on_edit_tab(&mut self, role: usize, shift: bool) {
        self.focus = Some(match role {
            edits::ROLE_NAME => Hit::NameEdit,
            edits::ROLE_PRIVATE => Hit::PrivateEdit,
            _ => Hit::JoinEdit,
        });
        self.cycle_focus(shift);
    }

    pub fn on_edit_escape(&mut self, role: usize) {
        if matches!(role, edits::ROLE_JOIN | edits::ROLE_PRIVATE) {
            self.close_modal();
        } else if role == edits::ROLE_NAME {
            self.syncing_text = true;
            self.edits.set_name(&self.snap.name);
            self.syncing_text = false;
            self.name_text = self.snap.name.clone();
            self.name_dirty = false;
            unsafe {
                SetFocus(self.hwnd);
            }
            self.refresh_layout();
            self.invalidate();
        }
    }

    pub fn on_key_down(&mut self, vk: u32) {
        let control = unsafe { GetKeyState(VK_CONTROL as i32) as u16 & 0x8000 != 0 };
        let shift = unsafe { GetKeyState(VK_SHIFT as i32) as u16 & 0x8000 != 0 };
        if self.modal.is_some() {
            if vk == VK_ESCAPE as u32 {
                self.close_modal();
            } else if vk == VK_TAB as u32 {
                self.cycle_focus(shift);
            } else if vk == VK_RETURN as u32 || vk == VK_SPACE as u32 {
                self.activate_focused();
            } else if control && vk == '1' as u32 {
                self.add_tab = AddTab::Invite;
                self.ensure_invite();
                self.refresh_layout();
                self.invalidate();
            } else if control && vk == '2' as u32 {
                self.activate(Hit::TabJoin);
            }
            return;
        }
        if vk == VK_ESCAPE as u32 {
            self.focus = None;
            self.hover = None;
            self.pressed = None;
            self.invalidate();
        } else if vk == VK_TAB as u32 {
            self.cycle_focus(shift);
        } else if vk == VK_RETURN as u32 || vk == VK_SPACE as u32 {
            self.activate_focused();
        } else if vk == VK_UP as u32 {
            self.navigate_peer(-1);
        } else if vk == VK_DOWN as u32 {
            self.navigate_peer(1);
        } else if vk == VK_PRIOR as u32 {
            self.page_scroll(-1);
        } else if vk == VK_NEXT as u32 {
            self.page_scroll(1);
        } else if vk == VK_HOME as u32 {
            self.scroll_home_end(false);
        } else if vk == VK_END as u32 {
            self.scroll_home_end(true);
        } else if vk == VK_F5 as u32 {
            self.refresh_snapshot();
        } else if control {
            if vk == '1' as u32 {
                self.set_view(View::Shared);
            } else if vk == '2' as u32 {
                self.set_view(View::Transfers);
            } else if vk == '3' as u32 {
                self.set_view(View::Settings);
            } else if vk == '4' as u32 {
                self.open_add_modal(AddTab::Invite);
            } else if vk == 'O' as u32 {
                if matches!(self.view, View::Shared) {
                    self.pick_and_share();
                } else if let View::Direct(id) = self.view.clone() {
                    self.pick_and_send(&id);
                }
            } else if vk == 'B' as u32 {
                self.rail_collapsed = !self.rail_collapsed;
                self.refresh_layout();
                self.invalidate();
            }
        }
    }

    fn navigate_peer(&mut self, delta: i32) {
        if !self.snap.group || self.snap.peers.is_empty() {
            return;
        }
        let current = match &self.view {
            View::Direct(id) => self.snap.peers.iter().position(|p| &p.id == id),
            _ => None,
        };
        let len = self.snap.peers.len() as i32;
        let next = match current {
            Some(index) => (index as i32 + delta).rem_euclid(len) as usize,
            None if delta < 0 => (len - 1) as usize,
            None => 0,
        };
        let id = self.snap.peers[next].id.clone();
        self.set_view(View::Direct(id.clone()));
        self.focus = Some(Hit::Peer(id));
        self.keyboard_mode = true;
        self.invalidate();
    }

    pub fn refresh_snapshot(&mut self) {
        if let Some(engine) = &self.engine {
            engine::refresh_once(
                engine.clone(),
                self.hwnd,
                self.snapshot_cache.clone(),
                WM_APP_SNAPSHOT,
            );
        }
    }

    pub fn hide_to_tray(&mut self) {
        if self.tray.is_none() {
            self.request_exit();
            return;
        }
        unsafe {
            ShowWindow(self.hwnd, SW_HIDE);
        }
        if !self.tray_balloon_shown {
            self.tray_balloon_shown = true;
            if let Some(tray) = &mut self.tray {
                tray.balloon("Lan File Share 仍在运行", "接收服务和传输会在托盘中继续。");
            }
        }
    }

    pub fn show_from_tray(&mut self) {
        unsafe {
            if IsIconic(self.hwnd) != 0 {
                ShowWindow(self.hwnd, SW_RESTORE);
            } else {
                ShowWindow(self.hwnd, SW_SHOW);
            }
            SetForegroundWindow(self.hwnd);
        }
        self.invalidate();
    }

    pub fn on_tray(&mut self, event: u32) {
        match event {
            0x0202 | 0x0203 => self.show_from_tray(), // WM_LBUTTONUP / WM_LBUTTONDBLCLK
            0x0205 => {
                let action = self
                    .tray
                    .as_ref()
                    .map(|tray| tray.show_menu(&self.snap))
                    .unwrap_or(TrayAction::None);
                match action {
                    TrayAction::Show => self.show_from_tray(),
                    TrayAction::Transfers => {
                        self.show_from_tray();
                        self.set_view(View::Transfers);
                    }
                    TrayAction::AddDevice => {
                        self.show_from_tray();
                        self.open_add_modal(AddTab::Invite);
                    }
                    TrayAction::Exit => self.request_exit(),
                    TrayAction::None => {}
                }
            }
            _ => {}
        }
    }

    pub fn request_exit(&mut self) {
        if self.exiting {
            return;
        }
        let active = self.snap.active_transfers() + usize::from(self.text_sending);
        if active > 0 && !super::dialogs::confirm_exit(self.hwnd, active) {
            return;
        }
        self.exit_now();
    }

    pub fn exit_now(&mut self) {
        if self.exiting {
            return;
        }
        self.exiting = true;
        self.stop.store(true, Ordering::Relaxed);
        unsafe {
            DestroyWindow(self.hwnd);
        }
    }

    pub fn on_destroy(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        unsafe {
            KillTimer(self.hwnd, TIMER_ID);
        }
        if let Some(mut tray) = self.tray.take() {
            tray.remove();
        }
        if self.drop_registered {
            dragdrop::unregister(self.hwnd, self.drop_target);
            self.drop_target = null_mut();
            self.drop_registered = false;
        }
        unsafe {
            PostQuitMessage(0);
        }
    }

    pub fn on_ctlcolor(&self, hdc: windows_sys::Win32::Graphics::Gdi::HDC) -> isize {
        unsafe {
            SetTextColor(hdc, INK.colorref());
            SetBkColor(hdc, SURFACE.colorref());
        }
        self.white_brush as isize
    }

    pub fn on_dpi_rect(&mut self, suggested: &RECT) {
        unsafe {
            SetWindowPos(
                self.hwnd,
                null_mut(),
                suggested.left,
                suggested.top,
                suggested.right - suggested.left,
                suggested.bottom - suggested.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        self.update_size();
    }

    pub fn is_interactive(&self, hit: &Hit) -> bool {
        !matches!(hit, Hit::ModalBackdrop)
    }

    pub fn cursor_is_hand(&self) -> bool {
        if self.modal.is_some() {
            return false;
        }
        let mut pt = POINT { x: 0, y: 0 };
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt);
            ScreenToClient(self.hwnd, &mut pt);
        }
        let point = win32::to_dip(self.hwnd, pt.x, pt.y, self.dpi);
        self.layout
            .hit_test(point)
            .map(|hit| self.is_interactive(&hit))
            .unwrap_or(false)
    }

    pub fn visible_file_key(&self, peer: &str, id: &str) -> String {
        file_key(peer, id)
    }

    pub fn latest_transfer_for(&self, peer: &str) -> Option<&Transfer> {
        self.snap
            .transfers
            .iter()
            .find(|t| t.peer == peer && t.direction == "send")
    }

    pub fn content_padding(&self) -> f32 {
        CONTENT_PAD
    }

    pub fn transfer_bar_height(&self) -> f32 {
        TRANSFER_BAR_H
    }

    pub fn scale(&self, value: f32) -> f32 {
        scale_f(value, self.dpi)
    }

    pub fn point(&self, x: f32, y: f32) -> Point {
        Point::new(x, y)
    }

    pub fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::new(x, y, w, h)
    }

    #[allow(dead_code)]
    pub fn focus_handle(&self) -> HWND {
        unsafe { GetFocus() }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if self.drop_registered {
            dragdrop::unregister(self.hwnd, self.drop_target);
            self.drop_registered = false;
        }
        if !self.white_brush.is_null() {
            unsafe {
                DeleteObject(self.white_brush);
            }
            self.white_brush = null_mut();
        }
        if self.hicon_big != 0 {
            tray::destroy_icon(self.hicon_big);
        }
        if self.hicon_small != 0 {
            tray::destroy_icon(self.hicon_small);
        }
    }
}

fn build_qr(code: &str) -> Option<QrData> {
    use qrcode::QrCode;
    let code = QrCode::new(code.as_bytes()).ok()?;
    let width = code.width();
    let modules = code
        .to_colors()
        .into_iter()
        .map(|color| color == qrcode::Color::Dark)
        .collect();
    Some(QrData { width, modules })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn successful_join_discards_previous_invitation_and_its_pending_result() {
        let mut app = App::new(PathBuf::new());
        let requested_at = Instant::now();
        app.invite = Some(Invite {
            status: InviteStatus::Loading,
            code: String::new(),
            at: requested_at,
            qr: None,
        });
        app.apply_outcome(CommandOutcome {
            tag: CommandTag::Join,
            result: Ok(json!({"ok": true})),
        });
        app.apply_outcome(CommandOutcome {
            tag: CommandTag::Invite(requested_at),
            result: Ok(json!({"code": "previous-invite"})),
        });
        assert!(app.invite.is_none());
    }

    #[test]
    fn invite_timeout_replaces_copy_action_without_an_engine_snapshot() {
        let mut app = App::new(PathBuf::new());
        app.width_dip = 1000.0;
        app.height_dip = 650.0;
        app.modal = Some(Modal::AddDevice);
        app.add_tab = AddTab::Invite;
        app.focus = Some(Hit::CopyInvite);
        app.started = Instant::now() - Duration::from_secs(2);
        app.invite = Some(Invite {
            status: InviteStatus::Ready,
            code: "012345".into(),
            at: Instant::now(),
            qr: None,
        });
        app.refresh_layout();
        let button = app.layout.hit_rect(&Hit::CopyInvite).unwrap().center();
        assert_eq!(app.layout.hit_test(button), Some(Hit::CopyInvite));
        let regenerate = app
            .layout
            .hit_rect(&Hit::RegenerateInvite)
            .unwrap()
            .center();
        assert_eq!(app.layout.hit_test(regenerate), Some(Hit::RegenerateInvite));

        app.invite.as_mut().unwrap().at -= Duration::from_secs(301);
        app.on_timer();

        assert_eq!(app.layout.hit_test(button), Some(Hit::RegenerateInvite));
        assert_eq!(app.focus, Some(Hit::RegenerateInvite));
        assert!(!app.invite_ready());
    }
}
