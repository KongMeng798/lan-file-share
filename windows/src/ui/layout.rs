//! 窗口布局与命中测试。所有坐标以 DIP 表示，绘制和鼠标处理共用同一份结果。

use super::app::{AddTab, App, InviteStatus, Modal, View};
use super::model::Transfer;
use super::theme::{CONTENT_PAD, Point, Rect, TRANSFER_BAR_H};

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Hit {
    ToggleRail,
    NavGroup,
    Peer(String),
    AddDevice,
    Settings,
    TransferBar,
    SelectFiles,
    SendText,
    ShareFiles,
    DropZone,
    Download(String, String),
    OpenTransfer(String),
    CancelTransfer(String),
    CreateGroup,
    OpenJoin,
    RetryStartup,
    QuitStartup,
    ChangeDir,
    CheckUpdate,
    SaveName,
    NameEdit,
    RemovePeer(String),
    PrivatePeer(String),
    PrivateEdit,
    PrivateSave,
    ModalClose,
    ModalBackdrop,
    TabInvite,
    TabJoin,
    CopyInvite,
    RegenerateInvite,
    JoinEdit,
    JoinSubmit,
    JoinCancel,
    RemoveConfirm,
    RemoveCancel,
}

pub struct Layout {
    pub dpi: u32,
    pub width: f32,
    pub height: f32,
    pub rail: Rect,
    pub rail_collapsed: bool,
    pub content: Rect,
    pub brand_icon: Rect,
    pub brand_text: Rect,
    pub rail_toggle: Rect,
    pub nav_group: Option<Rect>,
    pub section_label: Option<Rect>,
    pub peers_area: Rect,
    pub peer_rows: Vec<PeerSlot>,
    pub add_device: Option<Rect>,
    pub settings_nav: Rect,
    pub transfer_bar: Option<Rect>,
    pub page: PageLayout,
    pub modal: Option<ModalLayout>,
    pub max_scroll_peers: f32,
    pub max_scroll_shared: f32,
    pub max_scroll_transfers: f32,
    pub max_scroll_settings: f32,
}

pub struct PeerSlot {
    pub id: String,
    pub rect: Rect,
    pub icon: Rect,
    pub name: Rect,
    pub status: Rect,
    pub status_dot: Point,
}

pub struct Header {
    pub icon: Rect,
    pub title: Rect,
    pub subtitle: Rect,
    pub action: Option<Rect>,
}

pub struct FileSlot {
    pub peer: String,
    pub id: String,
    pub rect: Rect,
    pub icon: Rect,
    pub name: Rect,
    pub meta: Rect,
    pub action: Option<Rect>,
    pub state_label: Option<Rect>,
    pub state_text: String,
    pub downloadable: bool,
    pub mine: bool,
}

pub struct TransferSlot {
    pub id: String,
    pub rect: Rect,
    pub icon: Rect,
    pub name: Rect,
    pub meta: Rect,
    pub time: Rect,
    pub folder: Option<Rect>,
    pub state: Rect,
    pub progress: Option<Rect>,
    pub percent: Option<Rect>,
    pub action: Option<Rect>,
    pub kind: TransferSlotKind,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TransferSlotKind {
    Active,
    Waiting,
    Saved,
    Failed,
    Cancelled,
}

pub struct SettingsPeerSlot {
    pub id: String,
    pub rect: Rect,
    pub icon: Rect,
    pub name: Rect,
    pub status: Rect,
    pub remove: Rect,
    pub private_ip: Rect,
}

pub struct DirectLayout {
    pub drop: Rect,
    pub select: Rect,
    pub send_text: Rect,
    pub offline: bool,
    pub transfers: TransfersLayout,
}

pub struct SharedLayout {
    pub header: Header,
    pub list: Rect,
    pub files: Vec<FileSlot>,
    pub drop: Rect,
    pub empty: Option<Rect>,
}

pub struct TransfersLayout {
    pub header: Header,
    pub table: Rect,
    pub list: Rect,
    pub rows: Vec<TransferSlot>,
    pub empty: Option<Rect>,
}

impl TransferSlot {
    pub fn action_hit(&self) -> Option<Hit> {
        self.action?;
        match self.kind {
            TransferSlotKind::Saved => Some(Hit::OpenTransfer(self.id.clone())),
            TransferSlotKind::Active | TransferSlotKind::Waiting | TransferSlotKind::Failed => {
                Some(Hit::CancelTransfer(self.id.clone()))
            }
            TransferSlotKind::Cancelled => None,
        }
    }
}

impl TransfersLayout {
    fn action_at(&self, point: Point) -> Option<Hit> {
        if !self.list.contains(point) {
            return None;
        }
        self.rows
            .iter()
            .find(|row| row.action.is_some_and(|rect| rect.contains(point)))
            .and_then(TransferSlot::action_hit)
    }

    fn visible_actions(&self) -> impl Iterator<Item = Hit> + '_ {
        self.rows
            .iter()
            .filter(|row| {
                row.action
                    .is_some_and(|rect| self.list.contains(rect.center()))
            })
            .filter_map(TransferSlot::action_hit)
    }
}

pub struct SettingsLayout {
    pub header: Header,
    pub viewport: Rect,
    pub name_section: Rect,
    pub name_card: Rect,
    pub name_label: Rect,
    pub name_edit: Rect,
    pub save: Rect,
    pub dir_section: Rect,
    pub dir_card: Rect,
    pub dir_label: Rect,
    pub dir_value: Rect,
    pub change_dir: Rect,
    pub dir_hint: Rect,
    pub recv_hint: Rect,
    pub mgmt_section: Rect,
    pub mgmt_card: Rect,
    pub join_group: Option<Rect>,
    pub peers: Vec<SettingsPeerSlot>,
}

pub struct OnboardingLayout {
    pub left_icon: Rect,
    pub right_icon: Rect,
    pub arrow: Rect,
    pub title: Rect,
    pub subtitle: Rect,
    pub create: Rect,
    pub join: Rect,
    pub footnote: Rect,
}

pub struct StartupLayout {
    pub spinner: Point,
    pub radius: f32,
    pub title: Rect,
    pub subtitle: Rect,
    pub retry: Option<Rect>,
    pub quit: Option<Rect>,
}

pub enum PageLayout {
    Startup(StartupLayout),
    Onboarding(OnboardingLayout),
    Direct(DirectLayout),
    Shared(SharedLayout),
    Transfers(TransfersLayout),
    Settings(SettingsLayout),
}

pub struct PrivateLayout {
    pub description: Rect,
    pub edit: Rect,
    pub save: Rect,
}

pub struct ModalLayout {
    pub card: Rect,
    pub close: Rect,
    pub seg_invite: Rect,
    pub seg_join: Rect,
    pub invite: Option<InviteLayout>,
    pub join: Option<JoinLayout>,
    pub remove: Option<RemoveLayout>,
    pub private_ip: Option<PrivateLayout>,
}

pub struct InviteLayout {
    pub heading: Rect,
    pub qr: Rect,
    pub caption: Rect,
    pub code_label: Rect,
    pub code: Rect,
    pub copy: Rect,
    pub regen: Option<Rect>,
    pub message: Option<Rect>,
    pub footer: Rect,
    pub ready: bool,
    pub expired: bool,
    pub loading: bool,
    pub failed: bool,
}

pub struct JoinLayout {
    pub heading: Rect,
    pub label: Rect,
    pub edit: Rect,
    pub hint: Rect,
    pub error: Option<Rect>,
    pub submit: Rect,
    pub cancel: Rect,
}

pub struct RemoveLayout {
    pub body: Rect,
    pub confirm: Rect,
    pub cancel: Rect,
}

impl Layout {
    pub fn empty() -> Self {
        Self {
            dpi: 96,
            width: 0.0,
            height: 0.0,
            rail: Rect::default(),
            rail_collapsed: false,
            content: Rect::default(),
            brand_icon: Rect::default(),
            brand_text: Rect::default(),
            rail_toggle: Rect::default(),
            nav_group: None,
            section_label: None,
            peers_area: Rect::default(),
            peer_rows: Vec::new(),
            add_device: None,
            settings_nav: Rect::default(),
            transfer_bar: None,
            page: PageLayout::Startup(StartupLayout {
                spinner: Point::default(),
                radius: 14.0,
                title: Rect::default(),
                subtitle: Rect::default(),
                retry: None,
                quit: None,
            }),
            modal: None,
            max_scroll_peers: 0.0,
            max_scroll_shared: 0.0,
            max_scroll_transfers: 0.0,
            max_scroll_settings: 0.0,
        }
    }

    pub fn hit_test(&self, p: Point) -> Option<Hit> {
        if let Some(modal) = &self.modal {
            if !modal.card.contains(p) {
                return Some(Hit::ModalBackdrop);
            }
            if modal.close.contains(p) {
                return Some(Hit::ModalClose);
            }
            if modal.seg_invite.contains(p) {
                return Some(Hit::TabInvite);
            }
            if modal.seg_join.contains(p) {
                return Some(Hit::TabJoin);
            }
            if let Some(invite) = &modal.invite {
                if invite.regen.is_some_and(|rect| rect.contains(p)) {
                    return Some(Hit::RegenerateInvite);
                }
                if invite.ready && !invite.expired && invite.copy.contains(p) {
                    return Some(Hit::CopyInvite);
                }
            }
            if let Some(join) = &modal.join {
                if join.edit.contains(p) {
                    return Some(Hit::JoinEdit);
                }
                if join.submit.contains(p) {
                    return Some(Hit::JoinSubmit);
                }
                if join.cancel.contains(p) {
                    return Some(Hit::JoinCancel);
                }
            }
            if let Some(private) = &modal.private_ip {
                if private.edit.contains(p) {
                    return Some(Hit::PrivateEdit);
                }
                if private.save.contains(p) {
                    return Some(Hit::PrivateSave);
                }
            }
            if let Some(remove) = &modal.remove {
                if remove.confirm.contains(p) {
                    return Some(Hit::RemoveConfirm);
                }
                if remove.cancel.contains(p) {
                    return Some(Hit::RemoveCancel);
                }
            }
            return None;
        }

        if self.rail_toggle.contains(p) {
            return Some(Hit::ToggleRail);
        }
        if let Some(nav) = self.nav_group {
            if nav.contains(p) {
                return Some(Hit::NavGroup);
            }
        }
        if self.peers_area.contains(p) {
            for peer in &self.peer_rows {
                if peer.rect.contains(p) {
                    return Some(Hit::Peer(peer.id.clone()));
                }
            }
        }
        if let Some(add) = self.add_device {
            if add.contains(p) {
                return Some(Hit::AddDevice);
            }
        }
        if self.settings_nav.contains(p) {
            return Some(Hit::Settings);
        }
        if let Some(bar) = self.transfer_bar {
            if bar.contains(p) {
                return Some(Hit::TransferBar);
            }
        }

        match &self.page {
            PageLayout::Startup(page) => {
                if let Some(retry) = page.retry {
                    if retry.contains(p) {
                        return Some(Hit::RetryStartup);
                    }
                }
                if let Some(quit) = page.quit {
                    if quit.contains(p) {
                        return Some(Hit::QuitStartup);
                    }
                }
                None
            }
            PageLayout::Onboarding(page) => {
                if page.create.contains(p) {
                    Some(Hit::CreateGroup)
                } else if page.join.contains(p) {
                    Some(Hit::OpenJoin)
                } else {
                    None
                }
            }
            PageLayout::Direct(page) => {
                if page.select.contains(p) && !page.offline {
                    Some(Hit::SelectFiles)
                } else if page.send_text.contains(p) && !page.offline {
                    Some(Hit::SendText)
                } else if page.drop.contains(p) && !page.offline {
                    Some(Hit::DropZone)
                } else {
                    page.transfers.action_at(p)
                }
            }
            PageLayout::Shared(page) => {
                if let Some(action) = page.header.action {
                    if action.contains(p) {
                        return Some(Hit::ShareFiles);
                    }
                }
                if page.drop.contains(p) {
                    return Some(Hit::DropZone);
                }
                if page.list.contains(p) {
                    for file in &page.files {
                        if file.action.is_some_and(|r| r.contains(p)) {
                            return Some(Hit::Download(file.peer.clone(), file.id.clone()));
                        }
                    }
                }
                None
            }
            PageLayout::Transfers(page) => page.action_at(p),
            PageLayout::Settings(page) => {
                if page.header.action.is_some_and(|action| action.contains(p)) {
                    return Some(Hit::CheckUpdate);
                }
                if page.name_edit.contains(p) {
                    return Some(Hit::NameEdit);
                }
                if page.save.contains(p) {
                    return Some(Hit::SaveName);
                }
                if page.change_dir.contains(p) {
                    return Some(Hit::ChangeDir);
                }
                if page.join_group.is_some_and(|rect| rect.contains(p)) {
                    return Some(Hit::OpenJoin);
                }
                for peer in &page.peers {
                    if peer.private_ip.contains(p) {
                        return Some(Hit::PrivatePeer(peer.id.clone()));
                    }
                    if peer.remove.contains(p) {
                        return Some(Hit::RemovePeer(peer.id.clone()));
                    }
                }
                None
            }
        }
    }

    pub fn hit_rect(&self, hit: &Hit) -> Option<Rect> {
        match hit {
            Hit::ToggleRail => Some(self.rail_toggle),
            Hit::NavGroup => self.nav_group,
            Hit::Peer(id) => self.peer_rows.iter().find(|p| &p.id == id).map(|p| p.rect),
            Hit::AddDevice => self.add_device,
            Hit::Settings => Some(self.settings_nav),
            Hit::TransferBar => self.transfer_bar,
            Hit::ModalBackdrop => None,
            Hit::ModalClose => self.modal.as_ref().map(|m| m.close),
            Hit::TabInvite => self.modal.as_ref().map(|m| m.seg_invite),
            Hit::TabJoin => self.modal.as_ref().map(|m| m.seg_join),
            Hit::CopyInvite => self
                .modal
                .as_ref()
                .and_then(|m| m.invite.as_ref())
                .map(|i| i.copy),
            Hit::RegenerateInvite => self
                .modal
                .as_ref()
                .and_then(|m| m.invite.as_ref())
                .and_then(|i| i.regen),
            Hit::JoinEdit => self
                .modal
                .as_ref()
                .and_then(|m| m.join.as_ref())
                .map(|j| j.edit),
            Hit::JoinSubmit => self
                .modal
                .as_ref()
                .and_then(|m| m.join.as_ref())
                .map(|j| j.submit),
            Hit::JoinCancel => self
                .modal
                .as_ref()
                .and_then(|m| m.join.as_ref())
                .map(|j| j.cancel),
            Hit::RemoveConfirm => self
                .modal
                .as_ref()
                .and_then(|m| m.remove.as_ref())
                .map(|r| r.confirm),
            Hit::RemoveCancel => self
                .modal
                .as_ref()
                .and_then(|m| m.remove.as_ref())
                .map(|r| r.cancel),
            Hit::SelectFiles => self.direct().map(|d| d.select),
            Hit::SendText => self.direct().map(|d| d.send_text),
            Hit::ShareFiles => self.shared().and_then(|s| s.header.action),
            Hit::DropZone => match &self.page {
                PageLayout::Direct(d) => Some(d.drop),
                PageLayout::Shared(s) => Some(s.drop),
                _ => None,
            },
            Hit::Download(peer, id) => self.shared().and_then(|s| {
                s.files
                    .iter()
                    .find(|f| &f.peer == peer && &f.id == id)
                    .and_then(|f| f.action)
            }),
            Hit::OpenTransfer(id) | Hit::CancelTransfer(id) => self
                .transfers()
                .and_then(|t| t.rows.iter().find(|r| &r.id == id))
                .and_then(|r| r.action),
            Hit::CreateGroup => self.onboarding().map(|o| o.create),
            Hit::OpenJoin => self
                .onboarding()
                .map(|o| o.join)
                .or_else(|| self.settings()?.join_group),
            Hit::RetryStartup => self.startup().and_then(|s| s.retry),
            Hit::QuitStartup => self.startup().and_then(|s| s.quit),
            Hit::ChangeDir => self.settings().map(|s| s.change_dir),
            Hit::CheckUpdate => self.settings().and_then(|s| s.header.action),
            Hit::SaveName => self.settings().map(|s| s.save),
            Hit::NameEdit => self.settings().map(|s| s.name_edit),
            Hit::PrivateEdit => self.modal.as_ref()?.private_ip.as_ref().map(|p| p.edit),
            Hit::PrivateSave => self.modal.as_ref()?.private_ip.as_ref().map(|p| p.save),
            Hit::PrivatePeer(id) => self
                .settings()?
                .peers
                .iter()
                .find(|p| &p.id == id)
                .map(|p| p.private_ip),
            Hit::RemovePeer(id) => self
                .settings()
                .and_then(|s| s.peers.iter().find(|p| &p.id == id))
                .map(|p| p.remove),
        }
    }

    pub fn focusables(&self, app: &App) -> Vec<Hit> {
        if let Some(modal) = &self.modal {
            if modal.private_ip.is_some() {
                return vec![Hit::PrivateEdit, Hit::PrivateSave, Hit::ModalClose];
            }
            let mut out = vec![Hit::TabInvite, Hit::TabJoin];
            if let Some(invite) = &modal.invite {
                if invite.ready && !invite.expired {
                    out.push(Hit::CopyInvite);
                }
                if invite.regen.is_some() {
                    out.push(Hit::RegenerateInvite);
                }
                out.push(Hit::ModalClose);
            }
            if let Some(_join) = &modal.join {
                out.push(Hit::JoinEdit);
                if app.join_ready() {
                    out.push(Hit::JoinSubmit);
                }
                out.push(Hit::JoinCancel);
            }
            if let Some(_remove) = &modal.remove {
                if !app.removing {
                    out.push(Hit::RemoveConfirm);
                }
                out.push(Hit::RemoveCancel);
            }
            return out;
        }

        let mut out = Vec::new();
        if self.nav_group.is_some() {
            out.push(Hit::NavGroup);
        }
        for peer in &self.peer_rows {
            out.push(Hit::Peer(peer.id.clone()));
        }
        if self.add_device.is_some() {
            out.push(Hit::AddDevice);
        }
        out.push(Hit::Settings);
        if self.transfer_bar.is_some() {
            out.push(Hit::TransferBar);
        }
        match &self.page {
            PageLayout::Startup(page) => {
                if page.retry.is_some() {
                    out.push(Hit::RetryStartup);
                }
                if page.quit.is_some() {
                    out.push(Hit::QuitStartup);
                }
            }
            PageLayout::Onboarding(page) => {
                let _ = page;
                out.push(Hit::CreateGroup);
                out.push(Hit::OpenJoin);
            }
            PageLayout::Direct(page) => {
                if !page.offline {
                    out.push(Hit::SelectFiles);
                    out.push(Hit::SendText);
                }
                out.extend(page.transfers.visible_actions());
            }
            PageLayout::Shared(page) => {
                if page.header.action.is_some() {
                    out.push(Hit::ShareFiles);
                }
                for file in &page.files {
                    if file.action.is_some() {
                        out.push(Hit::Download(file.peer.clone(), file.id.clone()));
                    }
                }
                out.push(Hit::DropZone);
            }
            PageLayout::Transfers(page) => out.extend(page.visible_actions()),
            PageLayout::Settings(page) => {
                if !app.update_checking {
                    out.push(Hit::CheckUpdate);
                }
                out.push(Hit::NameEdit);
                if app.name_dirty {
                    out.push(Hit::SaveName);
                }
                out.push(Hit::ChangeDir);
                if page.join_group.is_some() {
                    out.push(Hit::OpenJoin);
                }
                for peer in &page.peers {
                    out.push(Hit::PrivatePeer(peer.id.clone()));
                    out.push(Hit::RemovePeer(peer.id.clone()));
                }
            }
        }
        out
    }

    pub fn direct(&self) -> Option<&DirectLayout> {
        match &self.page {
            PageLayout::Direct(d) => Some(d),
            _ => None,
        }
    }

    pub fn shared(&self) -> Option<&SharedLayout> {
        match &self.page {
            PageLayout::Shared(s) => Some(s),
            _ => None,
        }
    }

    pub fn transfers(&self) -> Option<&TransfersLayout> {
        match &self.page {
            PageLayout::Transfers(t) => Some(t),
            PageLayout::Direct(d) => Some(&d.transfers),
            _ => None,
        }
    }

    pub fn settings(&self) -> Option<&SettingsLayout> {
        match &self.page {
            PageLayout::Settings(s) => Some(s),
            _ => None,
        }
    }

    pub fn onboarding(&self) -> Option<&OnboardingLayout> {
        match &self.page {
            PageLayout::Onboarding(o) => Some(o),
            _ => None,
        }
    }

    pub fn startup(&self) -> Option<&StartupLayout> {
        match &self.page {
            PageLayout::Startup(s) => Some(s),
            _ => None,
        }
    }
}

impl App {
    pub fn compute_layout(&self) -> Layout {
        let width = self.width_dip();
        let height = self.height_dip();
        let dpi = self.dpi;
        let collapsed = self.rail_collapsed;
        let rail_w = if collapsed {
            super::theme::RAIL_COLLAPSED
        } else if width < 1080.0 {
            super::theme::RAIL_EXPANDED_MIN
        } else {
            super::theme::RAIL_EXPANDED_MAX
        };
        let rail = Rect::new(0.0, 0.0, rail_w, height);
        let group_ready = self.startup_error.is_none() && self.snap_loaded && self.snap.group;
        let bar_h = if group_ready { TRANSFER_BAR_H } else { 0.0 };
        let content = Rect::new(
            rail_w + 1.0,
            0.0,
            (width - rail_w - 1.0).max(0.0),
            (height - bar_h).max(0.0),
        );
        let transfer_bar = group_ready.then(|| {
            Rect::new(
                rail_w + 1.0,
                height - TRANSFER_BAR_H,
                (width - rail_w - 1.0).max(0.0),
                TRANSFER_BAR_H,
            )
        });

        let brand_icon = if collapsed {
            Rect::new((rail_w - 32.0) * 0.5, 22.0, 32.0, 32.0)
        } else {
            Rect::new(24.0, 24.0, 28.0, 28.0)
        };
        let brand_text = Rect::new(60.0, 24.0, (rail_w - 100.0).max(0.0), 28.0);
        let rail_toggle = Rect::new(rail_w - 40.0, 24.0, 28.0, 28.0);

        let onboarding = self.ready() && !self.snap.group;
        let show_group_nav = group_ready;
        let nav_group = (show_group_nav || matches!(self.view, View::Settings)).then(|| {
            let y = if collapsed { 78.0 } else { 82.0 };
            Rect::new(12.0, y, rail_w - 24.0, 44.0)
        });
        let section_label = show_group_nav.then(|| {
            Rect::new(
                24.0,
                nav_group.map(|n| n.bottom()).unwrap_or(132.0) + 24.0,
                rail_w - 48.0,
                16.0,
            )
        });
        let peers_top = section_label.map(|r| r.bottom() + 8.0).unwrap_or(0.0);
        let settings_nav = Rect::new(12.0, height - 56.0, rail_w - 24.0, 40.0);
        let add_device =
            show_group_nav.then(|| Rect::new(12.0, height - 104.0, rail_w - 24.0, 40.0));
        let peers_area = if show_group_nav {
            Rect::new(
                12.0,
                peers_top,
                rail_w - 24.0,
                (height - 132.0 - peers_top).max(0.0),
            )
        } else {
            Rect::new(12.0, height, 0.0, 0.0)
        };

        let mut peer_rows = Vec::new();
        let mut max_scroll_peers = 0.0;
        if show_group_nav {
            let row_h = 52.0;
            let gap = 4.0;
            let mut y = peers_area.y - self.scroll_peers;
            for peer in &self.snap.peers {
                let rect = Rect::new(peers_area.x, y, peers_area.w, row_h);
                let icon_rect = if collapsed {
                    Rect::new(rect.x + (rect.w - 30.0) * 0.5, rect.y + 11.0, 30.0, 30.0)
                } else {
                    Rect::new(rect.x + 14.0, rect.y + 10.0, 32.0, 32.0)
                };
                peer_rows.push(PeerSlot {
                    id: peer.id.clone(),
                    rect,
                    icon: icon_rect,
                    name: Rect::new(rect.x + 58.0, rect.y + 8.0, (rect.w - 70.0).max(0.0), 20.0),
                    status: Rect::new(rect.x + 58.0, rect.y + 29.0, (rect.w - 70.0).max(0.0), 16.0),
                    status_dot: Point::new(rect.x + 61.0, rect.y + 37.0),
                });
                y += row_h + gap;
            }
            let total = self.snap.peers.len() as f32 * (row_h + gap);
            max_scroll_peers = (total - peers_area.h).max(0.0);
        }

        let page = if !self.ready() {
            self.startup_layout(content)
        } else if !self.snap_loaded {
            self.startup_layout(content)
        } else if onboarding && !matches!(self.view, View::Settings) {
            self.onboarding_layout(content)
        } else {
            match &self.view {
                View::Shared => self.shared_layout(content),
                View::Direct(peer) => {
                    if self.snap.peer(peer).is_some() {
                        self.direct_layout(content, peer)
                    } else {
                        self.shared_layout(content)
                    }
                }
                View::Transfers => PageLayout::Transfers(self.transfers_layout(content, None)),
                View::Settings => self.settings_layout(content),
            }
        };

        let (max_scroll_shared, max_scroll_transfers, max_scroll_settings) = match &page {
            PageLayout::Shared(page) => (page.list.h.max(0.0), 0.0, 0.0),
            PageLayout::Transfers(page) => (0.0, page.list.h.max(0.0), 0.0),
            PageLayout::Settings(page) => (0.0, 0.0, page.viewport.h.max(0.0)),
            _ => (0.0, 0.0, 0.0),
        };

        let (max_scroll_shared, max_scroll_transfers, max_scroll_settings) = self.scroll_bounds(
            &page,
            max_scroll_shared,
            max_scroll_transfers,
            max_scroll_settings,
        );

        Layout {
            dpi,
            width,
            height,
            rail,
            rail_collapsed: collapsed,
            content,
            brand_icon,
            brand_text,
            rail_toggle,
            nav_group,
            section_label,
            peers_area,
            peer_rows,
            add_device,
            settings_nav,
            transfer_bar,
            page,
            modal: self.modal_layout(),
            max_scroll_peers,
            max_scroll_shared,
            max_scroll_transfers,
            max_scroll_settings,
        }
    }

    fn scroll_bounds(
        &self,
        page: &PageLayout,
        _shared_view_h: f32,
        _transfers_view_h: f32,
        _settings_view_h: f32,
    ) -> (f32, f32, f32) {
        match page {
            PageLayout::Shared(p) => (self.shared_content_height(p), 0.0, 0.0),
            PageLayout::Transfers(p) => (0.0, self.transfers_content_height(p), 0.0),
            PageLayout::Direct(p) => (0.0, self.transfers_content_height(&p.transfers), 0.0),
            PageLayout::Settings(p) => (0.0, 0.0, self.settings_content_height(p)),
            _ => (0.0, 0.0, 0.0),
        }
    }

    fn header(&self, content: Rect, action: bool) -> Header {
        let x = content.x + CONTENT_PAD;
        let right = content.right() - CONTENT_PAD;
        Header {
            icon: Rect::new(x, 20.0, 56.0, 56.0),
            title: Rect::new(
                x + 72.0,
                17.0,
                (right - x - 72.0 - if action { 140.0 } else { 0.0 }).max(0.0),
                34.0,
            ),
            subtitle: Rect::new(
                x + 72.0,
                53.0,
                (right - x - 72.0 - if action { 140.0 } else { 0.0 }).max(0.0),
                20.0,
            ),
            action: action.then(|| Rect::new(right - 120.0, 28.0, 120.0, 40.0)),
        }
    }

    fn startup_layout(&self, content: Rect) -> PageLayout {
        let center = content.center();
        let failed = self.startup_error.is_some();
        let mut retry = None;
        let mut quit = None;
        if failed {
            retry = Some(Rect::new(center.x - 150.0, center.y + 56.0, 140.0, 44.0));
            quit = Some(Rect::new(center.x + 10.0, center.y + 56.0, 140.0, 44.0));
        }
        PageLayout::Startup(StartupLayout {
            spinner: Point::new(center.x, center.y - 36.0),
            radius: 14.0,
            title: Rect::new(content.x + 48.0, center.y + 2.0, content.w - 96.0, 30.0),
            subtitle: Rect::new(content.x + 48.0, center.y + 34.0, content.w - 96.0, 40.0),
            retry,
            quit,
        })
    }

    fn onboarding_layout(&self, content: Rect) -> PageLayout {
        let x = content.x + CONTENT_PAD + 8.0;
        let avail_h = content.h;
        let top = if avail_h < 620.0 { 64.0 } else { 104.0 };
        let icon = if avail_h < 620.0 { 76.0 } else { 96.0 };
        let left_icon = Rect::new(x, top, icon, icon);
        let right_icon = Rect::new(x + icon + 72.0, top, icon, icon);
        let arrow = Rect::new(
            left_icon.right() + 20.0,
            top + icon * 0.5 - 12.0,
            32.0,
            24.0,
        );
        let title_y = top + icon + 40.0;
        PageLayout::Onboarding(OnboardingLayout {
            left_icon,
            right_icon,
            arrow,
            title: Rect::new(
                x,
                title_y,
                (content.right() - x - CONTENT_PAD).max(0.0),
                44.0,
            ),
            subtitle: Rect::new(
                x,
                title_y + 50.0,
                (content.right() - x - CONTENT_PAD).max(0.0),
                26.0,
            ),
            create: Rect::new(x, title_y + 104.0, 180.0, 48.0),
            join: Rect::new(x + 194.0, title_y + 104.0, 150.0, 48.0),
            footnote: Rect::new(x, title_y + 174.0, 360.0, 20.0),
        })
    }

    fn direct_layout(&self, content: Rect, peer_id: &str) -> PageLayout {
        let x = content.x + CONTENT_PAD;
        let w = (content.w - CONTENT_PAD * 2.0).max(240.0);
        let drop = Rect::new(x, 104.0, w, 68.0);
        PageLayout::Direct(DirectLayout {
            drop,
            select: Rect::new(drop.right() - 16.0 - 128.0, drop.y + 14.0, 128.0, 40.0),
            send_text: Rect::new(
                drop.right() - 16.0 - 128.0 - 8.0 - 104.0,
                drop.y + 14.0,
                104.0,
                40.0,
            ),
            offline: self.snap.peer(peer_id).is_none_or(|peer| !peer.online),
            transfers: self.transfers_layout(content, Some(peer_id)),
        })
    }

    fn shared_layout(&self, content: Rect) -> PageLayout {
        let header = self.header(content, true);
        let x = content.x + CONTENT_PAD;
        let w = (content.w - CONTENT_PAD * 2.0).max(240.0);
        let bottom = content.bottom() - CONTENT_PAD;
        let drop_h = 88.0;
        let gap = 16.0;
        let list_top = 112.0;
        let list_h = (bottom - drop_h - gap - list_top).max(120.0);
        let list = Rect::new(x, list_top, w, list_h);
        let drop = Rect::new(x, (list.bottom() + gap).min(bottom - drop_h), w, drop_h);

        let row_h = 76.0;
        let row_gap = 10.0;
        let mut files = Vec::new();
        let mut y = list.y - self.scroll_shared;
        for file in &self.snap.files {
            let rect = Rect::new(list.x, y, list.w, row_h);
            let action_w = 104.0;
            let action_x = rect.right() - 16.0 - action_w;
            let downloadable = !file.mine && file.online;
            let state_label = if file.mine {
                Some(Rect::new(action_x, rect.y + 20.0, action_w, 36.0))
            } else if !file.online {
                Some(Rect::new(action_x - 104.0, rect.y + 20.0, 96.0, 36.0))
            } else if file.online {
                None
            } else {
                None
            };
            files.push(FileSlot {
                peer: file.peer.clone(),
                id: file.id.clone(),
                rect,
                icon: Rect::new(rect.x + 18.0, rect.y + 18.0, 40.0, 40.0),
                name: Rect::new(
                    rect.x + 74.0,
                    rect.y + 13.0,
                    (action_x - rect.x - 74.0 - 12.0).max(0.0),
                    22.0,
                ),
                meta: Rect::new(
                    rect.x + 74.0,
                    rect.y + 39.0,
                    (action_x - rect.x - 74.0 - 12.0).max(0.0),
                    20.0,
                ),
                action: downloadable.then(|| Rect::new(action_x, rect.y + 20.0, action_w, 36.0)),
                state_label,
                state_text: if file.mine {
                    "本机共享".into()
                } else if !file.online {
                    "来源离线".into()
                } else {
                    String::new()
                },
                downloadable,
                mine: file.mine,
            });
            y += row_h + row_gap;
        }

        let empty = if files.is_empty() { Some(list) } else { None };

        PageLayout::Shared(SharedLayout {
            header,
            list,
            files,
            drop,
            empty,
        })
    }

    fn transfers_layout(&self, content: Rect, peer_id: Option<&str>) -> TransfersLayout {
        let header = self.header(content, false);
        let x = content.x + CONTENT_PAD;
        let w = (content.w - CONTENT_PAD * 2.0).max(240.0);
        let list_top = if peer_id.is_some() { 224.0 } else { 148.0 };
        let list_h = (content.bottom() - CONTENT_PAD - list_top).max(120.0);
        let list = Rect::new(x, list_top, w, list_h);
        let row_h = TRANSFER_ROW_H;
        let gap = TRANSFER_ROW_GAP;
        let mut rows = Vec::new();
        let mut y = list.y - self.scroll_transfers;
        for transfer in self
            .snap
            .transfers
            .iter()
            .filter(|transfer| peer_id.is_none_or(|peer_id| transfer.peer == peer_id))
        {
            rows.push(transfer_slot(transfer, Rect::new(x, y, w, row_h)));
            y += row_h + gap;
        }
        let empty = if rows.is_empty() { Some(list) } else { None };
        TransfersLayout {
            header,
            table: Rect::new(x, list_top - 36.0, w, 32.0),
            list,
            rows,
            empty,
        }
    }

    fn settings_layout(&self, content: Rect) -> PageLayout {
        let header = self.header(content, true);
        let x = content.x + CONTENT_PAD;
        let w = (content.w - CONTENT_PAD * 2.0).max(240.0);
        let viewport = Rect::new(
            x,
            108.0,
            w,
            (content.bottom() - CONTENT_PAD - 108.0).max(120.0),
        );
        let scroll = self.scroll_settings;
        let name_section = Rect::new(x, 108.0 - scroll, w, 20.0);
        let name_card = Rect::new(x, name_section.bottom() + 12.0, w, 88.0);
        let name_label = Rect::new(name_card.x + 20.0, name_card.y + 32.0, 108.0, 22.0);
        let save_w = 88.0;
        let name_edit = Rect::new(
            name_card.x + 132.0,
            name_card.y + 22.0,
            (name_card.w - 132.0 - save_w - 32.0).max(120.0),
            44.0,
        );
        let save = Rect::new(
            name_card.right() - 20.0 - save_w,
            name_card.y + 24.0,
            save_w,
            40.0,
        );

        let dir_section = Rect::new(x, name_card.bottom() + 28.0, w, 20.0);
        let dir_card = Rect::new(x, dir_section.bottom() + 12.0, w, 112.0);
        let dir_label = Rect::new(dir_card.x + 20.0, dir_card.y + 22.0, 108.0, 22.0);
        let change_w = 112.0;
        let dir_value = Rect::new(
            dir_card.x + 132.0,
            dir_card.y + 16.0,
            (dir_card.w - 132.0 - change_w - 32.0).max(120.0),
            40.0,
        );
        let change_dir = Rect::new(
            dir_card.right() - 20.0 - change_w,
            dir_card.y + 18.0,
            change_w,
            40.0,
        );
        let dir_hint = Rect::new(
            dir_card.x + 132.0,
            dir_card.y + 66.0,
            dir_card.w - 152.0,
            18.0,
        );
        let recv_hint = Rect::new(
            dir_card.x + 132.0,
            dir_card.y + 86.0,
            dir_card.w - 152.0,
            18.0,
        );

        let mgmt_section = Rect::new(x, dir_card.bottom() + 28.0, w, 20.0);
        let peers_top = mgmt_section.bottom() + 12.0;
        let mut peers = Vec::new();
        let mut y = peers_top;
        for peer in &self.snap.peers {
            let rect = Rect::new(x, y, w, 64.0);
            peers.push(SettingsPeerSlot {
                id: peer.id.clone(),
                rect,
                icon: Rect::new(rect.x + 20.0, rect.y + 16.0, 32.0, 32.0),
                name: Rect::new(
                    rect.x + 64.0,
                    rect.y + 10.0,
                    (rect.w - 272.0).max(0.0),
                    22.0,
                ),
                status: Rect::new(
                    rect.x + 64.0,
                    rect.y + 33.0,
                    (rect.w - 272.0).max(0.0),
                    18.0,
                ),
                remove: Rect::new(rect.right() - 20.0 - 72.0, rect.y + 16.0, 72.0, 32.0),
                private_ip: Rect::new(rect.right() - 196.0, rect.y + 16.0, 94.0, 32.0),
            });
            y += 64.0;
        }
        let empty = peers.is_empty().then(|| Rect::new(x, peers_top, w, 80.0));
        let join_group =
            empty.map(|card| Rect::new(card.right() - 148.0, card.y + 22.0, 128.0, 36.0));
        let mgmt_card = Rect::new(
            x,
            peers_top,
            w,
            if peers.is_empty() {
                80.0
            } else {
                peers.len() as f32 * 64.0
            },
        );

        PageLayout::Settings(SettingsLayout {
            header,
            viewport,
            name_section,
            name_card,
            name_label,
            name_edit,
            save,
            dir_section,
            dir_card,
            dir_label,
            dir_value,
            change_dir,
            dir_hint,
            recv_hint,
            mgmt_section,
            mgmt_card,
            join_group,
            peers,
        })
    }

    fn modal_layout(&self) -> Option<ModalLayout> {
        let modal = self.modal?;
        let card_w = 620.0f32.min(self.width_dip() - 32.0).max(360.0);
        let (card_h, tab_join): (f32, bool) = match modal {
            Modal::AddDevice => {
                if self.add_tab == AddTab::Join {
                    (360.0, true)
                } else {
                    (556.0, false)
                }
            }
            Modal::Remove => (272.0, false),
            Modal::PrivateIp => (232.0, false),
        };
        let card_h = card_h.min(self.height_dip() - 24.0);
        let card = Rect::new(
            (self.width_dip() - card_w) * 0.5,
            (self.height_dip() - card_h) * 0.5,
            card_w,
            card_h,
        );
        let close = Rect::new(card.right() - 48.0, card.y + 18.0, 32.0, 32.0);
        let seg_w = (card.w - 56.0) * 0.5;
        let seg_invite = Rect::new(card.x + 28.0, card.y + 72.0, seg_w, 46.0);
        let seg_join = Rect::new(seg_invite.right(), card.y + 72.0, seg_w, 46.0);
        // 移除确认没有分段标签，清空命中区域，避免点击落在隐藏的标签上。
        let (seg_invite, seg_join) = if modal != Modal::AddDevice {
            (Rect::new(0.0, 0.0, 0.0, 0.0), Rect::new(0.0, 0.0, 0.0, 0.0))
        } else {
            (seg_invite, seg_join)
        };

        let mut invite = None;
        let mut join = None;
        let mut remove = None;
        let mut private_ip = None;
        match modal {
            Modal::AddDevice if !tab_join => {
                let ready = self
                    .invite
                    .as_ref()
                    .is_some_and(|i| matches!(i.status, InviteStatus::Ready));
                let expired = self.invite_expired();
                let loading = self
                    .invite
                    .as_ref()
                    .is_some_and(|i| matches!(i.status, InviteStatus::Loading))
                    || self.invite.is_none();
                let failed = self
                    .invite
                    .as_ref()
                    .is_some_and(|i| matches!(i.status, InviteStatus::Error(_)));
                let qr = Rect::new(card.center().x - 88.0, card.y + 166.0, 176.0, 176.0);
                let copy = Rect::new(card.x + 28.0, card.y + 464.0, 190.0, 44.0);
                invite = Some(InviteLayout {
                    heading: Rect::new(card.x + 40.0, card.y + 134.0, card.w - 80.0, 24.0),
                    qr,
                    caption: Rect::new(card.x + 40.0, card.y + 350.0, card.w - 80.0, 18.0),
                    code_label: Rect::new(card.x + 28.0, card.y + 376.0, card.w - 56.0, 18.0),
                    code: Rect::new(card.x + 28.0, card.y + 398.0, card.w - 56.0, 46.0),
                    copy,
                    regen: if expired || failed {
                        Some(copy)
                    } else if ready {
                        Some(Rect::new(card.x + 230.0, card.y + 464.0, 170.0, 44.0))
                    } else {
                        None
                    },
                    message: (loading || failed)
                        .then(|| Rect::new(card.x + 48.0, card.y + 238.0, card.w - 96.0, 40.0)),
                    footer: Rect::new(card.x + 28.0, card.y + 522.0, card.w - 56.0, 18.0),
                    ready,
                    expired,
                    loading,
                    failed,
                });
            }
            Modal::AddDevice => {
                let edit = Rect::new(card.x + 28.0, card.y + 190.0, card.w - 56.0, 48.0);
                join = Some(JoinLayout {
                    heading: Rect::new(card.x + 28.0, card.y + 132.0, card.w - 56.0, 28.0),
                    label: Rect::new(card.x + 28.0, card.y + 166.0, card.w - 56.0, 18.0),
                    edit,
                    hint: Rect::new(card.x + 40.0, card.y + 250.0, card.w - 80.0, 18.0),
                    error: self
                        .join_error
                        .as_ref()
                        .map(|_| Rect::new(card.x + 40.0, card.y + 272.0, card.w - 80.0, 20.0)),
                    submit: Rect::new(card.right() - 28.0 - 150.0, card.y + 300.0, 150.0, 44.0),
                    cancel: Rect::new(
                        card.right() - 28.0 - 150.0 - 12.0 - 100.0,
                        card.y + 300.0,
                        100.0,
                        44.0,
                    ),
                });
            }
            Modal::PrivateIp => {
                private_ip = Some(PrivateLayout {
                    description: Rect::new(card.x + 28.0, card.y + 70.0, card.w - 56.0, 40.0),
                    edit: Rect::new(card.x + 28.0, card.y + 116.0, card.w - 56.0, 42.0),
                    save: Rect::new(card.right() - 132.0, card.y + 174.0, 104.0, 40.0),
                });
            }
            Modal::Remove => {
                remove = Some(RemoveLayout {
                    body: Rect::new(card.x + 28.0, card.y + 84.0, card.w - 56.0, 96.0),
                    confirm: Rect::new(card.right() - 28.0 - 140.0, card.y + 204.0, 140.0, 44.0),
                    cancel: Rect::new(
                        card.right() - 28.0 - 140.0 - 12.0 - 92.0,
                        card.y + 204.0,
                        92.0,
                        44.0,
                    ),
                });
            }
        }

        Some(ModalLayout {
            card,
            close,
            seg_invite,
            seg_join,
            invite,
            join,
            remove,
            private_ip,
        })
    }

    fn shared_content_height(&self, page: &SharedLayout) -> f32 {
        let total = self.snap.files.len() as f32 * 86.0;
        (total - page.list.h).max(0.0)
    }

    fn transfers_content_height(&self, page: &TransfersLayout) -> f32 {
        let total = page.rows.len() as f32 * (TRANSFER_ROW_H + TRANSFER_ROW_GAP) - TRANSFER_ROW_GAP;
        (total - page.list.h).max(0.0)
    }

    fn settings_content_height(&self, page: &SettingsLayout) -> f32 {
        (page.mgmt_card.bottom() + 24.0 - 108.0 - page.viewport.h).max(0.0)
    }
}

const TRANSFER_ROW_H: f32 = 104.0;
const TRANSFER_ROW_GAP: f32 = 10.0;

fn transfer_slot(transfer: &Transfer, rect: Rect) -> TransferSlot {
    let action_w = 104.0;
    let action_x = rect.right() - 16.0 - action_w;
    let state_x = action_x - 12.0 - 220.0;
    let kind = if transfer.is_waiting() {
        TransferSlotKind::Waiting
    } else if transfer.is_saved() {
        TransferSlotKind::Saved
    } else if transfer.is_failed() {
        TransferSlotKind::Failed
    } else if transfer.state == "cancelled" {
        TransferSlotKind::Cancelled
    } else {
        TransferSlotKind::Active
    };
    let action = match kind {
        TransferSlotKind::Active | TransferSlotKind::Waiting => {
            Some(Rect::new(action_x, rect.y + 24.0, action_w, 36.0))
        }
        TransferSlotKind::Saved if transfer.text.is_some() || transfer.saved_folder().is_some() => {
            Some(Rect::new(action_x, rect.y + 24.0, action_w, 36.0))
        }
        TransferSlotKind::Failed if transfer.can_clean_partial => {
            Some(Rect::new(action_x, rect.y + 24.0, action_w, 36.0))
        }
        _ => None,
    };
    let show_progress = matches!(kind, TransferSlotKind::Active | TransferSlotKind::Waiting);
    let progress = show_progress.then(|| Rect::new(state_x, rect.y + 56.0, 160.0, 4.0));
    let percent = show_progress.then(|| Rect::new(state_x + 168.0, rect.y + 48.0, 44.0, 18.0));
    TransferSlot {
        id: transfer.id.clone(),
        rect,
        icon: Rect::new(rect.x + 16.0, rect.y + 22.0, 40.0, 40.0),
        name: Rect::new(
            rect.x + 72.0,
            rect.y + 15.0,
            (state_x - rect.x - 72.0 - 12.0).max(0.0),
            22.0,
        ),
        meta: Rect::new(
            rect.x + 72.0,
            rect.y + 41.0,
            (state_x - rect.x - 72.0 - 12.0).max(0.0),
            20.0,
        ),
        time: Rect::new(rect.x + 72.0, rect.y + 61.0, action_x - rect.x - 84.0, 18.0),
        folder: transfer
            .saved_folder()
            .map(|_| Rect::new(rect.x + 72.0, rect.y + 79.0, action_x - rect.x - 84.0, 18.0)),
        state: Rect::new(state_x, rect.y + 12.0, 220.0, 22.0),
        progress,
        percent,
        action,
        kind,
    }
}
