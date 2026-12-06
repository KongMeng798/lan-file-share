//! 所有页面、模态、焦点环和提示的绘制。
//!
//! 先画到内存 DIB，再整块 BitBlt 到窗口，避免闪烁；模态遮罩直接调暗像素。

use std::ffi::c_void;
use std::ptr::null_mut;

use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HBITMAP, HDC, HGDIOBJ, IntersectClipRect,
    ReleaseDC, RestoreDC, SRCCOPY, SaveDC, SelectObject,
};

use super::app::{AddTab, App, Modal, ToastKind, View};
use super::dragdrop::DropMode;
use super::gdiplus::{
    Painter, TEXT_CENTER, TEXT_ELLIPSIS, TEXT_LEFT, TEXT_RIGHT, TEXT_WRAP, TEXT_WRAP_CENTER,
};
use super::icons::{self, Icon};
use super::layout::{
    DirectLayout, FileSlot, Header, JoinLayout, ModalLayout, OnboardingLayout, PageLayout,
    RemoveLayout, SettingsLayout, SharedLayout, StartupLayout, TransferSlot, TransferSlotKind,
    TransfersLayout,
};
use super::model::{FileKind, Transfer, format_size};
use super::theme::{
    BUTTON_DISABLED, BUTTON_HOVER, BUTTON_PRESSED, CANVAS, CARD_BORDER, CODE_BG, DASH, DASH_ACTIVE,
    ERROR, ERROR_BG, HOVER_CARD, HOVER_RAIL, HOVER_SUBTLE, INK, INK_DISABLED, INK_MUTED, LINE,
    OFFLINE_DOT, ONLINE, Point, RAIL, Rect, SECONDARY_HOVER, SECONDARY_PRESSED, SELECTED, SUBTLE,
    SURFACE, TRACK, WAITING,
};
use super::win32;

pub struct BackBuffer {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    pub width: i32,
    pub height: i32,
}

impl BackBuffer {
    fn new(hwnd: windows_sys::Win32::Foundation::HWND, width: i32, height: i32) -> Option<Self> {
        if width <= 0 || height <= 0 {
            return None;
        }
        unsafe {
            let screen = GetDC(hwnd);
            if screen.is_null() {
                return None;
            }
            let dc = CreateCompatibleDC(screen);
            ReleaseDC(hwnd, screen);
            if dc.is_null() {
                return None;
            }
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            };
            let mut bits: *mut c_void = null_mut();
            let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bmp.is_null() || bits.is_null() {
                if !bmp.is_null() {
                    DeleteObject(bmp);
                }
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bmp);
            Some(Self {
                dc,
                bmp,
                old,
                bits: bits as *mut u8,
                width,
                height,
            })
        }
    }
}

impl Drop for BackBuffer {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }
}

pub fn paint(app: &mut App, target: HDC) {
    let (pixel_w, pixel_h) = win32::client_size(app.hwnd);
    if pixel_w <= 0 || pixel_h <= 0 {
        return;
    }
    let need_new = app
        .backbuffer
        .as_ref()
        .map(|buffer| buffer.width != pixel_w || buffer.height != pixel_h)
        .unwrap_or(true);
    if need_new {
        app.backbuffer = BackBuffer::new(app.hwnd, pixel_w, pixel_h);
    }
    let Some(buffer) = app.backbuffer.as_ref() else {
        return;
    };
    let dc = buffer.dc;
    let bits = buffer.bits;
    let dpi = app.dpi;
    let Some(painter) = Painter::new(dc, dpi) else {
        return;
    };
    let width = app.width_dip();
    let height = app.height_dip();
    painter.fill_rect(Rect::new(0.0, 0.0, width, height), CANVAS);
    paint_rail(app, &painter);
    paint_page(app, &painter);
    paint_transfer_bar(app, &painter);
    if app.modal.is_some() {
        painter.flush();
        unsafe {
            dim_pixels(bits, pixel_w, pixel_h, 0.52);
        }
        paint_modal(app, &painter);
    }
    if app.dragging {
        paint_drop_overlay(app, &painter);
    }
    paint_toast(app, &painter);
    paint_focus(app, &painter);
    painter.flush();
    unsafe {
        BitBlt(target, 0, 0, pixel_w, pixel_h, dc, 0, 0, SRCCOPY);
    }
}

unsafe fn dim_pixels(bits: *mut u8, width: i32, height: i32, factor: f32) {
    if bits.is_null() {
        return;
    }
    let len = width as usize * height as usize * 4;
    let pixels = std::slice::from_raw_parts_mut(bits, len);
    let scale = (factor * 256.0) as u32;
    for pixel in pixels.chunks_exact_mut(4) {
        pixel[0] = ((pixel[0] as u32 * scale) >> 8) as u8;
        pixel[1] = ((pixel[1] as u32 * scale) >> 8) as u8;
        pixel[2] = ((pixel[2] as u32 * scale) >> 8) as u8;
        pixel[3] = 255;
    }
}

fn paint_rail(app: &App, p: &Painter) {
    let Some(fonts) = &app.fonts else {
        return;
    };
    let layout = &app.layout;
    p.fill_rect(layout.rail, RAIL);
    p.fill_rect(
        Rect::new(layout.rail.right() - 1.0, 0.0, 1.0, layout.rail.h),
        LINE,
    );
    let collapsed = layout.rail_collapsed;

    let brand_icon = layout.brand_icon;
    icons::draw(p, Icon::Link, brand_icon, INK, 1.7);

    if !collapsed {
        p.text(
            fonts.brand,
            layout.brand_text,
            "Lan File Share",
            INK,
            TEXT_LEFT,
        );
    }

    let toggle_hover = app.hover == Some(super::layout::Hit::ToggleRail);
    if toggle_hover {
        p.fill_round_rect(layout.rail_toggle, 7.0, HOVER_SUBTLE);
    }
    draw_panel_glyph(p, layout.rail_toggle.center(), collapsed);

    if let Some(nav) = layout.nav_group {
        let selected = matches!(app.view, View::Shared)
            && !matches!(app.view, View::Direct(_))
            && app.snap.group;
        paint_row_background(
            p,
            nav,
            10.0,
            selected,
            app.hover == Some(super::layout::Hit::NavGroup),
        );
        let icon_rect = if collapsed {
            Rect::new(nav.center().x - 11.0, nav.center().y - 11.0, 22.0, 22.0)
        } else {
            Rect::new(nav.x + 14.0, nav.y + 11.0, 22.0, 22.0)
        };
        icons::draw(p, Icon::Folder, icon_rect, INK, 1.5);
        if !collapsed {
            let text_rect = Rect::new(nav.x + 46.0, nav.y + 10.0, nav.w - 58.0, 24.0);
            let label = if app.snap.group {
                "组内共享"
            } else {
                "开始使用"
            };
            p.text(fonts.body_s, text_rect, label, INK, TEXT_LEFT);
        }
    }

    if let Some(label) = layout.section_label {
        if !collapsed {
            p.text(fonts.small_s, label, "设备", INK_MUTED, TEXT_LEFT);
        } else {
            p.fill_rect(
                Rect::new(
                    label.x + 10.0,
                    label.y + 7.0,
                    (label.w - 20.0).max(0.0),
                    1.0,
                ),
                LINE,
            );
        }
    }

    for peer_slot in &layout.peer_rows {
        let Some(peer) = app.snap.peer(&peer_slot.id) else {
            continue;
        };
        let selected = matches!(&app.view, View::Direct(id) if id == &peer_slot.id);
        let hovered = app.hover == Some(super::layout::Hit::Peer(peer_slot.id.clone()));
        paint_row_background(p, peer_slot.rect, 10.0, selected, hovered);
        icons::draw(p, icons::device_icon(peer.kind), peer_slot.icon, INK, 1.6);
        if collapsed {
            continue;
        }
        p.text(fonts.body_s, peer_slot.name, &peer.name, INK, TEXT_ELLIPSIS);
        let online = peer.online;
        let dot_color = if online { ONLINE } else { OFFLINE_DOT };
        p.fill_circle(peer_slot.status_dot, 3.2, dot_color);
        let status_text = if online { "在线" } else { "离线" };
        let status_rect = Rect::new(
            peer_slot.status_dot.x + 8.0,
            peer_slot.status.y,
            (peer_slot.status.w - 8.0).max(0.0),
            16.0,
        );
        p.text(
            fonts.small_s,
            status_rect,
            status_text,
            if online { ONLINE } else { INK_MUTED },
            TEXT_LEFT,
        );
    }

    if app.snap.group && app.snap.peers.is_empty() && !collapsed {
        let hint = Rect::new(
            layout.peers_area.x + 12.0,
            layout.peers_area.y + 8.0,
            (layout.peers_area.w - 24.0).max(0.0),
            40.0,
        );
        p.text(fonts.small, hint, "还没有其他设备", INK_MUTED, TEXT_WRAP);
    }

    if let Some(add) = layout.add_device {
        let hovered = app.hover == Some(super::layout::Hit::AddDevice);
        if hovered {
            p.fill_round_rect(add, 10.0, HOVER_RAIL);
        }
        let icon_rect = if collapsed {
            Rect::new(add.center().x - 10.0, add.center().y - 10.0, 20.0, 20.0)
        } else {
            Rect::new(add.x + 16.0, add.y + 10.0, 20.0, 20.0)
        };
        icons::draw(p, Icon::Plus, icon_rect, INK_MUTED, 1.6);
        if !collapsed {
            p.text(
                fonts.body_s,
                Rect::new(add.x + 46.0, add.y + 8.0, add.w - 58.0, 24.0),
                "添加设备",
                INK_MUTED,
                TEXT_LEFT,
            );
        }
    }

    let settings = layout.settings_nav;
    let hovered = app.hover == Some(super::layout::Hit::Settings);
    paint_row_background(
        p,
        settings,
        10.0,
        matches!(app.view, View::Settings),
        hovered,
    );
    let icon_rect = if collapsed {
        Rect::new(
            settings.center().x - 11.0,
            settings.center().y - 11.0,
            22.0,
            22.0,
        )
    } else {
        Rect::new(settings.x + 14.0, settings.y + 9.0, 22.0, 22.0)
    };
    icons::draw(p, Icon::Gear, icon_rect, INK, 1.5);
    if !collapsed {
        p.text(
            fonts.body_s,
            Rect::new(settings.x + 46.0, settings.y + 8.0, settings.w - 58.0, 24.0),
            "设置",
            INK,
            TEXT_LEFT,
        );
    }
}

fn paint_row_background(p: &Painter, rect: Rect, radius: f32, selected: bool, hovered: bool) {
    if selected {
        p.fill_round_rect(rect, radius, SELECTED);
    } else if hovered {
        p.fill_round_rect(rect, radius, HOVER_RAIL);
    }
}

fn draw_panel_glyph(p: &Painter, center: Point, collapsed: bool) {
    let rect = Rect::new(center.x - 8.0, center.y - 7.0, 16.0, 14.0);
    p.fill_round_rect(
        Rect::new(rect.x + 1.0, rect.y + 1.0, 4.5, rect.h - 2.0),
        2.0,
        SUBTLE,
    );
    p.stroke_round_rect(rect, 2.5, 1.3, INK_MUTED);
    if collapsed {
        let a = Point::new(center.x + 2.0, center.y - 3.5);
        let b = Point::new(center.x + 5.0, center.y);
        let c = Point::new(center.x + 2.0, center.y + 3.5);
        p.line(a, b, 1.3, INK_MUTED);
        p.line(b, c, 1.3, INK_MUTED);
    }
}

fn paint_page(app: &App, p: &Painter) {
    match &app.layout.page {
        PageLayout::Startup(page) => paint_startup(app, p, page),
        PageLayout::Onboarding(page) => paint_onboarding(app, p, page),
        PageLayout::Direct(page) => paint_direct(app, p, page),
        PageLayout::Shared(page) => paint_shared(app, p, page),
        PageLayout::Transfers(page) => paint_transfers(app, p, page),
        PageLayout::Settings(page) => paint_settings(app, p, page),
    }
}

fn paint_header(app: &App, p: &Painter, header: &Header, icon: Icon, title: &str, subtitle: &str) {
    let Some(fonts) = &app.fonts else {
        return;
    };
    icons::draw(p, icon, header.icon, INK, 1.6);
    p.text(fonts.title, header.title, title, INK, TEXT_ELLIPSIS);
    p.text(
        fonts.small,
        header.subtitle,
        subtitle,
        INK_MUTED,
        TEXT_ELLIPSIS,
    );
}

fn paint_startup(app: &App, p: &Painter, page: &StartupLayout) {
    let Some(fonts) = &app.fonts else {
        return;
    };
    let failed = app.startup_error.is_some();
    if failed {
        let icon = Rect::new(page.spinner.x - 22.0, page.spinner.y - 22.0, 44.0, 44.0);
        icons::draw(p, Icon::Alert, icon, ERROR, 1.8);
        p.text(
            fonts.title,
            page.title,
            "无法启动传输核心",
            INK,
            TEXT_CENTER,
        );
        let message = app.startup_error.as_deref().unwrap_or("未知错误");
        p.text(
            fonts.small,
            page.subtitle,
            message,
            INK_MUTED,
            TEXT_WRAP_CENTER,
        );
        if let Some(retry) = page.retry {
            draw_button(
                app,
                p,
                retry,
                "重试",
                true,
                true,
                app.hover == Some(super::layout::Hit::RetryStartup),
                app.pressed == Some(super::layout::Hit::RetryStartup),
            );
        }
        if let Some(quit) = page.quit {
            draw_button(
                app,
                p,
                quit,
                "退出",
                false,
                true,
                app.hover == Some(super::layout::Hit::QuitStartup),
                app.pressed == Some(super::layout::Hit::QuitStartup),
            );
        }
    } else {
        p.stroke_circle(page.spinner, page.radius, 3.0, LINE);
        p.stroke_arc(page.spinner, page.radius, app.spinner, 92.0, 3.0, INK);
        p.text(
            fonts.title,
            page.title,
            "正在启动 Lan File Share",
            INK,
            TEXT_CENTER,
        );
        p.text(
            fonts.small,
            page.subtitle,
            "正在准备接收目录和局域网发现…",
            INK_MUTED,
            TEXT_CENTER,
        );
    }
}

fn paint_onboarding(app: &App, p: &Painter, page: &OnboardingLayout) {
    let Some(fonts) = &app.fonts else {
        return;
    };
    icons::draw(p, Icon::Laptop, page.left_icon, INK, 1.35);
    icons::draw(p, Icon::Phone, page.right_icon, INK, 1.35);
    icons::draw(p, Icon::Transfer, page.arrow, INK_MUTED, 1.3);

    p.text(fonts.hero, page.title, "连接另一台设备", INK, TEXT_LEFT);
    p.text(
        fonts.body,
        page.subtitle,
        "两台设备连上同一个 Wi-Fi，打开 Lan File Share。",
        INK_MUTED,
        TEXT_ELLIPSIS,
    );

    let create_label = if app.creating {
        "正在创建…"
    } else {
        "显示配对码"
    };
    draw_button(
        app,
        p,
        page.create,
        create_label,
        true,
        !app.creating,
        app.hover == Some(super::layout::Hit::CreateGroup),
        app.pressed == Some(super::layout::Hit::CreateGroup),
    );
    draw_button(
        app,
        p,
        page.join,
        "输入配对码加入",
        false,
        true,
        app.hover == Some(super::layout::Hit::OpenJoin),
        app.pressed == Some(super::layout::Hit::OpenJoin),
    );
    p.text(
        fonts.tiny,
        page.footnote,
        "在另一台设备输入 6 位配对码，或用手机扫码。",
        INK_MUTED,
        TEXT_LEFT,
    );
}

fn paint_direct(app: &App, p: &Painter, page: &DirectLayout) {
    let Some(fonts) = &app.fonts else {
        return;
    };
    let Some(peer) = app.selected_peer_online() else {
        paint_header(
            app,
            p,
            &page.transfers.header,
            Icon::Generic,
            "设备",
            "设备已不可用",
        );
        return;
    };
    let subtitle = if peer.online {
        format!("{} · 在线，可直接发送", platform_label(peer.platform))
    } else {
        format!("{} · 离线", platform_label(peer.platform))
    };
    paint_header(
        app,
        p,
        &page.transfers.header,
        icons::device_icon(peer.kind),
        &peer.name,
        &subtitle,
    );

    let hovered = app.hover == Some(super::layout::Hit::DropZone)
        || app.hover == Some(super::layout::Hit::SelectFiles);
    let hot = hovered && !page.offline;
    p.fill_round_rect(page.drop, 12.0, if hot { HOVER_CARD } else { SURFACE });
    p.stroke_round_rect_dashed(page.drop, 12.0, 1.4, if hot { DASH_ACTIVE } else { DASH });
    icons::draw(
        p,
        if page.offline {
            Icon::Clock
        } else {
            Icon::FolderPlus
        },
        Rect::new(page.drop.x + 18.0, page.drop.center().y - 14.0, 28.0, 28.0),
        if page.offline { INK_MUTED } else { INK },
        1.55,
    );
    p.text(
        fonts.file,
        Rect::new(
            page.drop.x + 58.0,
            page.drop.y,
            (page.send_text.x - page.drop.x - 70.0).max(0.0),
            page.drop.h,
        ),
        if page.offline {
            "设备上线后可发起传输"
        } else {
            "拖放文件到这里"
        },
        if page.offline { INK_MUTED } else { INK },
        TEXT_ELLIPSIS,
    );
    draw_button(
        app,
        p,
        page.select,
        "选择文件",
        true,
        !page.offline,
        app.hover == Some(super::layout::Hit::SelectFiles),
        app.pressed == Some(super::layout::Hit::SelectFiles),
    );
    draw_button(
        app,
        p,
        page.send_text,
        "发送文本",
        false,
        !page.offline,
        app.hover == Some(super::layout::Hit::SendText),
        app.pressed == Some(super::layout::Hit::SendText),
    );
    paint_transfer_list(app, p, &page.transfers, "与此设备的记录");
}

fn paint_shared(app: &App, p: &Painter, page: &SharedLayout) {
    let Some(fonts) = &app.fonts else {
        return;
    };
    let subtitle = if app.snap.files.is_empty() {
        "把文件拖进来，组内设备都能看到".to_string()
    } else {
        format!("{} 个文件 · 组内设备可按需下载", app.snap.files.len())
    };
    paint_header(app, p, &page.header, Icon::Folder, "组内共享", &subtitle);
    if let Some(action) = page.header.action {
        let hovered = app.hover == Some(super::layout::Hit::ShareFiles);
        let pressed = app.pressed == Some(super::layout::Hit::ShareFiles);
        draw_button(app, p, action, "", true, true, hovered, pressed);
        let icon_rect = Rect::new(action.x + 16.0, action.center().y - 9.0, 18.0, 18.0);
        icons::draw(p, Icon::Plus, icon_rect, SURFACE, 1.5);
        p.text(
            fonts.button,
            Rect::new(action.x + 38.0, action.y, action.w - 46.0, action.h),
            "共享文件",
            SURFACE,
            TEXT_CENTER,
        );
    }

    let clipped = ClipGuard::new(p, &app.layout, page.list);
    for file in &page.files {
        paint_file_slot(app, p, page, file);
    }
    drop(clipped);
    draw_scroll_hint(
        p,
        page.list,
        app.scroll_shared,
        app.layout.max_scroll_shared,
    );

    if let Some(empty) = page.empty {
        paint_empty(
            app,
            p,
            empty,
            Icon::FilePlus,
            "还没有共享文件",
            "把文件拖进来，或点击右上角「共享文件」",
        );
    }

    let hovered = app.hover == Some(super::layout::Hit::DropZone);
    p.fill_round_rect(page.drop, 14.0, if hovered { HOVER_CARD } else { SURFACE });
    p.stroke_round_rect_dashed(
        page.drop,
        14.0,
        1.3,
        if hovered { DASH_ACTIVE } else { DASH },
    );
    let icon_rect = Rect::new(page.drop.x + 24.0, page.drop.center().y - 15.0, 30.0, 30.0);
    icons::draw(p, Icon::FolderPlus, icon_rect, INK_MUTED, 1.5);
    p.text(
        fonts.body_s,
        Rect::new(
            page.drop.x + 68.0,
            page.drop.y + 20.0,
            page.drop.w - 92.0,
            24.0,
        ),
        "拖放文件到这里，共享给组内设备",
        INK,
        TEXT_LEFT,
    );
    p.text(
        fonts.small,
        Rect::new(
            page.drop.x + 68.0,
            page.drop.y + 46.0,
            page.drop.w - 92.0,
            20.0,
        ),
        "也可以点击「共享文件」选择多个文件",
        INK_MUTED,
        TEXT_LEFT,
    );
}

fn paint_file_slot(app: &App, p: &Painter, page: &SharedLayout, file: &FileSlot) {
    let Some(fonts) = &app.fonts else {
        return;
    };
    if file.rect.bottom() < page.list.y || file.rect.y > page.list.bottom() {
        return;
    }
    let hovered = app.hover
        == Some(super::layout::Hit::Download(
            file.peer.clone(),
            file.id.clone(),
        ));
    p.fill_round_rect(file.rect, 12.0, if hovered { HOVER_CARD } else { SURFACE });
    p.stroke_round_rect(file.rect, 12.0, 1.0, CARD_BORDER);

    let shared = app
        .snap
        .files
        .iter()
        .find(|f| f.peer == file.peer && f.id == file.id);
    let Some(shared) = shared else {
        return;
    };
    icons::file_icon(p, FileKind::from_name(&shared.name), file.icon);
    p.text(fonts.file, file.name, &shared.name, INK, TEXT_ELLIPSIS);
    p.text(
        fonts.small,
        file.meta,
        &format!("{} · 来自 {}", format_size(shared.size), shared.source),
        INK_MUTED,
        TEXT_ELLIPSIS,
    );

    if file.mine {
        if let Some(label) = file.state_label {
            p.fill_round_rect(label, 8.0, SUBTLE);
            p.text(fonts.small_s, label, "本机共享", INK_MUTED, TEXT_CENTER);
        }
    } else if !file.downloadable {
        if let Some(label) = file.state_label {
            let dot = Point::new(label.x + 8.0, label.center().y);
            p.fill_circle(dot, 3.0, OFFLINE_DOT);
            p.text(
                fonts.small_s,
                Rect::new(label.x + 16.0, label.y, label.w - 16.0, label.h),
                &file.state_text,
                INK_MUTED,
                TEXT_LEFT,
            );
        }
    } else if let Some(action) = file.action {
        let pressed = app.pressed
            == Some(super::layout::Hit::Download(
                file.peer.clone(),
                file.id.clone(),
            ));
        draw_button(app, p, action, "下载", false, true, hovered, pressed);
    }
}

fn paint_transfers(app: &App, p: &Painter, page: &TransfersLayout) {
    let active = app.snap.active_transfers();
    let subtitle = if app.snap.transfers.is_empty() {
        "发送、接收和下载记录会显示在这里".to_string()
    } else if active > 0 {
        format!(
            "{active} 个传输进行中 · 共 {} 条记录",
            app.snap.transfers.len()
        )
    } else {
        format!("共 {} 条记录 · 暂无进行中的传输", app.snap.transfers.len())
    };
    paint_header(app, p, &page.header, Icon::Transfer, "传输", &subtitle);
    paint_transfer_list(app, p, page, "内容");
}

fn paint_transfer_list(app: &App, p: &Painter, page: &TransfersLayout, label: &str) {
    let Some(fonts) = &app.fonts else {
        return;
    };
    let table = page.table;
    let action_x = table.right() - 16.0 - 104.0;
    let state_x = action_x - 12.0 - 220.0;
    p.text(
        fonts.small_s,
        Rect::new(table.x, table.y, 180.0, table.h),
        label,
        INK_MUTED,
        TEXT_LEFT,
    );
    p.text(
        fonts.small_s,
        Rect::new(state_x, table.y, 220.0, table.h),
        "状态",
        INK_MUTED,
        TEXT_LEFT,
    );
    p.text(
        fonts.small_s,
        Rect::new(action_x, table.y, 104.0, table.h),
        "操作",
        INK_MUTED,
        TEXT_RIGHT,
    );

    let clipped = ClipGuard::new(p, &app.layout, page.list);
    for row in &page.rows {
        paint_transfer_row(app, p, page, row);
    }
    drop(clipped);
    draw_scroll_hint(
        p,
        page.list,
        app.scroll_transfers,
        app.layout.max_scroll_transfers,
    );

    if let Some(empty) = page.empty {
        paint_empty(
            app,
            p,
            empty,
            Icon::Transfer,
            "暂无传输",
            "收发文件或文本后，记录会显示在这里",
        );
    }
}

fn paint_transfer_row(app: &App, p: &Painter, page: &TransfersLayout, row: &TransferSlot) {
    let Some(fonts) = &app.fonts else {
        return;
    };
    if row.rect.bottom() < page.list.y || row.rect.y > page.list.bottom() {
        return;
    }
    let Some(transfer) = app.snap.transfers.iter().find(|t| t.id == row.id) else {
        return;
    };
    let action_hit = row.action_hit();
    let hovered_action = action_hit.is_some() && app.hover == action_hit;
    p.fill_round_rect(
        row.rect,
        12.0,
        if hovered_action { HOVER_CARD } else { SURFACE },
    );
    p.stroke_round_rect(row.rect, 12.0, 1.0, CARD_BORDER);
    icons::file_icon(p, FileKind::from_name(&transfer.name), row.icon);
    let label = transfer
        .text
        .as_deref()
        .and_then(|text| text.lines().map(str::trim).find(|line| !line.is_empty()))
        .unwrap_or(&transfer.name);
    p.text(fonts.file, row.name, label, INK, TEXT_ELLIPSIS);
    p.text(
        fonts.small,
        row.meta,
        &format!(
            "{} · {}",
            transfer.direction_label(),
            if transfer.text.is_some() {
                "文本信息".into()
            } else {
                transfer.progress_text()
            }
        ),
        INK_MUTED,
        TEXT_ELLIPSIS,
    );
    if let Some(time) = &transfer.started_at {
        p.text(fonts.small, row.time, time, INK_MUTED, TEXT_ELLIPSIS);
    }
    if let (Some(position), Some(folder)) = (row.folder, transfer.saved_folder()) {
        p.text(
            fonts.small,
            position,
            &folder.to_string_lossy(),
            INK_MUTED,
            TEXT_ELLIPSIS,
        );
    }
    let color = transfer_state_color(transfer);
    p.fill_circle(
        Point::new(row.state.x + 5.0, row.state.center().y),
        3.2,
        color,
    );
    p.text(
        fonts.small_s,
        Rect::new(
            row.state.x + 16.0,
            row.state.y,
            row.state.w - 16.0,
            row.state.h,
        ),
        &transfer.state_label(),
        color,
        TEXT_LEFT,
    );
    if let Some(progress) = row.progress {
        let pct = transfer.percent().min(100) as f32 / 100.0;
        p.fill_round_rect(progress, 2.0, TRACK);
        let width = (progress.w * pct).max(if pct > 0.0 { 3.0 } else { 0.0 });
        if width > 0.0 {
            p.fill_round_rect(
                progress
                    .with_h(progress.h)
                    .intersect(Rect::new(progress.x, progress.y, width, progress.h)),
                2.0,
                color,
            );
        }
    }
    if let Some(percent) = row.percent {
        p.text(
            fonts.small_s,
            percent,
            &format!("{}%", transfer.percent()),
            INK_MUTED,
            TEXT_RIGHT,
        );
    }
    if let (Some(action), Some(hit)) = (row.action, action_hit) {
        let hovered = hovered_action;
        let pressed = app.pressed.as_ref() == Some(&hit);
        let label = match row.kind {
            TransferSlotKind::Active => "取消",
            TransferSlotKind::Waiting => "取消",
            TransferSlotKind::Saved if transfer.text.is_some() => "查看文本",
            TransferSlotKind::Saved => "打开文件夹",
            TransferSlotKind::Failed => "清理断点",
            TransferSlotKind::Cancelled => "",
        };
        if !label.is_empty() {
            draw_button(app, p, action, label, false, true, hovered, pressed);
        }
    }
}

fn paint_settings(app: &App, p: &Painter, page: &SettingsLayout) {
    let Some(fonts) = &app.fonts else {
        return;
    };
    let subtitle = format!("版本 {}", env!("CARGO_PKG_VERSION"));
    paint_header(app, p, &page.header, Icon::Gear, "设置", &subtitle);
    if let Some(action) = page.header.action {
        use super::app::UpdateState;
        let (label, primary) = match &app.update {
            UpdateState::Idle => ("检查更新", false),
            UpdateState::Checking => ("检查中…", false),
            UpdateState::Available(_) => ("更新", true),
            UpdateState::Downloading(_) => ("下载中…", false),
            UpdateState::Ready(_) => ("安装更新", true),
        };
        draw_button(
            app,
            p,
            action,
            label,
            primary,
            !app.update.busy(),
            app.hover == Some(super::layout::Hit::CheckUpdate),
            app.pressed == Some(super::layout::Hit::CheckUpdate),
        );
    }

    let clipped = ClipGuard::new(p, &app.layout, page.viewport);
    p.text(fonts.section, page.name_section, "本机", INK, TEXT_LEFT);
    p.fill_round_rect(page.name_card, 12.0, SURFACE);
    p.stroke_round_rect(page.name_card, 12.0, 1.0, CARD_BORDER);
    p.text(
        fonts.body,
        page.name_label,
        "设备名称",
        INK_MUTED,
        TEXT_LEFT,
    );
    let edit_focused = app.edits.name_focused();
    p.fill_round_rect(page.name_edit.expanded(1.0), 8.0, SURFACE);
    p.stroke_round_rect(
        page.name_edit.expanded(1.0),
        8.0,
        1.2,
        if edit_focused { INK } else { LINE },
    );
    draw_button(
        app,
        p,
        page.save,
        if app.rename_busy {
            "保存中"
        } else {
            "保存"
        },
        app.name_dirty,
        app.name_dirty && !app.rename_busy,
        app.hover == Some(super::layout::Hit::SaveName),
        app.pressed == Some(super::layout::Hit::SaveName),
    );

    p.text(fonts.section, page.dir_section, "接收", INK, TEXT_LEFT);
    p.fill_round_rect(page.dir_card, 12.0, SURFACE);
    p.stroke_round_rect(page.dir_card, 12.0, 1.0, CARD_BORDER);
    p.text(fonts.body, page.dir_label, "接收目录", INK_MUTED, TEXT_LEFT);
    p.fill_round_rect(page.dir_value, 8.0, CODE_BG);
    p.text(
        fonts.small,
        page.dir_value.inset_xy(12.0, 0.0),
        if app.snap.directory.is_empty() {
            "尚未设置"
        } else {
            &app.snap.directory
        },
        INK_MUTED,
        TEXT_ELLIPSIS,
    );
    draw_button(
        app,
        p,
        page.change_dir,
        "更改…",
        false,
        true,
        app.hover == Some(super::layout::Hit::ChangeDir),
        app.pressed == Some(super::layout::Hit::ChangeDir),
    );
    let receiving_color = if app.snap.receiving {
        ONLINE
    } else {
        OFFLINE_DOT
    };
    p.fill_circle(
        Point::new(page.dir_hint.x + 5.0, page.dir_hint.center().y),
        3.0,
        receiving_color,
    );
    p.text(
        fonts.small_s,
        Rect::new(
            page.dir_hint.x + 14.0,
            page.dir_hint.y,
            page.dir_hint.w - 14.0,
            page.dir_hint.h,
        ),
        if app.snap.receiving {
            "接收服务已开启 · 只接受组内设备"
        } else {
            "接收服务未开启 · 请检查后台服务"
        },
        receiving_color,
        TEXT_LEFT,
    );
    p.text(
        fonts.tiny,
        page.recv_hint,
        "文件写入并校验完成后才会显示「已保存」",
        INK_MUTED,
        TEXT_LEFT,
    );

    p.text(fonts.section, page.mgmt_section, "组内成员", INK, TEXT_LEFT);
    p.fill_round_rect(page.mgmt_card, 12.0, SURFACE);
    p.stroke_round_rect(page.mgmt_card, 12.0, 1.0, CARD_BORDER);
    if let Some(join) = page.join_group {
        p.text(
            fonts.body_s,
            Rect::new(
                page.mgmt_card.x + 20.0,
                page.mgmt_card.y + 18.0,
                page.mgmt_card.w - 188.0,
                22.0,
            ),
            if app.snap.group_revoked {
                "本机已被移出旧设备组"
            } else {
                "当前设备组只有本机"
            },
            INK,
            TEXT_LEFT,
        );
        p.text(
            fonts.small,
            Rect::new(
                page.mgmt_card.x + 20.0,
                page.mgmt_card.y + 44.0,
                page.mgmt_card.w - 188.0,
                20.0,
            ),
            if app.snap.group_revoked {
                "可加入另一个设备组"
            } else {
                "可邀请设备，或加入现有设备组"
            },
            INK_MUTED,
            TEXT_LEFT,
        );
        draw_button(
            app,
            p,
            join,
            "输入配对码",
            false,
            true,
            app.hover == Some(super::layout::Hit::OpenJoin),
            app.pressed == Some(super::layout::Hit::OpenJoin),
        );
    }
    for (index, slot) in page.peers.iter().enumerate() {
        if index > 0 {
            p.fill_rect(
                Rect::new(slot.rect.x + 20.0, slot.rect.y, slot.rect.w - 40.0, 1.0),
                LINE,
            );
        }
        if let Some(peer) = app.snap.peer(&slot.id) {
            icons::draw(p, icons::device_icon(peer.kind), slot.icon, INK, 1.5);
            p.text(fonts.body_s, slot.name, &peer.name, INK, TEXT_ELLIPSIS);
            let online = peer.online;
            p.fill_circle(
                Point::new(slot.status.x + 5.0, slot.status.center().y),
                3.0,
                if online { ONLINE } else { OFFLINE_DOT },
            );
            p.text(
                fonts.small_s,
                Rect::new(
                    slot.status.x + 14.0,
                    slot.status.y,
                    slot.status.w - 14.0,
                    slot.status.h,
                ),
                if online { "在线" } else { "离线" },
                if online { ONLINE } else { INK_MUTED },
                TEXT_LEFT,
            );
            let hit = super::layout::Hit::PrivatePeer(slot.id.clone());
            draw_button(
                app,
                p,
                slot.private_ip,
                "私网地址",
                false,
                true,
                app.hover.as_ref() == Some(&hit),
                app.pressed.as_ref() == Some(&hit),
            );
            let hovered = app.hover == Some(super::layout::Hit::RemovePeer(slot.id.clone()));
            if hovered {
                p.fill_round_rect(slot.remove, 8.0, ERROR_BG);
            }
            p.stroke_round_rect(slot.remove, 8.0, 1.0, if hovered { ERROR } else { LINE });
            p.text(fonts.small_s, slot.remove, "移除", ERROR, TEXT_CENTER);
        }
    }
    drop(clipped);
    draw_scroll_hint(
        p,
        page.viewport,
        app.scroll_settings,
        app.layout.max_scroll_settings,
    );
}

fn paint_empty(app: &App, p: &Painter, area: Rect, icon: Icon, title: &str, subtitle: &str) {
    let Some(fonts) = &app.fonts else {
        return;
    };
    let center = area.center();
    let icon_rect = Rect::new(center.x - 24.0, center.y - 46.0, 48.0, 48.0);
    icons::draw(p, icon, icon_rect, INK_MUTED, 1.4);
    p.text(
        fonts.body_s,
        Rect::new(
            area.x + 24.0,
            center.y + 14.0,
            (area.w - 48.0).max(0.0),
            24.0,
        ),
        title,
        INK,
        TEXT_CENTER,
    );
    p.text(
        fonts.small,
        Rect::new(
            area.x + 24.0,
            center.y + 42.0,
            (area.w - 48.0).max(0.0),
            24.0,
        ),
        subtitle,
        INK_MUTED,
        TEXT_CENTER,
    );
}

fn paint_transfer_bar(app: &App, p: &Painter) {
    let Some(fonts) = &app.fonts else {
        return;
    };
    let Some(bar) = app.layout.transfer_bar else {
        return;
    };
    let hovered = app.hover == Some(super::layout::Hit::TransferBar);
    p.fill_rect(bar, if hovered { HOVER_CARD } else { SURFACE });
    p.fill_rect(Rect::new(bar.x, bar.y, bar.w, 1.0), LINE);
    let active = app.snap.active_transfers();
    let failed = app.snap.failed_transfers();
    let (dot_color, headline) = if active > 0 {
        (ONLINE, format!("{active} 个传输进行中"))
    } else if failed > 0 {
        (ERROR, format!("{failed} 个传输失败"))
    } else {
        (OFFLINE_DOT, "暂无进行中的传输".to_string())
    };
    let icon_rect = Rect::new(bar.x + 20.0, bar.center().y - 11.0, 22.0, 22.0);
    icons::draw(p, Icon::Transfer, icon_rect, INK_MUTED, 1.5);
    p.fill_circle(Point::new(bar.x + 54.0, bar.center().y), 3.0, dot_color);
    p.text(
        fonts.small_s,
        Rect::new(bar.x + 64.0, bar.y, 220.0, bar.h),
        &headline,
        INK,
        TEXT_LEFT,
    );
    let detail = if let Some(transfer) = app
        .snap
        .transfers
        .iter()
        .find(|t| t.is_active() || t.is_failed())
    {
        let action = match transfer.direction.as_str() {
            "send" => "发送",
            "receive" => "接收",
            "download" => "下载",
            _ => "传输",
        };
        format!("{} · {} · {}%", transfer.name, action, transfer.percent())
    } else if matches!(app.view, View::Transfers) {
        "点击返回上一页".into()
    } else {
        "点击查看全部记录".into()
    };
    p.text(
        fonts.small,
        Rect::new(bar.x + 300.0, bar.y, (bar.w - 460.0).max(0.0), bar.h),
        &detail,
        INK_MUTED,
        TEXT_ELLIPSIS,
    );
    let link = Rect::new(bar.right() - 148.0, bar.y, 128.0, bar.h);
    p.text(
        fonts.small_s,
        link,
        if matches!(app.view, View::Transfers) {
            "返回"
        } else {
            "查看传输记录"
        },
        INK,
        TEXT_RIGHT,
    );
}

fn paint_modal(app: &App, p: &Painter) {
    let Some(modal) = &app.layout.modal else {
        return;
    };
    let Some(fonts) = &app.fonts else {
        return;
    };
    p.fill_round_rect(modal.card, 16.0, SURFACE);
    p.stroke_round_rect(modal.card, 16.0, 1.0, CARD_BORDER);

    let close_hover = app.hover == Some(super::layout::Hit::ModalClose);
    if close_hover {
        p.fill_circle(modal.close.center(), 15.0, HUBBLE_BG);
    }
    icons::draw(p, Icon::Close, modal.close.inset(8.0), INK_MUTED, 1.5);

    match app.modal {
        Some(Modal::AddDevice) => {
            p.text(
                fonts.title,
                Rect::new(
                    modal.card.x + 28.0,
                    modal.card.y + 22.0,
                    modal.card.w - 96.0,
                    34.0,
                ),
                "添加设备",
                INK,
                TEXT_LEFT,
            );
            paint_segments(app, p, modal);
            if app.add_tab == AddTab::Join {
                if let Some(join) = &modal.join {
                    paint_join(app, p, join);
                }
            } else if let Some(invite) = &modal.invite {
                paint_invite(app, p, invite);
            }
        }
        Some(Modal::PrivateIp) => {
            if let Some(private) = &modal.private_ip {
                let description = app.private_peer.as_ref().map_or_else(String::new, |peer| {
                    format!("输入「{}」的 Tailscale IPv4 地址。留空可清除。", peer.name)
                });
                p.text(
                    fonts.title,
                    Rect::new(
                        modal.card.x + 28.0,
                        modal.card.y + 22.0,
                        modal.card.w - 96.0,
                        34.0,
                    ),
                    "私网地址",
                    INK,
                    TEXT_LEFT,
                );
                p.text(
                    fonts.body_s,
                    private.description,
                    &description,
                    INK_MUTED,
                    TEXT_WRAP,
                );
                p.stroke_round_rect(private.edit.expanded(1.0), 8.0, 1.0, LINE);
                draw_button(
                    app,
                    p,
                    private.save,
                    "保存",
                    true,
                    true,
                    app.hover == Some(super::layout::Hit::PrivateSave),
                    app.pressed == Some(super::layout::Hit::PrivateSave),
                );
            }
        }
        Some(Modal::Remove) => {
            if let Some(remove) = &modal.remove {
                paint_remove(app, p, modal, remove);
            }
        }
        None => {}
    }
}

const HUBBLE_BG: super::theme::Rgb = super::theme::Rgb::hex(0xEFEFEF);

fn paint_segments(app: &App, p: &Painter, modal: &ModalLayout) {
    let Some(fonts) = &app.fonts else {
        return;
    };
    let track = Rect::new(
        modal.seg_invite.x,
        modal.seg_invite.y,
        modal.seg_invite.w + modal.seg_join.w,
        modal.seg_invite.h,
    );
    p.fill_round_rect(track, 10.0, SUBTLE);
    for (rect, label, selected, hit) in [
        (
            modal.seg_invite,
            "邀请新设备",
            app.add_tab == AddTab::Invite,
            super::layout::Hit::TabInvite,
        ),
        (
            modal.seg_join,
            "输入配对码",
            app.add_tab == AddTab::Join,
            super::layout::Hit::TabJoin,
        ),
    ] {
        let inner = rect.inset(3.0);
        if selected {
            p.fill_round_rect(inner, 8.0, SURFACE);
            p.stroke_round_rect(inner, 8.0, 1.0, LINE);
            p.text(fonts.body_s, inner, label, INK, TEXT_CENTER);
        } else {
            let hovered = app.hover == Some(hit);
            if hovered {
                p.fill_round_rect(inner, 8.0, HOVER_SUBTLE);
            }
            p.text(fonts.body_s, inner, label, INK_MUTED, TEXT_CENTER);
        }
    }
}

fn paint_invite(app: &App, p: &Painter, invite: &super::layout::InviteLayout) {
    let Some(fonts) = &app.fonts else {
        return;
    };
    let heading = if invite.loading {
        "正在生成配对码"
    } else if invite.failed {
        "无法生成配对码"
    } else if invite.expired {
        "配对码已过期"
    } else {
        "让对方输入配对码，或用手机扫码"
    };
    p.text(
        fonts.section,
        Rect::new(
            invite.qr.x - 120.0,
            invite.heading.y,
            invite.qr.w + 240.0,
            invite.heading.h,
        ),
        heading,
        if invite.expired || invite.failed {
            ERROR
        } else {
            INK
        },
        TEXT_CENTER,
    );

    p.fill_round_rect(invite.qr, 10.0, SURFACE);
    p.stroke_round_rect(invite.qr, 10.0, 1.0, CARD_BORDER);
    if invite.ready && !invite.expired {
        if let Some(qr) = app.invite_qr() {
            p.draw_qr(invite.qr.inset(6.0), &qr.modules, qr.width);
        }
    } else if invite.loading {
        let center = invite.qr.center();
        p.stroke_circle(center, 16.0, 2.5, LINE);
        p.stroke_arc(center, 16.0, app.spinner, 92.0, 2.5, INK);
        p.text(
            fonts.small,
            Rect::new(
                invite.qr.x + 12.0,
                invite.qr.bottom() - 40.0,
                invite.qr.w - 24.0,
                20.0,
            ),
            "正在生成…",
            INK_MUTED,
            TEXT_CENTER,
        );
    } else if invite.failed {
        icons::draw(
            p,
            Icon::Alert,
            Rect::new(
                invite.qr.center().x - 18.0,
                invite.qr.center().y - 34.0,
                36.0,
                36.0,
            ),
            ERROR,
            1.6,
        );
        let message = app.invite_error().unwrap_or("请稍后重试");
        p.text(
            fonts.small,
            Rect::new(
                invite.qr.x + 18.0,
                invite.qr.center().y + 10.0,
                invite.qr.w - 36.0,
                58.0,
            ),
            message,
            INK_MUTED,
            TEXT_WRAP_CENTER,
        );
    }

    let caption = if invite.expired {
        "配对码已过期，请重新生成"
    } else if invite.failed {
        "检查后台服务后重试"
    } else if invite.loading {
        "配对码只在本机生成，不经过服务器"
    } else {
        "两台设备须连在同一局域网"
    };
    p.text(
        fonts.small,
        invite.caption,
        caption,
        if invite.expired { ERROR } else { INK_MUTED },
        TEXT_CENTER,
    );

    p.text(
        fonts.small_s,
        invite.code_label,
        "配对码",
        INK_MUTED,
        TEXT_LEFT,
    );
    p.fill_round_rect(invite.code, 10.0, CODE_BG);
    let code_text = app.invite_code().filter(|_| !invite.expired).unwrap_or("—");
    p.text(
        fonts.section,
        invite.code.inset_xy(14.0, 0.0),
        code_text,
        if app.invite_ready() {
            INK
        } else {
            INK_DISABLED
        },
        TEXT_CENTER,
    );

    if let Some(regen) = invite.regen {
        draw_button(
            app,
            p,
            regen,
            "重新生成配对码",
            invite.expired || invite.failed,
            true,
            app.hover == Some(super::layout::Hit::RegenerateInvite),
            app.pressed == Some(super::layout::Hit::RegenerateInvite),
        );
    }
    if !invite.expired && !invite.failed {
        let copy_enabled = invite.ready;
        draw_button(
            app,
            p,
            invite.copy,
            "",
            true,
            copy_enabled,
            app.hover == Some(super::layout::Hit::CopyInvite),
            app.pressed == Some(super::layout::Hit::CopyInvite),
        );
        let copy_icon = Rect::new(
            invite.copy.x + 16.0,
            invite.copy.center().y - 8.0,
            16.0,
            16.0,
        );
        icons::draw(
            p,
            Icon::Copy,
            copy_icon,
            if copy_enabled { SURFACE } else { INK_DISABLED },
            1.4,
        );
        p.text(
            fonts.button,
            Rect::new(
                invite.copy.x + 38.0,
                invite.copy.y,
                invite.copy.w - 46.0,
                invite.copy.h,
            ),
            "复制配对码",
            if copy_enabled { SURFACE } else { INK_DISABLED },
            TEXT_CENTER,
        );
    }
    p.text(
        fonts.tiny,
        invite.footer,
        "配对码 5 分钟内有效 · 只在本机显示",
        INK_MUTED,
        TEXT_CENTER,
    );
}

fn paint_join(app: &App, p: &Painter, join: &JoinLayout) {
    let Some(fonts) = &app.fonts else {
        return;
    };
    p.text(
        fonts.section,
        join.heading,
        "输入另一台设备显示的配对码",
        INK,
        TEXT_LEFT,
    );
    p.text(fonts.small_s, join.label, "配对码", INK_MUTED, TEXT_LEFT);
    let focused = app.edits.join_focused();
    p.fill_round_rect(join.edit.expanded(1.0), 8.0, SURFACE);
    p.stroke_round_rect(
        join.edit.expanded(1.0),
        8.0,
        1.2,
        if focused { INK } else { LINE },
    );
    p.text(
        fonts.small,
        join.hint,
        "保持对方的配对页面打开，并连接同一局域网。",
        INK_MUTED,
        TEXT_LEFT,
    );
    if let Some(error) = &app.join_error {
        icons::draw(
            p,
            Icon::Alert,
            Rect::new(
                join.error.map(|r| r.x).unwrap_or(join.hint.x),
                join.hint.bottom() + 4.0,
                14.0,
                14.0,
            ),
            ERROR,
            1.4,
        );
        if let Some(rect) = join.error {
            p.text(
                fonts.small,
                Rect::new(rect.x + 20.0, rect.y - 2.0, rect.w - 20.0, rect.h),
                error,
                ERROR,
                TEXT_ELLIPSIS,
            );
        }
    }
    draw_button(
        app,
        p,
        join.cancel,
        "取消",
        false,
        true,
        app.hover == Some(super::layout::Hit::JoinCancel),
        app.pressed == Some(super::layout::Hit::JoinCancel),
    );
    let enabled = app.join_ready();
    draw_button(
        app,
        p,
        join.submit,
        if app.joining {
            "正在加入…"
        } else {
            "加入设备组"
        },
        true,
        enabled,
        app.hover == Some(super::layout::Hit::JoinSubmit),
        app.pressed == Some(super::layout::Hit::JoinSubmit),
    );
}

fn paint_remove(app: &App, p: &Painter, modal: &ModalLayout, remove: &RemoveLayout) {
    let Some(fonts) = &app.fonts else {
        return;
    };
    p.text(
        fonts.title,
        Rect::new(
            modal.card.x + 28.0,
            modal.card.y + 24.0,
            modal.card.w - 96.0,
            34.0,
        ),
        "移除设备？",
        INK,
        TEXT_LEFT,
    );
    let name = app
        .remove_peer
        .as_ref()
        .map(|peer| peer.name.as_str())
        .unwrap_or("该设备");
    let text = format!(
        "移除后，「{name}」将无法查看组内共享，也不能再向本机发送文件。\n已有传输不会因此中断，你可以稍后重新添加该设备。"
    );
    p.text(fonts.body, remove.body, &text, INK_MUTED, TEXT_WRAP);
    draw_button(
        app,
        p,
        remove.cancel,
        "取消",
        false,
        !app.removing,
        app.hover == Some(super::layout::Hit::RemoveCancel),
        app.pressed == Some(super::layout::Hit::RemoveCancel),
    );
    draw_button_danger(
        app,
        p,
        remove.confirm,
        if app.removing {
            "正在移除…"
        } else {
            "移除设备"
        },
        !app.removing,
        app.hover == Some(super::layout::Hit::RemoveConfirm),
        app.pressed == Some(super::layout::Hit::RemoveConfirm),
    );
}

fn paint_toast(app: &App, p: &Painter) {
    let Some(fonts) = &app.fonts else {
        return;
    };
    let Some(toast) = &app.toast else {
        return;
    };
    if toast.until <= std::time::Instant::now() {
        return;
    }
    let max_text = (app.width_dip() - app.layout.rail.w - 96.0).clamp(220.0, 420.0);
    let (text_w, _) = p.measure_text(fonts.small, &toast.text, max_text, TEXT_LEFT);
    let width = (text_w + 68.0).clamp(240.0, 440.0);
    let bar_h = if app.layout.transfer_bar.is_some() {
        72.0
    } else {
        24.0
    };
    let rect = Rect::new(
        app.width_dip() - 24.0 - width,
        app.height_dip() - bar_h - 50.0,
        width,
        44.0,
    );
    p.fill_round_rect(rect, 10.0, SURFACE);
    p.stroke_round_rect(rect, 10.0, 1.0, CARD_BORDER);
    let (icon, color) = match toast.kind {
        ToastKind::Success => (Icon::Check, ONLINE),
        ToastKind::Error => (Icon::Alert, ERROR),
        ToastKind::Info => (Icon::Clock, INK_MUTED),
    };
    icons::draw(
        p,
        icon,
        Rect::new(rect.x + 16.0, rect.center().y - 8.0, 16.0, 16.0),
        color,
        1.4,
    );
    p.text(
        fonts.small,
        Rect::new(rect.x + 42.0, rect.y, rect.w - 54.0, rect.h),
        &toast.text,
        INK,
        TEXT_ELLIPSIS,
    );
}

fn paint_drop_overlay(app: &App, p: &Painter) {
    let Some(fonts) = &app.fonts else {
        return;
    };
    let Some(bridge) = &app.drop_bridge else {
        return;
    };
    let mode = bridge.mode();
    if matches!(mode, DropMode::None) && !app.dragging {
        return;
    }
    let blocked = !mode.allows_drop();
    let width = 460.0f32
        .min(app.width_dip() - app.layout.rail.w - 48.0)
        .max(280.0);
    let rect = Rect::new(
        app.layout.content.x + (app.layout.content.w - width) * 0.5,
        18.0,
        width,
        72.0,
    );
    p.fill_round_rect(rect, 12.0, SURFACE);
    p.stroke_round_rect(rect, 12.0, 1.4, if blocked { ERROR } else { INK });
    let icon = match &mode {
        DropMode::Send { .. } => Icon::Transfer,
        DropMode::Share => Icon::FolderPlus,
        _ => Icon::Alert,
    };
    icons::draw(
        p,
        icon,
        Rect::new(rect.x + 18.0, rect.center().y - 16.0, 32.0, 32.0),
        if blocked { ERROR } else { INK },
        1.5,
    );
    let headline = match &mode {
        DropMode::Send { name, .. } => format!("松手立即发送给 {name}"),
        DropMode::Share => "松手共享到组".into(),
        DropMode::Blocked { text } => text.clone(),
        DropMode::None => "无法在此处放下文件".into(),
    };
    p.text(
        fonts.body_s,
        Rect::new(rect.x + 64.0, rect.y + 14.0, rect.w - 84.0, 24.0),
        &headline,
        if blocked { ERROR } else { INK },
        TEXT_ELLIPSIS,
    );
    let detail = if app.drag_count > 0 {
        format!(
            "{} 个文件 · 成员按需下载，内容不经过第三台设备",
            app.drag_count
        )
    } else {
        "拖入文件以继续".to_string()
    };
    p.text(
        fonts.small,
        Rect::new(rect.x + 64.0, rect.y + 40.0, rect.w - 84.0, 20.0),
        &detail,
        INK_MUTED,
        TEXT_ELLIPSIS,
    );
}

fn paint_focus(app: &App, p: &Painter) {
    if !app.keyboard_mode {
        return;
    }
    let Some(hit) = &app.focus else {
        return;
    };
    let Some(rect) = app.layout.hit_rect(hit) else {
        return;
    };
    let radius = match hit {
        super::layout::Hit::Peer(_)
        | super::layout::Hit::NavGroup
        | super::layout::Hit::Settings
        | super::layout::Hit::AddDevice
        | super::layout::Hit::ToggleRail
        | super::layout::Hit::TransferBar => 10.0,
        super::layout::Hit::TabInvite | super::layout::Hit::TabJoin => 8.0,
        _ => 10.0,
    };
    p.stroke_round_rect(rect.expanded(2.0), radius + 2.0, 1.5, INK);
}

fn draw_button(
    app: &App,
    p: &Painter,
    rect: Rect,
    label: &str,
    primary: bool,
    enabled: bool,
    hovered: bool,
    pressed: bool,
) {
    draw_button_with(
        app, p, rect, label, primary, enabled, hovered, pressed, false,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_button_danger(
    app: &App,
    p: &Painter,
    rect: Rect,
    label: &str,
    enabled: bool,
    hovered: bool,
    pressed: bool,
) {
    draw_button_with(app, p, rect, label, true, enabled, hovered, pressed, true);
}

#[allow(clippy::too_many_arguments)]
fn draw_button_with(
    app: &App,
    p: &Painter,
    rect: Rect,
    label: &str,
    primary: bool,
    enabled: bool,
    hovered: bool,
    pressed: bool,
    danger: bool,
) {
    let Some(fonts) = &app.fonts else {
        return;
    };
    let radius = 10.0;
    if primary {
        let background = if !enabled {
            BUTTON_DISABLED
        } else if danger {
            if pressed {
                ERROR.blend(INK, 0.26)
            } else if hovered {
                ERROR.blend(INK, 0.14)
            } else {
                ERROR
            }
        } else if pressed {
            BUTTON_PRESSED
        } else if hovered {
            BUTTON_HOVER
        } else {
            INK
        };
        p.fill_round_rect(rect, radius, background);
        if !label.is_empty() {
            p.text(
                fonts.button,
                rect,
                label,
                if enabled { SURFACE } else { INK_DISABLED },
                TEXT_CENTER,
            );
        }
    } else {
        let background = if !enabled {
            SURFACE
        } else if pressed {
            SECONDARY_PRESSED
        } else if hovered {
            SECONDARY_HOVER
        } else {
            SURFACE
        };
        p.fill_round_rect(rect, radius, background);
        p.stroke_round_rect(rect, radius, 1.0, if enabled { LINE } else { CARD_BORDER });
        if !label.is_empty() {
            p.text(
                fonts.button,
                rect,
                label,
                if enabled { INK } else { INK_DISABLED },
                TEXT_CENTER,
            );
        }
    }
}

fn transfer_state_color(transfer: &Transfer) -> super::theme::Rgb {
    match transfer.state.as_str() {
        "saved" => ONLINE,
        "waiting" => WAITING,
        "failed" => ERROR,
        "cancelled" => OFFLINE_DOT,
        "preparing" | "sending" | "receiving" | "downloading" => ONLINE,
        _ => INK_MUTED,
    }
}

fn platform_label(platform: super::model::Platform) -> &'static str {
    match platform {
        super::model::Platform::Windows => "Windows",
        super::model::Platform::Android => "Android",
        super::model::Platform::Unknown => "局域网设备",
    }
}

fn draw_scroll_hint(p: &Painter, area: Rect, scroll: f32, max_scroll: f32) {
    if max_scroll <= 0.5 || area.h <= 20.0 {
        return;
    }
    let track = Rect::new(area.right() - 4.0, area.y + 6.0, 2.0, area.h - 12.0);
    p.fill_round_rect(track, 1.0, TRACK);
    let ratio = (area.h / (area.h + max_scroll)).clamp(0.12, 1.0);
    let thumb_h = (track.h * ratio).max(18.0);
    let progress = (scroll / max_scroll).clamp(0.0, 1.0);
    let thumb = Rect::new(
        track.x,
        track.y + (track.h - thumb_h) * progress,
        track.w,
        thumb_h,
    );
    p.fill_round_rect(thumb, 1.0, DASH);
}

/// 同时设置 GDI 和 GDI+ 裁剪；GDI 部分保证 DrawTextW 不会越界。
struct ClipGuard<'a> {
    painter: &'a Painter,
    hdc: HDC,
    active: bool,
}

impl<'a> ClipGuard<'a> {
    fn new(painter: &'a Painter, _layout: &super::layout::Layout, rect: Rect) -> Self {
        let hdc = painter.hdc_handle();
        let (x, y, w, h) = rect.px(painter.dpi);
        let active = unsafe {
            SaveDC(hdc);
            IntersectClipRect(hdc, x, y, x + w.max(0), y + h.max(0))
        } != 0;
        if active {
            painter.clip_rect(rect);
        }
        Self {
            painter,
            hdc,
            active,
        }
    }
}

impl Drop for ClipGuard<'_> {
    fn drop(&mut self) {
        self.painter.reset_clip();
        if self.active {
            unsafe {
                RestoreDC(self.hdc, -1);
            }
        }
    }
}
