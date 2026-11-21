//! 透明底墨色线框图标。所有设备图标都没有底板、色块或装饰阴影。

use super::gdiplus::{Painter, Path};
use super::model::{DeviceKind, FileKind};
use super::theme::{
    FILE_ARCHIVE, FILE_DOC, FILE_GENERIC, FILE_IMAGE, FILE_PDF, INK_MUTED, Rect, Rgb,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Phone,
    Laptop,
    Desktop,
    Generic,
    Folder,
    FolderPlus,
    Transfer,
    Gear,
    Plus,
    Close,
    Check,
    Alert,
    Clock,
    Copy,
    ChevronUp,
    ChevronDown,
    Link,
    File(FileKind),
    FilePlus,
}

pub fn device_icon(kind: DeviceKind) -> Icon {
    match kind {
        DeviceKind::Phone => Icon::Phone,
        DeviceKind::Laptop => Icon::Laptop,
        DeviceKind::Desktop => Icon::Desktop,
        DeviceKind::Generic => Icon::Generic,
    }
}

pub fn file_accent(kind: FileKind) -> Rgb {
    match kind {
        FileKind::Pdf => FILE_PDF,
        FileKind::Image => FILE_IMAGE,
        FileKind::Archive => FILE_ARCHIVE,
        FileKind::Document => FILE_DOC,
        FileKind::Generic => FILE_GENERIC,
    }
}

struct Space {
    ox: f32,
    oy: f32,
    s: f32,
}

impl Space {
    fn new(rect: Rect, dpi: u32) -> Option<Self> {
        let (x, y, w, h) = rect.px(dpi);
        if w <= 0 || h <= 0 {
            return None;
        }
        let s = (w.min(h) as f32) / 24.0;
        Some(Self {
            ox: x as f32 + (w as f32 - 24.0 * s) * 0.5,
            oy: y as f32 + (h as f32 - 24.0 * s) * 0.5,
            s,
        })
    }

    fn x(&self, v: f32) -> f32 {
        self.ox + v * self.s
    }

    fn y(&self, v: f32) -> f32 {
        self.oy + v * self.s
    }

    fn p(&self, x: f32, y: f32) -> (f32, f32) {
        (self.x(x), self.y(y))
    }

    fn rr(&self, x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
        let path = Path::new()?;
        let (x, y) = (self.x(x), self.y(y));
        let w = w * self.s;
        let h = h * self.s;
        let r = (r * self.s).min(w / 2.0).min(h / 2.0);
        let d = r * 2.0;
        path.arc(x, y, d, d, 180.0, 90.0);
        path.arc(x + w - d, y, d, d, 270.0, 90.0);
        path.arc(x + w - d, y + h - d, d, d, 0.0, 90.0);
        path.arc(x, y + h - d, d, d, 90.0, 90.0);
        path.close();
        Some(path)
    }

    fn poly(&self, points: &[(f32, f32)], closed: bool) -> Option<Path> {
        if points.len() < 2 {
            return None;
        }
        let path = Path::new()?;
        path.start();
        let mut prev = self.p(points[0].0, points[0].1);
        for (x, y) in points.iter().skip(1) {
            let pt = self.p(*x, *y);
            path.line(prev.0, prev.1, pt.0, pt.1);
            prev = pt;
        }
        if closed {
            path.close();
        }
        Some(path)
    }

    fn circle(&self, cx: f32, cy: f32, r: f32) -> Option<Path> {
        let path = Path::new()?;
        path.ellipse(
            self.x(cx - r),
            self.y(cy - r),
            r * 2.0 * self.s,
            r * 2.0 * self.s,
        );
        Some(path)
    }

    fn line_path(&self, x1: f32, y1: f32, x2: f32, y2: f32) -> Option<Path> {
        let path = Path::new()?;
        let a = self.p(x1, y1);
        let b = self.p(x2, y2);
        path.start();
        path.line(a.0, a.1, b.0, b.1);
        Some(path)
    }
}

pub fn draw(p: &Painter, icon: Icon, rect: Rect, color: Rgb, stroke: f32) {
    let Some(space) = Space::new(rect, p.dpi) else {
        return;
    };
    let width = stroke;
    let stroke_path = |path: Option<Path>| {
        if let Some(path) = path {
            p.stroke_path(&path, width, color);
        }
    };
    match icon {
        Icon::Phone => {
            stroke_path(space.rr(7.0, 2.3, 10.0, 19.4, 2.4));
            stroke_path(space.line_path(10.6, 4.6, 13.4, 4.6));
            stroke_path(space.line_path(10.7, 19.2, 13.3, 19.2));
        }
        Icon::Laptop => {
            stroke_path(space.rr(3.0, 4.0, 18.0, 11.0, 1.5));
            stroke_path(space.poly(
                &[(1.8, 18.3), (7.0, 15.2), (17.0, 15.2), (22.2, 18.3)],
                false,
            ));
            stroke_path(space.line_path(10.4, 18.3, 13.6, 18.3));
        }
        Icon::Desktop => {
            stroke_path(space.rr(2.5, 3.2, 19.0, 13.2, 1.9));
            stroke_path(space.line_path(12.0, 16.4, 12.0, 19.2));
            stroke_path(space.line_path(8.4, 20.6, 15.6, 20.6));
        }
        Icon::Generic => {
            stroke_path(space.rr(5.0, 3.0, 14.0, 18.0, 3.0));
            stroke_path(space.line_path(8.2, 9.4, 15.8, 9.4));
            stroke_path(space.circle(12.0, 15.4, 1.15));
        }
        Icon::Folder => {
            stroke_path(space.poly(
                &[
                    (3.0, 19.4),
                    (3.0, 6.0),
                    (3.7, 5.3),
                    (9.3, 5.3),
                    (11.4, 7.7),
                    (20.3, 7.7),
                    (21.0, 8.4),
                    (21.0, 18.7),
                    (20.3, 19.4),
                ],
                true,
            ));
        }
        Icon::FolderPlus => {
            stroke_path(space.poly(
                &[
                    (3.0, 19.4),
                    (3.0, 6.0),
                    (3.7, 5.3),
                    (9.3, 5.3),
                    (11.4, 7.7),
                    (20.3, 7.7),
                    (21.0, 8.4),
                    (21.0, 18.7),
                    (20.3, 19.4),
                ],
                true,
            ));
            stroke_path(space.line_path(12.0, 11.5, 12.0, 16.5));
            stroke_path(space.line_path(9.5, 14.0, 14.5, 14.0));
        }
        Icon::Transfer => {
            stroke_path(space.line_path(4.0, 8.8, 19.6, 8.8));
            stroke_path(space.poly(&[(16.0, 6.0), (19.8, 8.8), (16.0, 11.6)], false));
            stroke_path(space.line_path(20.0, 15.2, 4.4, 15.2));
            stroke_path(space.poly(&[(8.0, 12.4), (4.2, 15.2), (8.0, 18.0)], false));
        }
        Icon::Gear => {
            let mut points = Vec::with_capacity(16);
            for i in 0..16 {
                let angle = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::TAU / 16.0;
                let r = if i % 2 == 0 { 8.4 } else { 6.5 };
                points.push((12.0 + angle.cos() * r, 12.0 + angle.sin() * r));
            }
            stroke_path(space.poly(&points, true));
            stroke_path(space.circle(12.0, 12.0, 2.9));
        }
        Icon::Plus => {
            stroke_path(space.line_path(12.0, 4.5, 12.0, 19.5));
            stroke_path(space.line_path(4.5, 12.0, 19.5, 12.0));
        }
        Icon::Close => {
            stroke_path(space.line_path(6.4, 6.4, 17.6, 17.6));
            stroke_path(space.line_path(17.6, 6.4, 6.4, 17.6));
        }
        Icon::Check => {
            stroke_path(space.poly(&[(4.8, 12.6), (10.0, 17.4), (19.4, 6.8)], false));
        }
        Icon::Alert => {
            stroke_path(space.circle(12.0, 12.0, 8.4));
            stroke_path(space.line_path(12.0, 7.0, 12.0, 13.2));
            p.fill_circle(
                super::theme::Point::new(space.x(12.0), space.y(16.4)),
                space.s * 0.75,
                color,
            );
        }
        Icon::Clock => {
            stroke_path(space.circle(12.0, 12.0, 8.4));
            stroke_path(space.poly(&[(12.0, 6.8), (12.0, 12.0), (15.2, 14.2)], false));
        }
        Icon::Copy => {
            stroke_path(space.rr(8.4, 3.0, 11.4, 13.4, 2.0));
            stroke_path(space.rr(4.2, 7.6, 11.4, 13.4, 2.0));
        }
        Icon::ChevronUp => {
            stroke_path(space.poly(&[(6.4, 14.6), (12.0, 9.2), (17.6, 14.6)], false));
        }
        Icon::ChevronDown => {
            stroke_path(space.poly(&[(6.4, 9.4), (12.0, 14.8), (17.6, 9.4)], false));
        }
        Icon::Link => {
            stroke_path(space.rr(2.4, 8.2, 10.2, 7.6, 3.8));
            stroke_path(space.rr(11.4, 8.2, 10.2, 7.6, 3.8));
            stroke_path(space.line_path(9.4, 12.0, 14.6, 12.0));
        }
        Icon::File(kind) => {
            draw_file(p, space, kind, color, stroke);
        }
        Icon::FilePlus => {
            stroke_path(space.poly(
                &[
                    (6.0, 21.4),
                    (6.0, 2.6),
                    (14.0, 2.6),
                    (18.0, 6.6),
                    (18.0, 21.4),
                ],
                true,
            ));
            stroke_path(space.poly(&[(14.0, 2.6), (14.0, 6.6), (18.0, 6.6)], false));
            stroke_path(space.line_path(12.0, 11.0, 12.0, 17.0));
            stroke_path(space.line_path(9.0, 14.0, 15.0, 14.0));
        }
    }
}

fn draw_file(p: &Painter, space: Space, kind: FileKind, color: Rgb, stroke: f32) {
    let outline = space.poly(
        &[
            (5.6, 21.4),
            (5.6, 2.6),
            (14.0, 2.6),
            (18.4, 7.0),
            (18.4, 21.4),
        ],
        true,
    );
    if let Some(path) = outline {
        p.stroke_path(&path, stroke, color);
    }
    if let Some(fold) = space.poly(&[(14.0, 2.6), (14.0, 7.0), (18.4, 7.0)], true) {
        p.fill_path(&fold, file_accent(kind));
    }
    if let Some(line) = space.line_path(9.0, 11.4, 15.0, 11.4) {
        p.stroke_path(&line, stroke.max(1.25), color);
    }
    if let Some(line) = space.line_path(9.0, 14.6, 15.0, 14.6) {
        p.stroke_path(&line, stroke.max(1.25), color);
    }
    if let Some(line) = space.line_path(9.0, 17.8, 13.0, 17.8) {
        p.stroke_path(&line, stroke.max(1.25), color);
    }
}

/// 文件卡上的 40 DIP 图标；折角带类型色，主体仍是墨色线框。
pub fn file_icon(p: &Painter, kind: FileKind, rect: Rect) {
    draw(p, Icon::File(kind), rect, INK_MUTED, 1.5);
}
