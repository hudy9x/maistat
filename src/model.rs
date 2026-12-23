//! Panel state, geometry and hit-testing. No drawing, no AppKit views.

use std::cmp::Ordering;

use objc2_foundation::{NSPoint, NSRect, NSSize};

use crate::procs::fmt_mem;

pub type Pid = libc::pid_t;

/// CPU history length: one sample per status tick (2 s), so 60 s.
pub const HIST: usize = 30;

pub const WIDTH: f64 = 350.0;
const PAD: f64 = 10.0;
const GAP: f64 = 8.0;
const CARD_PAD: f64 = 14.0;
const STAT_W: f64 = (WIDTH - PAD * 2.0 - GAP) / 2.0;
const STAT_H: f64 = 146.0;
const VIZ_H: f64 = 44.0;
const APPS_Y: f64 = PAD + STAT_H + GAP;
const LIST_Y: f64 = APPS_Y + 114.0;
pub const ROW_H: f64 = 36.0;
/// Six rows, then a cut-off seventh so it is obvious there is more to scroll.
const LIST_MAX_H: f64 = 236.0;
const BAR_PITCH: f64 = 4.5;
const BAR_W: f64 = 2.5;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sort {
    Ram,
    Cpu,
}

/// Something under the pointer (or keyboard focus).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    Tab(Sort),
    Row(Pid),
    Segment(Pid),
    Bar(usize),
    Quit,
}

impl Hit {
    pub fn pid(self) -> Option<Pid> {
        match self {
            Hit::Row(p) | Hit::Segment(p) => Some(p),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Normal,
    High,
    Critical,
}

impl Level {
    pub fn cpu(pct: f64) -> Self {
        Self::of(pct, 60.0, 85.0)
    }
    pub fn ram(pct: f64) -> Self {
        Self::of(pct, 70.0, 90.0)
    }
    fn of(pct: f64, high: f64, critical: f64) -> Self {
        if pct >= critical {
            Level::Critical
        } else if pct >= high {
            Level::High
        } else {
            Level::Normal
        }
    }
    pub fn word(self) -> &'static str {
        match self {
            Level::Normal => "Normal",
            Level::High => "High",
            Level::Critical => "Critical",
        }
    }
}

/// Whole-machine numbers, sampled by the status item whether or not the panel is open.
#[derive(Default, Clone)]
pub struct System {
    pub cpu: f64,
    pub ram: f64,
    pub total_mem: u64,
    /// Oldest first, at most `HIST` entries.
    pub hist: Vec<f64>,
}

impl System {
    pub fn push_cpu(&mut self, pct: f64) {
        self.cpu = pct;
        if self.hist.len() == HIST {
            self.hist.remove(0);
        }
        self.hist.push(pct);
    }
}

#[derive(Clone, Debug)]
pub struct App {
    pub pid: Pid,
    pub name: String,
    /// None until a second sample exists.
    pub cpu: Option<f64>,
    pub mem: u64,
}

impl App {
    pub fn value(&self, sort: Sort) -> f64 {
        match sort {
            Sort::Ram => self.mem as f64,
            Sort::Cpu => self.cpu.unwrap_or(0.0),
        }
    }
    pub fn cpu_text(&self) -> String {
        // Past 1000% (10+ full cores) the decimal no longer fits, or matters.
        self.cpu.map_or_else(|| "…".into(), |c| if c >= 1000.0 { format!("{c:.0}%") } else { format!("{c:.1}%") })
    }
}

/// Sort by the chosen metric. With `keep` (the current on-screen order) known apps
/// hold their place and new ones go last, so rows don't move under the pointer.
pub fn order(apps: &mut [App], sort: Sort, keep: Option<&[Pid]>) {
    let by_value = |a: &App, b: &App| {
        b.value(sort)
            .partial_cmp(&a.value(sort))
            .unwrap_or(Ordering::Equal)
            .then(b.mem.cmp(&a.mem))
            .then(a.pid.cmp(&b.pid))
    };
    match keep {
        None => apps.sort_by(by_value),
        Some(keep) => {
            let pos = |a: &App| keep.iter().position(|&p| p == a.pid).unwrap_or(usize::MAX);
            apps.sort_by(|a, b| pos(a).cmp(&pos(b)).then_with(|| by_value(a, b)));
        }
    }
}

/// Text under the share strip: (left, right).
pub fn caption(apps: &[App], sort: Sort, hot: Option<Pid>) -> (String, String) {
    let sum: f64 = apps.iter().map(|a| a.value(sort)).sum();
    let ready = sort == Sort::Ram || apps.iter().any(|a| a.cpu.is_some());
    let total = match sort {
        _ if !ready => "…".to_string(),
        Sort::Ram => fmt_mem(sum as u64),
        Sort::Cpu => format!("{sum:.1}%"),
    };
    if let Some(a) = hot.and_then(|p| apps.iter().find(|a| a.pid == p)) {
        let share = if sum > 0.0 { a.value(sort) / sum * 100.0 } else { 0.0 };
        let right = if ready { format!("{share:.0}% of {total}") } else { total };
        return (a.name.clone(), right);
    }
    let n = apps.len();
    let core = if sort == Sort::Cpu { " (100% = 1 core)" } else { "" };
    (format!("Total, {n} app{}{core}", if n == 1 { "" } else { "s" }), total)
}

/// Widths proportional to `weights`, filling `total` with `gap` between, none below `min`.
pub fn strip_widths(weights: &[f64], total: f64, gap: f64, min: f64) -> Vec<f64> {
    let n = weights.len();
    if n == 0 {
        return vec![];
    }
    let avail = (total - gap * (n - 1) as f64).max(0.0);
    if avail <= min * n as f64 {
        return vec![avail / n as f64; n];
    }
    let mut small = vec![false; n];
    loop {
        let fixed = small.iter().filter(|&&s| s).count() as f64 * min;
        let sum: f64 = weights.iter().zip(&small).filter(|(_, s)| !**s).map(|(w, _)| w).sum();
        let width = |i: usize| match small[i] {
            true => min,
            false if sum > 0.0 => weights[i] / sum * (avail - fixed),
            false => avail / n as f64,
        };
        match (0..n).find(|&i| !small[i] && width(i) < min) {
            Some(i) => small[i] = true,
            None => return (0..n).map(width).collect(),
        }
    }
}

pub const STRIP_GAP: f64 = 2.0;
pub const STRIP_MIN: f64 = 3.0;

pub fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

pub fn contains(r: NSRect, p: NSPoint) -> bool {
    p.x >= r.origin.x
        && p.x < r.origin.x + r.size.width
        && p.y >= r.origin.y
        && p.y < r.origin.y + r.size.height
}

/// Everything is laid out top-down in a flipped view.
#[derive(Clone, Copy)]
pub struct Layout {
    pub rows: usize,
}

impl Layout {
    pub fn list_h(self) -> f64 {
        (self.rows as f64 * ROW_H).min(LIST_MAX_H)
    }
    pub fn max_scroll(self) -> f64 {
        self.rows as f64 * ROW_H - self.list_h()
    }
    pub fn height(self) -> f64 {
        let q = self.quit();
        q.origin.y + q.size.height + 6.0
    }
    pub fn cpu_card(self) -> NSRect {
        rect(PAD, PAD, STAT_W, STAT_H)
    }
    pub fn ram_card(self) -> NSRect {
        rect(PAD + STAT_W + GAP, PAD, STAT_W, STAT_H)
    }
    /// Drawing area for the bars / meter inside a stat card.
    pub fn viz(self, card: NSRect) -> NSRect {
        rect(card.origin.x + CARD_PAD, card.origin.y + 60.0, STAT_W - CARD_PAD * 2.0, VIZ_H)
    }
    pub fn bar(self, i: usize) -> NSRect {
        let v = self.viz(self.cpu_card());
        rect(v.origin.x + i as f64 * BAR_PITCH, v.origin.y, BAR_W, VIZ_H)
    }
    pub fn apps_card(self) -> NSRect {
        rect(PAD, APPS_Y, WIDTH - PAD * 2.0, LIST_Y - APPS_Y + self.list_h() + 6.0)
    }
    /// Text column shared by title, strip, caption, rows and footer.
    pub fn content_x(self) -> f64 {
        PAD + CARD_PAD
    }
    pub fn content_w(self) -> f64 {
        WIDTH - self.content_x() * 2.0
    }
    pub fn title(self) -> NSRect {
        rect(self.content_x(), APPS_Y + 12.0, 170.0, 30.0)
    }
    pub fn tabs(self) -> NSRect {
        rect(WIDTH - PAD - 12.0 - 112.0, APPS_Y + 12.0, 112.0, 30.0)
    }
    pub fn tab(self, sort: Sort) -> NSRect {
        let t = self.tabs();
        let x = t.origin.x + 3.0 + if sort == Sort::Cpu { 53.0 } else { 0.0 };
        rect(x, t.origin.y + 3.0, 53.0, 24.0)
    }
    pub fn strip(self) -> NSRect {
        rect(self.content_x(), APPS_Y + 54.0, self.content_w(), 28.0)
    }
    pub fn caption(self) -> NSRect {
        rect(self.content_x(), APPS_Y + 90.0, self.content_w(), 16.0)
    }
    pub fn list(self) -> NSRect {
        rect(PAD + 6.0, LIST_Y, WIDTH - (PAD + 6.0) * 2.0, self.list_h())
    }
    pub fn quit(self) -> NSRect {
        let a = self.apps_card();
        rect(PAD, a.origin.y + a.size.height + 6.0, a.size.width, 32.0)
    }

    pub fn hit(self, p: NSPoint, apps: &[App], sort: Sort, scroll: f64) -> Option<Hit> {
        for s in [Sort::Ram, Sort::Cpu] {
            if contains(self.tab(s), p) {
                return Some(Hit::Tab(s));
            }
        }
        if contains(self.quit(), p) {
            return Some(Hit::Quit);
        }
        if contains(self.list(), p) {
            let i = ((p.y - LIST_Y + scroll) / ROW_H) as usize;
            return apps.get(i).map(|a| Hit::Row(a.pid));
        }
        let strip = self.strip();
        if contains(strip, p) {
            let weights: Vec<f64> = apps.iter().map(|a| a.value(sort)).collect();
            if weights.iter().sum::<f64>() <= 0.0 {
                return None;
            }
            let mut x = strip.origin.x;
            for (a, w) in apps.iter().zip(strip_widths(&weights, strip.size.width, STRIP_GAP, STRIP_MIN)) {
                x += w + STRIP_GAP;
                if p.x < x {
                    return Some(Hit::Segment(a.pid));
                }
            }
            return None;
        }
        let viz = self.viz(self.cpu_card());
        if contains(viz, p) {
            return Some(Hit::Bar((((p.x - viz.origin.x) / BAR_PITCH) as usize).min(HIST - 1)));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(pid: Pid, cpu: f64, mem: u64) -> App {
        App { pid, name: format!("app{pid}"), cpu: Some(cpu), mem }
    }
    fn pids(apps: &[App]) -> Vec<Pid> {
        apps.iter().map(|a| a.pid).collect()
    }

    #[test]
    fn sorts_by_metric_and_holds_order_when_asked() {
        let mut v = vec![app(1, 5.0, 10), app(2, 1.0, 30), app(3, 9.0, 20)];
        order(&mut v, Sort::Ram, None);
        assert_eq!(pids(&v), [2, 3, 1]);
        order(&mut v, Sort::Cpu, None);
        assert_eq!(pids(&v), [3, 1, 2]);
        // 9 is new: known rows stay put, it goes last even though it is the largest.
        v.insert(0, app(9, 99.0, 99));
        order(&mut v, Sort::Cpu, Some(&[2, 1, 3]));
        assert_eq!(pids(&v), [2, 1, 3, 9]);
    }

    #[test]
    fn strip_fills_width_and_respects_minimum() {
        for weights in [vec![100.0, 50.0, 0.1, 0.0], vec![0.0; 3], vec![1.0; 200], vec![7.0]] {
            let gap = STRIP_GAP.min(302.0 / weights.len() as f64 / 2.0);
            let w = strip_widths(&weights, 302.0, gap, STRIP_MIN);
            let sum: f64 = w.iter().sum::<f64>() + gap * (w.len() - 1) as f64;
            assert!((sum - 302.0).abs() < 1e-6, "{sum}");
        }
        assert!(strip_widths(&[100.0, 0.1], 302.0, 2.0, 3.0)[1] >= 3.0);
        assert!(strip_widths(&[], 302.0, 2.0, 3.0).is_empty());
    }

    #[test]
    fn levels() {
        assert_eq!(Level::ram(69.9), Level::Normal);
        assert_eq!(Level::ram(80.0), Level::High);
        assert_eq!(Level::cpu(85.0), Level::Critical);
    }

    #[test]
    fn captions() {
        let v = vec![app(1, 25.0, 3 << 30), app(2, 75.0, 1 << 30)];
        assert_eq!(caption(&v, Sort::Ram, None), ("Total, 2 apps".into(), "4.00 GB".into()));
        assert_eq!(caption(&v, Sort::Ram, Some(1)), ("app1".into(), "75% of 4.00 GB".into()));
        assert_eq!(caption(&v[..1], Sort::Cpu, None).0, "Total, 1 app (100% = 1 core)");
    }

    #[test]
    fn hit_testing_follows_scroll() {
        let v: Vec<App> = (0..14).map(|i| app(i, 1.0, 100)).collect();
        let l = Layout { rows: v.len() };
        let list = l.list();
        let p = NSPoint::new(100.0, list.origin.y + 5.0);
        assert_eq!(l.hit(p, &v, Sort::Ram, 0.0), Some(Hit::Row(0)));
        assert_eq!(l.hit(p, &v, Sort::Ram, ROW_H * 2.0), Some(Hit::Row(2)));
        // Clipped rows must not be clickable through the footer.
        let q = l.quit();
        let p = NSPoint::new(100.0, q.origin.y + 4.0);
        assert_eq!(l.hit(p, &v, Sort::Ram, 0.0), Some(Hit::Quit));
        assert_eq!(l.hit(NSPoint::new(1.0, 1.0), &v, Sort::Ram, 0.0), None);
    }

    #[test]
    fn bars_end_flush_with_the_card_text() {
        let l = Layout { rows: 1 };
        let (v, b) = (l.viz(l.cpu_card()), l.bar(HIST - 1));
        assert!((b.origin.x + b.size.width - v.origin.x - v.size.width).abs() < 1e-6);
    }

    #[test]
    fn history_is_bounded() {
        let mut s = System::default();
        (0..50).for_each(|i| s.push_cpu(i as f64));
        assert_eq!((s.hist.len(), s.hist[0], s.cpu), (HIST, 20.0, 49.0));
    }
}
