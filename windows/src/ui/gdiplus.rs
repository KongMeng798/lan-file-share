//! 最小 GDI+ 绑定：圆角、线框图标、虚线拖放区和二维码都走平滑的矢量绘制。
//!
//! 只链接 `gdiplus.dll`；文字仍使用 GDI 的 `DrawTextW`，以获得 Windows
//! 的 ClearType 和中文回退。

use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::Gdi::{
    DT_CALCRECT, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_TOP,
    DT_VCENTER, DT_WORDBREAK, DrawTextW, HDC, SelectObject, SetBkMode, SetTextColor,
};

use super::theme::{Rect, Rgb, scale_f};

type GpGraphics = *mut c_void;
type GpBrush = *mut c_void;
type GpPen = *mut c_void;
type GpPath = *mut c_void;

#[repr(C)]
struct GdiplusStartupInput {
    gdiplus_version: u32,
    debug_event_callback: *mut c_void,
    suppress_background_thread: i32,
    suppress_external_codecs: i32,
}

#[link(name = "gdiplus", kind = "raw-dylib")]
unsafe extern "system" {
    fn GdiplusStartup(
        token: *mut usize,
        input: *const GdiplusStartupInput,
        output: *mut c_void,
    ) -> i32;
    fn GdiplusShutdown(token: usize);
    fn GdipCreateFromHDC(hdc: HDC, graphics: *mut GpGraphics) -> i32;
    fn GdipDeleteGraphics(graphics: GpGraphics) -> i32;
    fn GdipSetSmoothingMode(graphics: GpGraphics, mode: i32) -> i32;
    fn GdipSetPixelOffsetMode(graphics: GpGraphics, mode: i32) -> i32;
    fn GdipSetCompositingQuality(graphics: GpGraphics, quality: i32) -> i32;
    fn GdipFlush(graphics: GpGraphics, intent: i32) -> i32;
    fn GdipSetClipRect(
        graphics: GpGraphics,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        combine: i32,
    ) -> i32;
    fn GdipResetClip(graphics: GpGraphics) -> i32;
    fn GdipCreateSolidFill(color: u32, brush: *mut GpBrush) -> i32;
    fn GdipDeleteBrush(brush: GpBrush) -> i32;
    fn GdipFillRectangle(
        graphics: GpGraphics,
        brush: GpBrush,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> i32;
    fn GdipFillEllipse(
        graphics: GpGraphics,
        brush: GpBrush,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> i32;
    fn GdipFillPath(graphics: GpGraphics, brush: GpBrush, path: GpPath) -> i32;
    fn GdipCreatePath(fill_mode: i32, path: *mut GpPath) -> i32;
    fn GdipDeletePath(path: GpPath) -> i32;
    fn GdipStartPathFigure(path: GpPath) -> i32;
    fn GdipClosePathFigure(path: GpPath) -> i32;
    fn GdipAddPathLine(path: GpPath, x1: f32, y1: f32, x2: f32, y2: f32) -> i32;
    fn GdipAddPathLine2(path: GpPath, points: *const PointF, count: i32) -> i32;
    fn GdipAddPathArc(
        path: GpPath,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        start_angle: f32,
        sweep_angle: f32,
    ) -> i32;
    fn GdipAddPathEllipse(path: GpPath, x: f32, y: f32, width: f32, height: f32) -> i32;
    fn GdipAddPathBezier(
        path: GpPath,
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        x3: f32,
        y3: f32,
        x4: f32,
        y4: f32,
    ) -> i32;
    fn GdipCreatePen1(color: u32, width: f32, unit: i32, pen: *mut GpPen) -> i32;
    fn GdipDeletePen(pen: GpPen) -> i32;
    fn GdipSetPenStartCap(pen: GpPen, cap: i32) -> i32;
    fn GdipSetPenEndCap(pen: GpPen, cap: i32) -> i32;
    fn GdipSetPenLineJoin(pen: GpPen, join: i32) -> i32;
    fn GdipSetPenDashStyle(pen: GpPen, style: i32) -> i32;
    fn GdipSetPenDashArray(pen: GpPen, dash: *const f32, count: i32) -> i32;
    fn GdipDrawPath(graphics: GpGraphics, pen: GpPen, path: GpPath) -> i32;
    fn GdipDrawLine(graphics: GpGraphics, pen: GpPen, x1: f32, y1: f32, x2: f32, y2: f32) -> i32;
    fn GdipDrawEllipse(
        graphics: GpGraphics,
        pen: GpPen,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> i32;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct PointF {
    x: f32,
    y: f32,
}

const UNIT_PIXEL: i32 = 2;
const SMOOTHING_ANTIALIAS: i32 = 4;
const PIXEL_OFFSET_HALF: i32 = 4;
const COMPOSITING_HIGH_QUALITY: i32 = 2;
const LINE_CAP_ROUND: i32 = 2;
const LINE_JOIN_ROUND: i32 = 2;
const DASH_STYLE_CUSTOM: i32 = 5;
const COMBINE_REPLACE: i32 = 1;
const FLUSH_SYNC: i32 = 1;

static STARTUP: OnceLock<Result<usize, String>> = OnceLock::new();

/// 启动 GDI+。重复调用安全。
pub fn startup() -> Result<usize, String> {
    STARTUP
        .get_or_init(|| {
            let input = GdiplusStartupInput {
                gdiplus_version: 1,
                debug_event_callback: null_mut(),
                suppress_background_thread: 0,
                suppress_external_codecs: 0,
            };
            let mut token = 0usize;
            let status = unsafe { GdiplusStartup(&mut token, &input, null_mut()) };
            if status == 0 {
                Ok(token)
            } else {
                Err(format!("GDI+ 初始化失败（{status}）"))
            }
        })
        .clone()
}

pub fn shutdown(token: usize) {
    if token != 0 {
        unsafe { GdiplusShutdown(token) };
    }
}

/// 一次绘制期间的 GDI+ 上下文。画笔、画刷用完即释放。
pub struct Painter {
    hdc: HDC,
    gfx: GpGraphics,
    pub dpi: u32,
}

impl Painter {
    pub fn new(hdc: HDC, dpi: u32) -> Option<Self> {
        let mut gfx = null_mut();
        let status = unsafe { GdipCreateFromHDC(hdc, &mut gfx) };
        if status != 0 || gfx.is_null() {
            return None;
        }
        unsafe {
            GdipSetSmoothingMode(gfx, SMOOTHING_ANTIALIAS);
            GdipSetPixelOffsetMode(gfx, PIXEL_OFFSET_HALF);
            GdipSetCompositingQuality(gfx, COMPOSITING_HIGH_QUALITY);
        }
        Some(Self { hdc, gfx, dpi })
    }

    pub fn flush(&self) {
        unsafe {
            GdipFlush(self.gfx, FLUSH_SYNC);
        }
    }

    /// 底层 HDC。仅用于给 GDI 文字设置裁剪区。
    pub fn hdc_handle(&self) -> HDC {
        self.hdc
    }

    pub fn clip_rect(&self, rect: Rect) {
        let (x, y, w, h) = rect.px(self.dpi);
        unsafe {
            GdipSetClipRect(
                self.gfx,
                x as f32,
                y as f32,
                w as f32,
                h as f32,
                COMBINE_REPLACE,
            );
        }
    }

    pub fn reset_clip(&self) {
        unsafe {
            GdipResetClip(self.gfx);
        }
    }

    pub fn fill_rect(&self, rect: Rect, color: Rgb) {
        let (x, y, w, h) = rect.px(self.dpi);
        unsafe {
            let mut brush = null_mut();
            if GdipCreateSolidFill(color.argb(), &mut brush) == 0 {
                GdipFillRectangle(self.gfx, brush, x as f32, y as f32, w as f32, h as f32);
                GdipDeleteBrush(brush);
            }
        }
    }

    pub fn fill_round_rect(&self, rect: Rect, radius: f32, color: Rgb) {
        let Some(path) = round_rect_path(rect, radius, self.dpi) else {
            return;
        };
        unsafe {
            let mut brush = null_mut();
            if GdipCreateSolidFill(color.argb(), &mut brush) == 0 {
                GdipFillPath(self.gfx, brush, path.handle);
                GdipDeleteBrush(brush);
            }
        }
    }

    pub fn stroke_round_rect(&self, rect: Rect, radius: f32, width: f32, color: Rgb) {
        let Some(path) = round_rect_path(rect, radius, self.dpi) else {
            return;
        };
        self.stroke_path(&path, width, color);
    }

    pub fn stroke_round_rect_dashed(&self, rect: Rect, radius: f32, width: f32, color: Rgb) {
        let Some(path) = round_rect_path(rect, radius, self.dpi) else {
            return;
        };
        let Some(pen) = Pen::new(color, scale_f(width, self.dpi), false) else {
            return;
        };
        unsafe {
            GdipSetPenDashStyle(pen.handle, DASH_STYLE_CUSTOM);
            let pattern = [4.0f32, 3.0f32];
            GdipSetPenDashArray(pen.handle, pattern.as_ptr(), 2);
            GdipDrawPath(self.gfx, pen.handle, path.handle);
        }
        pen.delete();
    }

    pub fn fill_circle(&self, center: super::theme::Point, radius: f32, color: Rgb) {
        let r = scale_f(radius, self.dpi);
        let cx = scale_f(center.x, self.dpi);
        let cy = scale_f(center.y, self.dpi);
        unsafe {
            let mut brush = null_mut();
            if GdipCreateSolidFill(color.argb(), &mut brush) == 0 {
                GdipFillEllipse(self.gfx, brush, cx - r, cy - r, r * 2.0, r * 2.0);
                GdipDeleteBrush(brush);
            }
        }
    }

    pub fn stroke_circle(&self, center: super::theme::Point, radius: f32, width: f32, color: Rgb) {
        let Some(pen) = Pen::new(color, scale_f(width, self.dpi), false) else {
            return;
        };
        let r = scale_f(radius, self.dpi);
        let cx = scale_f(center.x, self.dpi);
        let cy = scale_f(center.y, self.dpi);
        unsafe {
            GdipDrawEllipse(self.gfx, pen.handle, cx - r, cy - r, r * 2.0, r * 2.0);
        }
        pen.delete();
    }

    pub fn stroke_arc(
        &self,
        center: super::theme::Point,
        radius: f32,
        start_degrees: f32,
        sweep_degrees: f32,
        width: f32,
        color: Rgb,
    ) {
        let Some(pen) = Pen::new(color, scale_f(width, self.dpi), false) else {
            return;
        };
        unsafe {
            GdipSetPenStartCap(pen.handle, LINE_CAP_ROUND);
            GdipSetPenEndCap(pen.handle, LINE_CAP_ROUND);
            let mut path = null_mut();
            if GdipCreatePath(0, &mut path) == 0 {
                let r = scale_f(radius, self.dpi);
                let cx = scale_f(center.x, self.dpi);
                let cy = scale_f(center.y, self.dpi);
                GdipAddPathArc(
                    path,
                    cx - r,
                    cy - r,
                    r * 2.0,
                    r * 2.0,
                    start_degrees,
                    sweep_degrees,
                );
                GdipDrawPath(self.gfx, pen.handle, path);
                GdipDeletePath(path);
            }
        }
        pen.delete();
    }

    pub fn line(&self, a: super::theme::Point, b: super::theme::Point, width: f32, color: Rgb) {
        let Some(pen) = Pen::new(color, scale_f(width, self.dpi), false) else {
            return;
        };
        unsafe {
            GdipDrawLine(
                self.gfx,
                pen.handle,
                scale_f(a.x, self.dpi),
                scale_f(a.y, self.dpi),
                scale_f(b.x, self.dpi),
                scale_f(b.y, self.dpi),
            );
        }
        pen.delete();
    }

    pub fn stroke_path(&self, path: &Path, width: f32, color: Rgb) {
        let Some(pen) = Pen::new(color, scale_f(width, self.dpi), false) else {
            return;
        };
        unsafe {
            GdipDrawPath(self.gfx, pen.handle, path.handle);
        }
        pen.delete();
    }

    pub fn fill_path(&self, path: &Path, color: Rgb) {
        unsafe {
            let mut brush = null_mut();
            if GdipCreateSolidFill(color.argb(), &mut brush) == 0 {
                GdipFillPath(self.gfx, brush, path.handle);
                GdipDeleteBrush(brush);
            }
        }
    }

    /// 在白色卡片内绘制二维码；自带 4 模块静区，模块边界按像素对齐。
    pub fn draw_qr(&self, card: Rect, modules: &[bool], width: usize) {
        if width == 0 || modules.len() < width * width {
            return;
        }
        let (cx, cy, cw, ch) = card.px(self.dpi);
        if cw <= 0 || ch <= 0 {
            return;
        }
        self.fill_rect(card, Rgb::hex(0xFFFFFF));
        let total = width as i32 + 8;
        let module = (cw.min(ch) / total).max(1);
        let qr_px = module * total;
        let origin_x = cx + (cw - qr_px) / 2 + module * 4;
        let origin_y = cy + (ch - qr_px) / 2 + module * 4;
        unsafe {
            GdipSetSmoothingMode(self.gfx, 3); // SmoothingModeNone
            let mut brush = null_mut();
            if GdipCreateSolidFill(Rgb::hex(0x000000).argb(), &mut brush) == 0 {
                for row in 0..width {
                    for col in 0..width {
                        if modules[row * width + col] {
                            GdipFillRectangle(
                                self.gfx,
                                brush,
                                (origin_x + col as i32 * module) as f32,
                                (origin_y + row as i32 * module) as f32,
                                module as f32,
                                module as f32,
                            );
                        }
                    }
                }
                GdipDeleteBrush(brush);
            }
            GdipSetSmoothingMode(self.gfx, SMOOTHING_ANTIALIAS);
        }
    }

    pub fn text(&self, font: usize, rect: Rect, text: &str, color: Rgb, format: u32) {
        self.flush();
        draw_text(self.hdc, self.dpi, font, rect, text, color, format);
    }

    pub fn measure_text(&self, font: usize, text: &str, width: f32, format: u32) -> (f32, f32) {
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: scale_f(width, self.dpi) as i32,
            bottom: 0,
        };
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let old = SelectObject(self.hdc, font as *mut c_void);
            DrawTextW(
                self.hdc,
                wide.as_mut_ptr(),
                wide.len() as i32,
                &mut rc,
                format | DT_CALCRECT,
            );
            SelectObject(self.hdc, old);
        }
        (
            (rc.right - rc.left) as f32 * 96.0 / self.dpi as f32,
            (rc.bottom - rc.top) as f32 * 96.0 / self.dpi as f32,
        )
    }
}

impl Drop for Painter {
    fn drop(&mut self) {
        if !self.gfx.is_null() {
            unsafe {
                GdipDeleteGraphics(self.gfx);
            }
        }
    }
}

struct Pen {
    handle: GpPen,
}

impl Pen {
    fn new(color: Rgb, width: f32, dashed: bool) -> Option<Self> {
        let mut handle = null_mut();
        let status =
            unsafe { GdipCreatePen1(color.argb(), width.max(0.1), UNIT_PIXEL, &mut handle) };
        if status != 0 || handle.is_null() {
            return None;
        }
        unsafe {
            GdipSetPenStartCap(handle, LINE_CAP_ROUND);
            GdipSetPenEndCap(handle, LINE_CAP_ROUND);
            GdipSetPenLineJoin(handle, LINE_JOIN_ROUND);
            if dashed {
                GdipSetPenDashStyle(handle, DASH_STYLE_CUSTOM);
                let pattern = [4.0f32, 3.0f32];
                GdipSetPenDashArray(handle, pattern.as_ptr(), 2);
            }
        }
        Some(Self { handle })
    }

    fn delete(self) {
        unsafe {
            GdipDeletePen(self.handle);
        }
        std::mem::forget(self);
    }
}

impl Drop for Pen {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                GdipDeletePen(self.handle);
            }
        }
    }
}

/// 一条可复用的 GDI+ 路径。图标在 24×24 的设计坐标中构建。
pub struct Path {
    handle: GpPath,
}

impl Path {
    pub fn new() -> Option<Self> {
        let mut handle = null_mut();
        let status = unsafe { GdipCreatePath(0, &mut handle) };
        if status != 0 || handle.is_null() {
            None
        } else {
            Some(Self { handle })
        }
    }

    pub fn start(&self) {
        unsafe {
            GdipStartPathFigure(self.handle);
        }
    }

    pub fn close(&self) {
        unsafe {
            GdipClosePathFigure(self.handle);
        }
    }

    pub fn line(&self, x1: f32, y1: f32, x2: f32, y2: f32) {
        unsafe {
            GdipAddPathLine(self.handle, x1, y1, x2, y2);
        }
    }

    pub fn polyline(&self, points: &[(f32, f32)]) {
        if points.len() < 2 {
            return;
        }
        let pts: Vec<PointF> = points
            .iter()
            .map(|(x, y)| PointF { x: *x, y: *y })
            .collect();
        unsafe {
            GdipAddPathLine2(self.handle, pts.as_ptr(), pts.len() as i32);
        }
    }

    pub fn arc(&self, x: f32, y: f32, w: f32, h: f32, start: f32, sweep: f32) {
        unsafe {
            GdipAddPathArc(self.handle, x, y, w, h, start, sweep);
        }
    }

    pub fn ellipse(&self, x: f32, y: f32, w: f32, h: f32) {
        unsafe {
            GdipAddPathEllipse(self.handle, x, y, w, h);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn bezier(&self, x1: f32, y1: f32, x2: f32, y2: f32, x3: f32, y3: f32, x4: f32, y4: f32) {
        unsafe {
            GdipAddPathBezier(self.handle, x1, y1, x2, y2, x3, y3, x4, y4);
        }
    }
}

impl Drop for Path {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                GdipDeletePath(self.handle);
            }
        }
    }
}

fn round_rect_path(rect: Rect, radius: f32, dpi: u32) -> Option<Path> {
    let (x, y, w, h) = rect.px(dpi);
    if w <= 0 || h <= 0 {
        return None;
    }
    let r = scale_f(radius, dpi).min(w as f32 / 2.0).min(h as f32 / 2.0);
    let path = Path::new()?;
    if r <= 0.5 {
        path.start();
        path.line(x as f32, y as f32, (x + w) as f32, y as f32);
        path.line((x + w) as f32, y as f32, (x + w) as f32, (y + h) as f32);
        path.line((x + w) as f32, (y + h) as f32, x as f32, (y + h) as f32);
        path.close();
        return Some(path);
    }
    let d = r * 2.0;
    path.arc(x as f32, y as f32, d, d, 180.0, 90.0);
    path.arc((x + w) as f32 - d, y as f32, d, d, 270.0, 90.0);
    path.arc((x + w) as f32 - d, (y + h) as f32 - d, d, d, 0.0, 90.0);
    path.arc(x as f32, (y + h) as f32 - d, d, d, 90.0, 90.0);
    path.close();
    Some(path)
}

/// 文字排版常量。
pub const TEXT_LEFT: u32 = DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX;
pub const TEXT_LEFT_TOP: u32 = DT_LEFT | DT_TOP | DT_NOPREFIX;
pub const TEXT_CENTER: u32 = DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX;
pub const TEXT_RIGHT: u32 = DT_RIGHT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX;
pub const TEXT_WRAP: u32 = DT_LEFT | DT_WORDBREAK | DT_NOPREFIX;
pub const TEXT_WRAP_CENTER: u32 = DT_CENTER | DT_WORDBREAK | DT_NOPREFIX;
pub const TEXT_ELLIPSIS: u32 = TEXT_LEFT | DT_END_ELLIPSIS;
pub const TEXT_ELLIPSIS_RIGHT: u32 = TEXT_RIGHT | DT_END_ELLIPSIS;
pub const TEXT_ELLIPSIS_CENTER: u32 = TEXT_CENTER | DT_END_ELLIPSIS;

pub fn draw_text(hdc: HDC, dpi: u32, font: usize, rect: Rect, text: &str, color: Rgb, format: u32) {
    let (x, y, w, h) = rect.px(dpi);
    if w <= 0 || h <= 0 {
        return;
    }
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    let mut rc = RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    };
    unsafe {
        let old = SelectObject(hdc, font as *mut c_void);
        SetBkMode(hdc, 1); // TRANSPARENT
        SetTextColor(hdc, color.colorref());
        DrawTextW(hdc, wide.as_mut_ptr(), wide.len() as i32, &mut rc, format);
        SelectObject(hdc, old);
    }
}
