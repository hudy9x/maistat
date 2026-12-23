//! The panel's single custom view: holds what is on screen, turns pointer, scroll,
//! keyboard and VoiceOver input into `Action`s.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::ptr::NonNull;
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol};
use objc2::{define_class, msg_send, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityButtonRole, NSAccessibilityElement, NSAppearanceCustomization,
    NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSEvent, NSEventModifierFlags, NSImage,
    NSTrackingArea, NSTrackingAreaOptions, NSView, NSWorkspace,
};
use objc2_foundation::{NSArray, NSPoint, NSRect, NSRunLoop, NSRunLoopCommonModes, NSString, NSTimer};

use crate::draw;
use crate::model::*;
use crate::procs::fmt_mem;

const MOTION: Duration = Duration::from_millis(240);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Activate(Pid),
    Close,
    Quit,
}

struct Motion {
    start: Instant,
    /// Where each row was drawn and its strip share when the change happened.
    from: HashMap<Pid, (f64, f64)>,
}

struct State {
    sys: System,
    apps: Vec<App>,
    icons: HashMap<Pid, Retained<NSImage>>,
    sort: Sort,
    hot: Option<Hit>,
    pressed: Option<Hit>,
    scroll: f64,
    motion: Option<Motion>,
}

impl State {
    fn layout(&self) -> Layout {
        Layout { rows: self.apps.len() }
    }

    /// Per app: row offset from its final position, and strip weight.
    fn frame(&self) -> Vec<(f64, f64)> {
        let sum: f64 = self.apps.iter().map(|a| a.value(self.sort)).sum();
        let left = self.motion.as_ref().map_or(0.0, |m| {
            let t = (m.start.elapsed().as_secs_f64() / MOTION.as_secs_f64()).min(1.0);
            (1.0 - t).powi(3) // ease-out
        });
        self.apps
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let share = if sum > 0.0 { a.value(self.sort) / sum } else { 0.0 };
                let y = i as f64 * ROW_H;
                match self.motion.as_ref().and_then(|m| m.from.get(&a.pid)) {
                    Some(&(y0, s0)) => ((y0 - y) * left, share + (s0 - share) * left),
                    None => (0.0, share),
                }
            })
            .collect()
    }

    fn positions(&self) -> HashMap<Pid, (f64, f64)> {
        let frame = self.frame();
        self.apps
            .iter()
            .enumerate()
            .map(|(i, a)| (a.pid, (i as f64 * ROW_H + frame[i].0, frame[i].1)))
            .collect()
    }
}

pub struct Ivars {
    state: RefCell<State>,
    on_action: OnceCell<Box<dyn Fn(Action)>>,
    animating: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "MaistatPanelView"]
    #[ivars = Ivars]
    pub struct PanelView;

    unsafe impl NSObjectProtocol for PanelView {}

    impl PanelView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _e: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let st = self.ivars().state.borrow();
            draw::panel(&draw::Scene {
                sys: &st.sys,
                apps: &st.apps,
                icons: &st.icons,
                sort: st.sort,
                hot: st.hot,
                pressed: st.pressed.is_some(),
                scroll: st.scroll,
                motion: &st.frame(),
                dark: self.is_dark(),
            });
        }

        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn appearance_changed(&self) {
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, e: &NSEvent) {
            self.set_hot(self.hit(e));
        }
        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, e: &NSEvent) {
            self.set_hot(self.hit(e));
        }
        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _e: &NSEvent) {
            self.set_hot(None);
        }
        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, e: &NSEvent) {
            self.set_hot(self.hit(e));
        }
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            let hit = self.hit(e);
            {
                let mut st = self.ivars().state.borrow_mut();
                st.hot = hit;
                st.pressed = hit;
            }
            self.setNeedsDisplay(true);
        }
        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, e: &NSEvent) {
            let hit = self.hit(e);
            let pressed = self.ivars().state.borrow_mut().pressed.take();
            self.setNeedsDisplay(true);
            if let (Some(h), true) = (hit, hit == pressed) {
                self.perform(h);
            }
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, e: &NSEvent) {
            let step = if e.hasPreciseScrollingDeltas() { 1.0 } else { 12.0 };
            {
                let mut st = self.ivars().state.borrow_mut();
                let max = st.layout().max_scroll();
                st.scroll = (st.scroll - e.scrollingDeltaY() * step).clamp(0.0, max);
            }
            self.set_hot(self.hit(e));
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, e: &NSEvent) {
            match e.keyCode() {
                126 => self.step(-1),
                125 => self.step(1),
                123 => self.set_sort(Sort::Ram),
                124 => self.set_sort(Sort::Cpu),
                36 | 49 | 76 => {
                    let hot = self.ivars().state.borrow().hot;
                    if let Some(h) = hot {
                        self.perform(h);
                    }
                }
                53 => self.act(Action::Close),
                _ => {}
            }
        }

        // No main menu in an accessory app, so ⌘Q has to be caught here.
        #[unsafe(method(performKeyEquivalent:))]
        fn key_equivalent(&self, e: &NSEvent) -> bool {
            let cmd = e.modifierFlags().contains(NSEventModifierFlags::Command);
            let q = e.charactersIgnoringModifiers().is_some_and(|c| c.to_string().eq_ignore_ascii_case("q"));
            if cmd && q {
                self.act(Action::Quit);
            }
            cmd && q
        }

        #[unsafe(method_id(accessibilityChildren))]
        fn ax_children(&self) -> Option<Retained<NSArray>> {
            Some(self.build_ax())
        }
    }
);

impl PanelView {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            state: RefCell::new(State {
                sys: System::default(),
                apps: vec![],
                icons: HashMap::new(),
                sort: Sort::Ram,
                hot: None,
                pressed: None,
                scroll: 0.0,
                motion: None,
            }),
            on_action: OnceCell::new(),
            animating: Cell::new(false),
        });
        let frame = rect(0.0, 0.0, WIDTH, Layout { rows: 0 }.height());
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                NSRect::ZERO,
                NSTrackingAreaOptions::MouseMoved
                    | NSTrackingAreaOptions::MouseEnteredAndExited
                    | NSTrackingAreaOptions::ActiveAlways
                    | NSTrackingAreaOptions::InVisibleRect,
                Some(&this),
                None,
            )
        };
        this.addTrackingArea(&area);
        this
    }

    pub fn on_action(&self, f: impl Fn(Action) + 'static) {
        let _ = self.ivars().on_action.set(Box::new(f));
    }

    /// Forget transient state from the last time the panel was open.
    pub fn reset(&self) {
        let mut st = self.ivars().state.borrow_mut();
        st.hot = None;
        st.pressed = None;
        st.scroll = 0.0;
        st.motion = None;
        st.apps.clear();
        st.icons.clear();
    }

    pub fn set_system(&self, sys: System) {
        self.ivars().state.borrow_mut().sys = sys;
        // This runs every tick, and AppKit would redraw even a hidden window.
        if self.window().is_some_and(|w| w.isVisible()) {
            self.setNeedsDisplay(true);
        }
    }

    /// Apps whose icon has not been loaded yet.
    pub fn needs_icon(&self, pid: Pid) -> bool {
        !self.ivars().state.borrow().icons.contains_key(&pid)
    }

    pub fn set_apps(&self, mut apps: Vec<App>, icons: Vec<(Pid, Retained<NSImage>)>) {
        let moved = {
            let mut st = self.ivars().state.borrow_mut();
            let before: Vec<Pid> = st.apps.iter().map(|a| a.pid).collect();
            let from = st.positions();
            let hold = st.hot.is_some_and(|h| h.pid().is_some());
            order(&mut apps, st.sort, hold.then_some(&before));
            let moved = !before.is_empty() && before.iter().ne(apps.iter().map(|a| &a.pid));
            st.icons.extend(icons);
            st.icons.retain(|p, _| apps.iter().any(|a| a.pid == *p));
            st.apps = apps;
            st.scroll = st.scroll.min(st.layout().max_scroll());
            if moved {
                st.motion = Some(Motion { start: Instant::now(), from });
            }
            moved
        };
        self.refresh(moved);
    }

    pub fn content_height(&self) -> f64 {
        self.ivars().state.borrow().layout().height()
    }

    fn set_sort(&self, sort: Sort) {
        {
            let mut st = self.ivars().state.borrow_mut();
            if st.sort == sort {
                return;
            }
            let from = st.positions();
            st.sort = sort;
            st.scroll = 0.0;
            order(&mut st.apps, sort, None);
            st.motion = Some(Motion { start: Instant::now(), from });
        }
        self.refresh(true);
    }

    /// Switch tab with no animation, for snapshots.
    #[cfg(debug_assertions)]
    pub fn debug_sort(&self, sort: Sort) {
        self.set_sort(sort);
        self.ivars().state.borrow_mut().motion = None;
    }

    fn refresh(&self, animate: bool) {
        self.setNeedsDisplay(true);
        if !animate {
            return;
        }
        if NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion() {
            self.ivars().state.borrow_mut().motion = None;
            return;
        }
        if self.ivars().animating.replace(true) {
            return; // the running timer picks up the new motion
        }
        let this = self.retain();
        let block = RcBlock::new(move |timer: NonNull<NSTimer>| {
            this.setNeedsDisplay(true);
            let mut st = this.ivars().state.borrow_mut();
            if st.motion.as_ref().is_none_or(|m| m.start.elapsed() >= MOTION) {
                st.motion = None;
                this.ivars().animating.set(false);
                unsafe { timer.as_ref() }.invalidate();
            }
        });
        unsafe {
            let timer = NSTimer::timerWithTimeInterval_repeats_block(1.0 / 60.0, true, &block);
            NSRunLoop::currentRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
        }
    }

    fn is_dark(&self) -> bool {
        unsafe {
            let names = NSArray::from_slice(&[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]);
            self.effectiveAppearance()
                .bestMatchFromAppearancesWithNames(&names)
                .is_some_and(|n| &*n == NSAppearanceNameDarkAqua)
        }
    }

    fn hit(&self, e: &NSEvent) -> Option<Hit> {
        let p: NSPoint = self.convertPoint_fromView(e.locationInWindow(), None);
        let st = self.ivars().state.borrow();
        st.layout().hit(p, &st.apps, st.sort, st.scroll)
    }

    pub fn set_hot(&self, hot: Option<Hit>) {
        if std::mem::replace(&mut self.ivars().state.borrow_mut().hot, hot) != hot {
            self.setNeedsDisplay(true);
        }
    }

    /// Arrow keys: move the highlighted row and keep it in view.
    fn step(&self, by: isize) {
        {
            let mut st = self.ivars().state.borrow_mut();
            if st.apps.is_empty() {
                return;
            }
            let last = st.apps.len() - 1;
            let cur = st.hot.and_then(Hit::pid).and_then(|p| st.apps.iter().position(|a| a.pid == p));
            let i = match cur {
                Some(i) => i.saturating_add_signed(by).min(last),
                None if by > 0 => 0,
                None => last,
            };
            st.hot = Some(Hit::Row(st.apps[i].pid));
            let (top, view) = (i as f64 * ROW_H, st.layout().list_h());
            st.scroll = st.scroll.clamp((top + ROW_H - view).max(0.0), top.max(0.0));
        }
        self.setNeedsDisplay(true);
    }

    fn perform(&self, hit: Hit) {
        match hit {
            Hit::Tab(s) => self.set_sort(s),
            Hit::Row(p) | Hit::Segment(p) => self.act(Action::Activate(p)),
            Hit::Quit => self.act(Action::Quit),
            Hit::Bar(_) => {}
        }
    }

    fn act(&self, a: Action) {
        if let Some(f) = self.ivars().on_action.get() {
            f(a);
        }
    }

    // ---- VoiceOver: the view is one drawing, so describe its parts by hand ----

    fn build_ax(&self) -> Retained<NSArray> {
        let st = self.ivars().state.borrow();
        let lay = st.layout();
        let mut items: Vec<(NSRect, String, Option<Hit>)> = vec![
            (lay.cpu_card(), format!("CPU {:.0}%, {}", st.sys.cpu, Level::cpu(st.sys.cpu).word()), None),
            (lay.ram_card(), format!("RAM {:.0}%, {}", st.sys.ram, Level::ram(st.sys.ram).word()), None),
        ];
        for (s, name) in [(Sort::Ram, "RAM"), (Sort::Cpu, "CPU")] {
            let on = if st.sort == s { ", selected" } else { "" };
            items.push((lay.tab(s), format!("Sort by {name}{on}"), Some(Hit::Tab(s))));
        }
        let list = lay.list();
        for (i, a) in st.apps.iter().enumerate() {
            let r = rect(list.origin.x, list.origin.y + i as f64 * ROW_H - st.scroll, list.size.width, ROW_H);
            let label = format!("{}, CPU {}, RAM {}", a.name, a.cpu_text(), fmt_mem(a.mem));
            items.push((r, label, Some(Hit::Row(a.pid))));
        }
        items.push((lay.quit(), "Quit maistat".into(), Some(Hit::Quit)));

        let els: Vec<Retained<AnyObject>> = items
            .into_iter()
            .map(|(r, label, hit)| {
                let el = AxItem::new(self.retain(), hit);
                let in_window = self.convertRect_toView(r, None);
                if let Some(w) = self.window() {
                    el.setAccessibilityFrame(w.convertRectToScreen(in_window));
                }
                el.setAccessibilityLabel(Some(&NSString::from_str(&label)));
                unsafe {
                    let role = if hit.is_some() { NSAccessibilityButtonRole } else { objc2_app_kit::NSAccessibilityStaticTextRole };
                    el.setAccessibilityRole(Some(role));
                    el.setAccessibilityParent(Some(self));
                }
                Retained::into_super(Retained::into_super(Retained::into_super(el)))
            })
            .collect();
        NSArray::from_retained_slice(&els)
    }
}

pub struct AxIvars {
    view: Retained<PanelView>,
    hit: Option<Hit>,
}

define_class!(
    #[unsafe(super(NSAccessibilityElement))]
    #[thread_kind = MainThreadOnly]
    #[name = "MaistatAxItem"]
    #[ivars = AxIvars]
    struct AxItem;

    impl AxItem {
        #[unsafe(method(accessibilityPerformPress))]
        fn press(&self) -> bool {
            if let Some(h) = self.ivars().hit {
                self.ivars().view.perform(h);
            }
            self.ivars().hit.is_some()
        }
    }
);

impl AxItem {
    fn new(view: Retained<PanelView>, hit: Option<Hit>) -> Retained<Self> {
        let this = Self::alloc(view.mtm()).set_ivars(AxIvars { view, hit });
        unsafe { msg_send![super(this), init] }
    }
}
