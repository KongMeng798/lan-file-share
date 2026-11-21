//! 视觉常量：色板、DIP 矩形和字体。
//!
//! 色值来自 DESIGN.md v0.3。设备图标只使用墨色描边，不创建任何彩色底板。

use std::ffi::c_void;

use windows_sys::Win32::Graphics::Gdi::{
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateFontW, DEFAULT_CHARSET, DEFAULT_PITCH,
    DeleteObject, FF_DONTCARE, OUT_DEFAULT_PRECIS,
};

/// sRGB 颜色。GDI 使用 COLORREF，GDI+ 使用 ARGB。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub const fn hex(value: u32) -> Self {
        Self(
            ((value >> 16) & 0xFF) as u8,
            ((value >> 8) & 0xFF) as u8,
            (value & 0xFF) as u8,
        )
    }

    /// GDI COLORREF：0x00BBGGRR
    pub const fn colorref(self) -> u32 {
        (self.0 as u32) | ((self.1 as u32) << 8) | ((self.2 as u32) << 16)
    }

    /// GDI+ ARGB：0xAARRGGBB
    pub const fn argb(self) -> u32 {
        0xFF00_0000 | ((self.0 as u32) << 16) | ((self.1 as u32) << 8) | self.2 as u32
    }

    pub fn blend(self, other: Rgb, amount: f32) -> Rgb {
        let t = amount.clamp(0.0, 1.0);
        let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        Rgb(
            mix(self.0, other.0),
            mix(self.1, other.1),
            mix(self.2, other.2),
        )
    }
}

pub const CANVAS: Rgb = Rgb::hex(0xFCFCFC);
pub const RAIL: Rgb = Rgb::hex(0xF5F5F5);
pub const SURFACE: Rgb = Rgb::hex(0xFFFFFF);
pub const SUBTLE: Rgb = Rgb::hex(0xEFEFEF);
pub const SELECTED: Rgb = Rgb::hex(0xE4E4E4);
pub const LINE: Rgb = Rgb::hex(0xE6E6E6);
pub const INK: Rgb = Rgb::hex(0x1B1B1B);
pub const INK_MUTED: Rgb = Rgb::hex(0x5E5E5E);
pub const INK_DISABLED: Rgb = Rgb::hex(0x767676);
pub const ONLINE: Rgb = Rgb::hex(0x18705B);
pub const ONLINE_BG: Rgb = Rgb::hex(0xE8F4EE);
pub const WAITING: Rgb = Rgb::hex(0x8A5408);
pub const WAITING_BG: Rgb = Rgb::hex(0xFCF1DC);
pub const ERROR: Rgb = Rgb::hex(0xB42332);
pub const ERROR_BG: Rgb = Rgb::hex(0xFCECEE);

// 由核心中性色派生的界面色。
pub const HOVER_RAIL: Rgb = Rgb::hex(0xECECEC);
pub const HOVER_CARD: Rgb = Rgb::hex(0xF6F6F6);
pub const HOVER_SUBTLE: Rgb = Rgb::hex(0xE8E8E8);
pub const CARD_BORDER: Rgb = Rgb::hex(0xEAEAEA);
pub const DASH: Rgb = Rgb::hex(0xC9C9C9);
pub const DASH_ACTIVE: Rgb = Rgb::hex(0x8D8D8D);
pub const TRACK: Rgb = Rgb::hex(0xE2E2E2);
pub const OFFLINE_DOT: Rgb = Rgb::hex(0x9A9A9A);
pub const BUTTON_HOVER: Rgb = Rgb::hex(0x2C2C2C);
pub const BUTTON_PRESSED: Rgb = Rgb::hex(0x000000);
pub const BUTTON_DISABLED: Rgb = Rgb::hex(0xE9E9E9);
pub const SECONDARY_HOVER: Rgb = Rgb::hex(0xF3F3F3);
pub const SECONDARY_PRESSED: Rgb = Rgb::hex(0xE9E9E9);
pub const CODE_BG: Rgb = Rgb::hex(0xF6F6F6);
pub const FILE_PDF: Rgb = Rgb::hex(0xB42332);
pub const FILE_IMAGE: Rgb = Rgb::hex(0x285FA9);
pub const FILE_ARCHIVE: Rgb = Rgb::hex(0x97541F);
pub const FILE_DOC: Rgb = Rgb::hex(0x18705B);
pub const FILE_GENERIC: Rgb = Rgb::hex(0x767676);

/// 侧栏宽度约束（DIP），DESIGN.md：224–248。
pub const RAIL_EXPANDED_MIN: f32 = 224.0;
pub const RAIL_EXPANDED_MAX: f32 = 248.0;
pub const RAIL_COLLAPSED: f32 = 76.0;
pub const CONTENT_PAD: f32 = 24.0;
pub const TRANSFER_BAR_H: f32 = 60.0;

/// DIP 坐标矩形。布局、命中测试和绘制都使用同一套坐标。
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub const fn right(self) -> f32 {
        self.x + self.w
    }

    pub const fn bottom(self) -> f32 {
        self.y + self.h
    }

    pub const fn center(self) -> Point {
        Point {
            x: self.x + self.w * 0.5,
            y: self.y + self.h * 0.5,
        }
    }

    pub fn contains(self, p: Point) -> bool {
        p.x >= self.x && p.x < self.right() && p.y >= self.y && p.y < self.bottom()
    }

    pub fn inset(self, d: f32) -> Self {
        self.inset_xy(d, d)
    }

    pub fn inset_xy(self, x: f32, y: f32) -> Self {
        Self {
            x: self.x + x,
            y: self.y + y,
            w: (self.w - x * 2.0).max(0.0),
            h: (self.h - y * 2.0).max(0.0),
        }
    }

    pub fn translate(self, dx: f32, dy: f32) -> Self {
        Self {
            x: self.x + dx,
            y: self.y + dy,
            ..self
        }
    }

    pub fn with_h(self, h: f32) -> Self {
        Self { h, ..self }
    }

    pub fn expanded(self, d: f32) -> Self {
        Self {
            x: self.x - d,
            y: self.y - d,
            w: self.w + d * 2.0,
            h: self.h + d * 2.0,
        }
    }

    pub fn intersect(self, other: Rect) -> Rect {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let r = self.right().min(other.right());
        let b = self.bottom().min(other.bottom());
        Rect::new(x, y, (r - x).max(0.0), (b - y).max(0.0))
    }

    pub fn is_empty(self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }

    /// 像素矩形，四舍五入，供 GDI/GDI+ 使用。
    pub fn px(self, dpi: u32) -> (i32, i32, i32, i32) {
        let x = scale_px(self.x, dpi);
        let y = scale_px(self.y, dpi);
        let w = scale_px(self.w, dpi);
        let h = scale_px(self.h, dpi);
        (x, y, w, h)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

pub fn scale_px(dip: f32, dpi: u32) -> i32 {
    (dip * dpi as f32 / 96.0).round() as i32
}

pub fn scale_f(dip: f32, dpi: u32) -> f32 {
    dip * dpi as f32 / 96.0
}

/// 字体在 DPI 变化时整体重建。
pub struct Fonts {
    pub brand: usize,
    pub title: usize,
    pub hero: usize,
    pub section: usize,
    pub body: usize,
    pub body_s: usize,
    pub file: usize,
    pub small: usize,
    pub small_s: usize,
    pub tiny: usize,
    pub button: usize,
    pub code: usize,
}

impl Fonts {
    pub fn new(dpi: u32) -> Self {
        let ui = "Microsoft YaHei UI";
        Self {
            brand: create_font(20.0, 600, ui, dpi),
            title: create_font(24.0, 600, ui, dpi),
            hero: create_font(30.0, 600, ui, dpi),
            section: create_font(16.0, 600, ui, dpi),
            body: create_font(14.0, 400, ui, dpi),
            body_s: create_font(14.0, 600, ui, dpi),
            file: create_font(15.0, 600, ui, dpi),
            small: create_font(13.0, 400, ui, dpi),
            small_s: create_font(12.0, 600, ui, dpi),
            tiny: create_font(11.0, 400, ui, dpi),
            button: create_font(14.0, 600, ui, dpi),
            code: create_font(12.0, 400, "Cascadia Mono", dpi),
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        for handle in [
            self.brand,
            self.title,
            self.hero,
            self.section,
            self.body,
            self.body_s,
            self.file,
            self.small,
            self.small_s,
            self.tiny,
            self.button,
            self.code,
        ] {
            if handle != 0 {
                unsafe {
                    DeleteObject(handle as *mut c_void);
                }
            }
        }
    }
}

fn create_font(px: f32, weight: u32, face: &str, dpi: u32) -> usize {
    let height = -(scale_f(px, dpi).round().max(1.0) as i32);
    let mut name: Vec<u16> = face.encode_utf16().collect();
    name.push(0);
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            weight as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            (DEFAULT_PITCH | FF_DONTCARE) as u32,
            name.as_ptr(),
        ) as usize
    }
}
