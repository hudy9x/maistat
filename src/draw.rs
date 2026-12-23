//! Paints the panel. Pure function of its inputs; all rectangles come from `model::Layout`.

use std::collections::HashMap;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::AnyThread;
use objc2_app_kit::{
    NSAttributedStringNSStringDrawing, NSBezierPath, NSColor, NSCompositingOperation, NSFont, NSFontAttributeName, NSFontWeight,
    NSFontWeightMedium, NSFontWeightRegular, NSFontWeightSemibold, NSForegroundColorAttributeName,
    NSGradient, NSGraphicsContext, NSImage, NSLineBreakMode, NSMutableParagraphStyle,
    NSParagraphStyleAttributeName, NSShadow, NSTextAlignment,
};
use objc2_foundation::{
    NSAttributedString, NSAttributedStringKey, NSDictionary, NSPoint, NSRect, NSSize, NSString,
};

use crate::model::*;
use crate::procs::fmt_mem;

#[derive(Clone, Copy)]
struct Rgba(f64, f64, f64, f64);

const fn hex(v: u32) -> Rgba {
    Rgba(
        ((v >> 16) & 0xff) as f64 / 255.0,
        ((v >> 8) & 0xff) as f64 / 255.0,
        (v & 0xff) as f64 / 255.0,
        1.0,
    )
}

impl Rgba {
    const fn alpha(self, a: f64) -> Self {
        Rgba(self.0, self.1, self.2, a)
    }
    fn mix(self, to: Rgba, t: f64) -> Self {
        let m = |a: f64, b: f64| a + (b - a) * t;
        Rgba(m(self.0, to.0), m(self.1, to.1), m(self.2, to.2), m(self.3, to.3))
    }
    fn ns(self) -> Retained<NSColor> {
        NSColor::colorWithSRGBRed_green_blue_alpha(self.0, self.1, self.2, self.3)
    }
}

struct Theme {
    panel: Rgba,
    edge: Rgba,
    card: Rgba,
    card_shadow: Rgba,
    well: Rgba,
    ink: Rgba,
    ink2: Rgba,
    hover: Rgba,
    pill: Rgba,
    pill_ink: Rgba,
    past: Rgba,
    rest: Rgba,
    thumb: Rgba,
    /// Share strip, largest app first; single-hue ramp.
    strip: [Rgba; 4],
}

const LIGHT: Theme = Theme {
    panel: hex(0xefeff1),
    edge: hex(0x000000).alpha(0.10),
    card: hex(0xffffff),
    card_shadow: hex(0x14161e).alpha(0.08),
    well: hex(0xececef),
    ink: hex(0x151517),
    ink2: hex(0x6a6a70),
    hover: hex(0xf3f3f5),
    pill: hex(0x151517),
    pill_ink: hex(0xffffff),
    past: hex(0xc3c3ca),
    rest: hex(0xdddde3),
    thumb: hex(0xa3a3ab),
    strip: [hex(0x1a5cc4), hex(0x337fe8), hex(0x5e9df1), hex(0x89b9f6)],
};

const DARK: Theme = Theme {
    panel: hex(0x1b1b1d),
    edge: hex(0xffffff).alpha(0.16),
    card: hex(0x2b2b2e),
    card_shadow: hex(0x000000).alpha(0.0),
    well: hex(0x1f1f21),
    ink: hex(0xf5f5f7),
    ink2: hex(0xa3a3aa),
    hover: hex(0x353539),
    pill: hex(0xf5f5f7),
    pill_ink: hex(0x151517),
    past: hex(0x5b5b62),
    rest: hex(0x434348),
    thumb: hex(0x85858d),
    strip: [hex(0x8cc0ff), hex(0x5a9ff5), hex(0x3b7fdb), hex(0x2c62ae)],
};

/// Meter gradient for a level: (dark end, light end).
fn level_colors(l: Level) -> (Rgba, Rgba) {
    match l {
        Level::Normal => (hex(0x1cc53c), hex(0x33e766)),
        Level::High => (hex(0xe2b008), hex(0xf2dc0c)),
        Level::Critical => (hex(0xe0393f), hex(0xff6f5c)),
    }
}

pub struct Scene<'a> {
    pub sys: &'a System,
    pub apps: &'a [App],
    pub icons: &'a HashMap<Pid, Retained<NSImage>>,
    pub sort: Sort,
    pub hot: Option<Hit>,
    pub pressed: bool,
    pub scroll: f64,
    /// Row offset (points from its final place) and strip weight for each app, in order.
    pub motion: &'a [(f64, f64)],
    pub dark: bool,
}

pub fn panel(s: &Scene) {
    let t = if s.dark { &DARK } else { &LIGHT };
    let lay = Layout { rows: s.apps.len() };

    let bounds = rect(0.0, 0.0, WIDTH, lay.height());
    fill(&round(bounds, 24.0), t.panel);
    let edge = round(rect(0.25, 0.25, WIDTH - 0.5, lay.height() - 0.5), 23.75);
    edge.setLineWidth(0.5);
    t.edge.ns().setStroke();
    edge.stroke();

    for r in [lay.cpu_card(), lay.ram_card(), lay.apps_card()] {
        shadowed(t.card_shadow, 1.5, 5.0, || fill(&round(r, 16.0), t.card));
    }

    cpu_card(s, t, lay);
    ram_card(s, t, lay);
    apps_card(s, t, lay);

    let q = lay.quit();
    let on = s.hot == Some(Hit::Quit);
    if on {
        fill(&round(q, 12.0), t.rest);
    }
    let ink = if on { t.ink } else { t.ink2 };
    let line = rect(lay.content_x(), q.origin.y, lay.content_w(), q.size.height);
    text("Quit maistat", line, 13.0, regular(), ink, Left);
    text("⌘Q", line, 13.0, regular(), ink, Right);
}

fn stat_text(t: &Theme, card: NSRect, pct: f64, level: Level, label: &str, detail: &str) {
    let (x, y, w) = (card.origin.x + 14.0, card.origin.y + 14.0, card.size.width - 28.0);
    let num = attributed(&format!("{pct:.0}"), 32.0, semibold(), t.ink, Left, false);
    let num_w = num.size().width;
    let base = y + 28.0; // shared baseline of number and unit
    draw_on_baseline(&num, x - 1.0, base, 32.0, semibold());
    let unit = attributed("%", 17.0, medium(), t.ink2, Left, false);
    draw_on_baseline(&unit, x + num_w + 1.0, base, 17.0, medium());

    let word = attributed(level.word(), 12.0, medium(), t.ink2, Right, false);
    let word_w = word.size().width.ceil();
    text(level.word(), rect(x, y, w, 16.0), 12.0, medium(), t.ink2, Right);
    let dot = rect(x + w - word_w - 12.0, y + 4.5, 7.0, 7.0);
    fill(&round(dot, 3.5), level_colors(level).0);

    let foot = rect(x, card.origin.y + 116.0, w, 16.0);
    text(label, foot, 12.0, semibold(), t.ink, Left);
    text(detail, foot, 12.0, regular(), t.ink2, Right);
}

fn cpu_card(s: &Scene, t: &Theme, lay: Layout) {
    let level = Level::cpu(s.sys.cpu);
    // Newest sample sits at the right edge; missing older ones stay as empty tracks.
    let skip = HIST - s.sys.hist.len().min(HIST);
    let sample = |i: usize| i.checked_sub(skip).and_then(|j| s.sys.hist.get(j)).copied();

    let detail = match s.hot {
        Some(Hit::Bar(i)) => match sample(i) {
            Some(v) if i == HIST - 1 => format!("Now {v:.0}%"),
            Some(v) => format!("{} s ago {v:.0}%", (HIST - 1 - i) * 2),
            None => "No data yet".into(),
        },
        _ => "Last 60 s".into(),
    };
    stat_text(t, lay.cpu_card(), s.sys.cpu, level, "CPU", &detail);

    for i in 0..HIST {
        let r = lay.bar(i);
        fill(&round(r, 1.25), t.well);
        if let Some(v) = sample(i) {
            let h = (v / 100.0 * r.size.height).clamp(3.0, r.size.height);
            let recent = ((i as f64 - (HIST as f64 - 11.0)) / 10.0).clamp(0.0, 1.0);
            let color = if s.hot == Some(Hit::Bar(i)) { t.ink } else { t.past.mix(level_colors(level).0, recent) };
            let bar = rect(r.origin.x, r.origin.y + r.size.height - h, r.size.width, h);
            fill(&round(bar, 1.25), color);
        }
    }
}

fn ram_card(s: &Scene, t: &Theme, lay: Layout) {
    let level = Level::ram(s.sys.ram);
    let gb = s.sys.total_mem as f64 / (1u64 << 30) as f64;
    let detail = format!("{:.1} / {gb:.0} GB", gb * s.sys.ram / 100.0);
    stat_text(t, lay.ram_card(), s.sys.ram, level, "RAM", &detail);

    // Filled block, divider, remaining block.
    let v = lay.viz(lay.ram_card());
    let (x, y, h) = (v.origin.x, v.origin.y, v.size.height);
    let used = ((v.size.width - 11.0) * (s.sys.ram / 100.0).clamp(0.0, 1.0)).max(6.0);
    let (a, b) = level_colors(level);

    let body = rect(x, y, used, h);
    let path = corners(body, 5.0, 12.0);
    shadowed(a.alpha(0.35), 3.0, 12.0, || fill(&path, a));
    NSGraphicsContext::saveGraphicsState_class();
    path.addClip();
    if let Some(g) = NSGradient::initWithStartingColor_endingColor(NSGradient::alloc(), &a.ns(), &b.ns()) {
        g.drawInRect_angle(body, 0.0);
    }
    let stripes = NSBezierPath::bezierPath();
    stripes.setLineWidth(1.5);
    let lean = h * 0.27;
    let mut sx = x - lean;
    while sx < x + used + lean {
        stripes.moveToPoint(NSPoint::new(sx, y));
        stripes.lineToPoint(NSPoint::new(sx + lean, y + h));
        sx += 6.5;
    }
    hex(0xffffff).alpha(0.22).ns().setStroke();
    stripes.stroke();
    NSGraphicsContext::restoreGraphicsState_class();

    let thumb = rect(x + used + 4.0, y + 5.0, 3.0, h - 10.0);
    fill(&round(thumb, 1.5), t.thumb.mix(a, 0.45));
    let rx = x + used + 11.0;
    let rest = rect(rx, y, (x + v.size.width - rx).max(0.0), h);
    if rest.size.width >= 1.0 {
        fill(&corners(rest, 12.0, 5.0), t.rest);
    }
}

fn apps_card(s: &Scene, t: &Theme, lay: Layout) {
    text("Open apps", lay.title(), 15.0, semibold(), t.ink, Left);

    fill(&round(lay.tabs(), 15.0), t.well);
    for (sort, label) in [(Sort::Ram, "RAM"), (Sort::Cpu, "CPU")] {
        let r = lay.tab(sort);
        let ink = if s.sort == sort {
            fill(&round(r, 12.0), t.pill);
            t.pill_ink
        } else if s.hot == Some(Hit::Tab(sort)) {
            t.ink
        } else {
            t.ink2
        };
        text(label, r, 12.0, semibold(), ink, Center);
    }

    let hot_pid = s.hot.and_then(Hit::pid);
    let strip = lay.strip();
    NSGraphicsContext::saveGraphicsState_class();
    round(strip, 9.0).addClip();
    let weights: Vec<f64> = s.motion.iter().map(|m| m.1).collect();
    if weights.iter().sum::<f64>() > 0.0 {
        let mut x = strip.origin.x;
        for (i, w) in strip_widths(&weights, strip.size.width, STRIP_GAP, STRIP_MIN).into_iter().enumerate() {
            let dim = hot_pid.is_some_and(|p| p != s.apps[i].pid);
            let c = t.strip[i.min(t.strip.len() - 1)].alpha(if dim { 0.28 } else { 1.0 });
            fill(&round(rect(x, strip.origin.y, w, strip.size.height), 2.0), c);
            x += w + STRIP_GAP;
        }
    } else {
        fill(&NSBezierPath::bezierPathWithRect(strip), t.well);
    }
    NSGraphicsContext::restoreGraphicsState_class();

    let (left, right) = caption(s.apps, s.sort, hot_pid);
    let c = lay.caption();
    let right_w = attributed(&right, 12.0, regular(), t.ink2, Right, true).size().width.ceil();
    text(&left, rect(c.origin.x, c.origin.y, c.size.width - right_w - 12.0, 16.0), 12.0, regular(), t.ink2, Left);
    digits(&right, c, 12.0, regular(), t.ink2);

    let list = lay.list();
    NSGraphicsContext::saveGraphicsState_class();
    round(list, 10.0).addClip();
    for (i, a) in s.apps.iter().enumerate() {
        let y = list.origin.y + i as f64 * ROW_H - s.scroll + s.motion[i].0;
        if y > list.origin.y + list.size.height || y + ROW_H < list.origin.y {
            continue;
        }
        let row = rect(list.origin.x, y, list.size.width, ROW_H);
        if hot_pid == Some(a.pid) {
            let down = s.pressed && matches!(s.hot, Some(Hit::Row(_)));
            fill(&round(row, 10.0), if down { t.rest } else { t.hover });
        }
        let (x, w) = (lay.content_x(), lay.content_w());
        if let Some(icon) = s.icons.get(&a.pid) {
            unsafe {
                icon.drawInRect_fromRect_operation_fraction_respectFlipped_hints(
                    rect(x, y + 7.0, 22.0, 22.0),
                    NSRect::ZERO,
                    NSCompositingOperation::SourceOver,
                    1.0,
                    true,
                    None,
                )
            };
        }
        // Columns: icon 22, name, CPU 54, RAM 64, with 9 pt between.
        let name_w = w - 22.0 - 54.0 - 64.0 - 27.0;
        text(&a.name, rect(x + 31.0, y, name_w, ROW_H), 13.0, regular(), t.ink, Left);
        let style = |on: bool| if on { (semibold(), t.ink) } else { (regular(), t.ink2) };
        let (cw, cc) = style(s.sort == Sort::Cpu);
        digits(&a.cpu_text(), rect(x + w - 64.0 - 9.0 - 58.0, y, 58.0, ROW_H), 13.0, cw, cc);
        let (mw, mc) = style(s.sort == Sort::Ram);
        digits(&fmt_mem(a.mem), rect(x + w - 68.0, y, 68.0, ROW_H), 13.0, mw, mc);
    }
    NSGraphicsContext::restoreGraphicsState_class();
}

// ---- primitives ----

fn regular() -> NSFontWeight {
    unsafe { NSFontWeightRegular }
}
fn medium() -> NSFontWeight {
    unsafe { NSFontWeightMedium }
}
fn semibold() -> NSFontWeight {
    unsafe { NSFontWeightSemibold }
}

#[derive(Clone, Copy)]
enum Align {
    Left,
    Center,
    Right,
}
use Align::{Center, Left, Right};

fn font(size: f64, weight: NSFontWeight, mono: bool) -> Retained<NSFont> {
    if mono {
        NSFont::monospacedDigitSystemFontOfSize_weight(size, weight)
    } else {
        NSFont::systemFontOfSize_weight(size, weight)
    }
}

fn attributed(s: &str, size: f64, weight: NSFontWeight, c: Rgba, align: Align, mono: bool) -> Retained<NSAttributedString> {
    let style = NSMutableParagraphStyle::new();
    style.setAlignment(match align {
        Left => NSTextAlignment::Left,
        Center => NSTextAlignment::Center,
        Right => NSTextAlignment::Right,
    });
    style.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    let (font, color) = (font(size, weight, mono), c.ns());
    unsafe {
        let keys: [&NSAttributedStringKey; 3] =
            [NSFontAttributeName, NSForegroundColorAttributeName, NSParagraphStyleAttributeName];
        let vals: [&AnyObject; 3] = [&font, &color, &style];
        NSAttributedString::new_with_attributes(&NSString::from_str(s), &NSDictionary::from_slices(&keys, &vals))
    }
}

/// One line, vertically centered in `r`, truncated with an ellipsis if too long.
fn draw_line(a: &NSAttributedString, r: NSRect) {
    let h = a.size().height;
    a.drawInRect(rect(r.origin.x, r.origin.y + (r.size.height - h) / 2.0, r.size.width, h));
}
fn text(s: &str, r: NSRect, size: f64, weight: NSFontWeight, c: Rgba, align: Align) {
    draw_line(&attributed(s, size, weight, c, align, false), r);
}
/// Right-aligned with fixed-width digits, for columns.
fn digits(s: &str, r: NSRect, size: f64, weight: NSFontWeight, c: Rgba) {
    draw_line(&attributed(s, size, weight, c, Right, true), r);
}
fn draw_on_baseline(a: &NSAttributedString, x: f64, baseline: f64, size: f64, weight: NSFontWeight) {
    a.drawAtPoint(NSPoint::new(x, baseline - font(size, weight, false).ascender()));
}

fn fill(p: &NSBezierPath, c: Rgba) {
    c.ns().setFill();
    p.fill();
}

fn round(r: NSRect, radius: f64) -> Retained<NSBezierPath> {
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r, radius, radius)
}

/// Rounded rect whose left and right corners have different radii.
fn corners(r: NSRect, left: f64, right: f64) -> Retained<NSBezierPath> {
    let half = r.size.width / 2.0;
    let (left, right) = (left.min(half), right.min(half));
    let (x0, y0) = (r.origin.x, r.origin.y);
    let (x1, y1) = (x0 + r.size.width, y0 + r.size.height);
    let p = NSPoint::new;
    let path = NSBezierPath::bezierPath();
    path.moveToPoint(p(x0 + left, y0));
    path.appendBezierPathWithArcFromPoint_toPoint_radius(p(x1, y0), p(x1, y1), right);
    path.appendBezierPathWithArcFromPoint_toPoint_radius(p(x1, y1), p(x0, y1), right);
    path.appendBezierPathWithArcFromPoint_toPoint_radius(p(x0, y1), p(x0, y0), left);
    path.appendBezierPathWithArcFromPoint_toPoint_radius(p(x0, y0), p(x1, y0), left);
    path.closePath();
    path
}

/// Shadow offsets ignore view flipping, so negative y is down.
fn shadowed(c: Rgba, dy: f64, blur: f64, draw: impl FnOnce()) {
    NSGraphicsContext::saveGraphicsState_class();
    let sh = NSShadow::new();
    sh.setShadowColor(Some(&c.ns()));
    sh.setShadowOffset(NSSize::new(0.0, -dy));
    sh.setShadowBlurRadius(blur);
    sh.set();
    draw();
    NSGraphicsContext::restoreGraphicsState_class();
}
