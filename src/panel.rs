//! The floating window under the status item: opens, places, refreshes and closes it.
//! Per-process sampling only runs while it is open.

use std::cell::{Cell, RefCell};
use std::ptr::NonNull;
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions, NSApplicationActivationPolicy, NSBackingStoreType,
    NSColor, NSEvent, NSEventMask, NSPanel, NSPopUpMenuWindowLevel, NSRunningApplication,
    NSStatusBarButton, NSWindowAnimationBehavior, NSWindowCollectionBehavior, NSWindowDelegate,
    NSWindowStyleMask, NSWorkspace, NSWorkspaceOpenConfiguration,
};
use objc2_foundation::{NSDate, NSNotification, NSRunLoop, NSRunLoopCommonModes, NSTimer};

use crate::model::{rect, App, System, WIDTH};
use crate::procs::{self, Snapshot};
use crate::view::{Action, PanelView};

const REFRESH_SECS: f64 = 1.5;
unsafe extern "C" {
    /// Returns free heap pages to the system (null = every zone).
    fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
}

/// CPU needs two samples; take the second one quickly after opening.
const FIRST_REFRESH_SECS: f64 = 0.4;

define_class!(
    // Borderless windows refuse key status by default; it is needed for Esc, arrows and ⌘Q.
    #[unsafe(super(NSPanel))]
    #[thread_kind = MainThreadOnly]
    #[name = "MaistatPanel"]
    pub struct KeyPanel;

    impl KeyPanel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            true
        }
    }
);

impl KeyPanel {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        let p: Retained<Self> = unsafe {
            msg_send![
                super(this),
                initWithContentRect: rect(0.0, 0.0, WIDTH, 100.0),
                styleMask: NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
                backing: NSBackingStoreType::Buffered,
                defer: true,
            ]
        };
        unsafe { p.setReleasedWhenClosed(false) };
        p.setLevel(NSPopUpMenuWindowLevel);
        p.setHidesOnDeactivate(false); // this app is never active
        p.setOpaque(false);
        p.setBackgroundColor(Some(&NSColor::clearColor()));
        p.setHasShadow(true);
        p.setAnimationBehavior(NSWindowAnimationBehavior::None);
        p.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::Transient
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        p
    }
}

pub struct Ivars {
    button: Retained<NSStatusBarButton>,
    panel: Retained<KeyPanel>,
    view: Retained<PanelView>,
    prev: RefCell<Option<Snapshot>>,
    timer: RefCell<Option<Retained<NSTimer>>>,
    /// Watches for clicks in other apps while open.
    monitor: RefCell<Option<Retained<AnyObject>>>,
    closed_at: Cell<Option<Instant>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "MaistatController"]
    #[ivars = Ivars]
    pub struct Controller;

    unsafe impl NSObjectProtocol for Controller {}

    unsafe impl NSWindowDelegate for Controller {
        #[unsafe(method(windowDidResignKey:))]
        fn resigned_key(&self, _n: &NSNotification) {
            self.close();
        }
    }

    impl Controller {
        #[unsafe(method(toggle:))]
        fn toggle(&self, _sender: Option<&AnyObject>) {
            // The same click may already have closed the panel as an outside click.
            let just_closed = self.ivars().closed_at.get().is_some_and(|t| t.elapsed() < Duration::from_millis(150));
            if self.is_open() {
                self.close();
            } else if !just_closed {
                self.open();
            }
        }

        #[unsafe(method(refresh:))]
        fn refresh(&self, _timer: &NSTimer) {
            self.sample();
        }

        #[unsafe(method(syncHighlight))]
        fn sync_highlight(&self) {
            self.ivars().button.highlight(self.is_open());
        }
    }
);

impl Controller {
    pub fn new(mtm: MainThreadMarker, button: Retained<NSStatusBarButton>) -> Retained<Self> {
        let (panel, view) = (KeyPanel::new(mtm), PanelView::new(mtm));
        panel.setContentView(Some(&view));
        let this = Self::alloc(mtm).set_ivars(Ivars {
            button,
            panel,
            view,
            prev: RefCell::new(None),
            timer: RefCell::new(None),
            monitor: RefCell::new(None),
            closed_at: Cell::new(None),
        });
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };

        let iv = this.ivars();
        iv.panel.setDelegate(Some(ProtocolObject::from_ref(&*this)));
        unsafe {
            iv.button.setTarget(Some(&this));
            iv.button.setAction(Some(sel!(toggle:)));
        }
        // Open on press, like a menu.
        iv.button.sendActionOn(NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown);

        // The controller lives as long as the app, so this cycle is fine.
        let me = this.clone();
        iv.view.on_action(move |a| me.act(a));
        this
    }

    pub fn is_open(&self) -> bool {
        self.ivars().panel.isVisible()
    }

    pub fn set_system(&self, sys: &System) {
        self.ivars().view.set_system(sys.clone());
    }

    fn open(&self) {
        let iv = self.ivars();
        iv.view.reset();
        iv.prev.replace(None);
        self.sample(); // memory now, CPU on the next sample
        self.place();
        iv.panel.makeFirstResponder(Some(&iv.view));
        iv.panel.makeKeyAndOrderFront(None);
        iv.panel.invalidateShadow();

        let timer = unsafe {
            NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(REFRESH_SECS, self, sel!(refresh:), None, true)
        };
        timer.setFireDate(&NSDate::dateWithTimeIntervalSinceNow(FIRST_REFRESH_SECS));
        unsafe { NSRunLoop::currentRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
        if let Some(old) = iv.timer.replace(Some(timer)) {
            old.invalidate();
        }

        let me = self.retain_self();
        let block = RcBlock::new(move |_e: NonNull<NSEvent>| me.close());
        let mask = NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown | NSEventMask::OtherMouseDown;
        iv.monitor.replace(NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask, &block));

        self.highlight_soon();
    }

    fn close(&self) {
        let iv = self.ivars();
        // Taken first: ordering out resigns key, which calls back into here.
        let Some(timer) = iv.timer.take() else { return };
        timer.invalidate();
        if let Some(m) = iv.monitor.take() {
            unsafe { NSEvent::removeMonitor(&m) };
        }
        iv.prev.replace(None);
        iv.closed_at.set(Some(Instant::now()));
        iv.panel.orderOut(None);
        // Give back the icons and the window's bitmap; `open` rebuilds both.
        iv.view.reset();
        iv.panel.setFrame_display(rect(0.0, 0.0, 1.0, 1.0), false);
        unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0) };
        self.highlight_soon();
    }

    /// The button clears its own highlight when the click ends, so set ours afterwards.
    fn highlight_soon(&self) {
        let _: () = unsafe {
            msg_send![self, performSelector: sel!(syncHighlight), withObject: None::<&AnyObject>, afterDelay: 0.0f64]
        };
    }

    fn retain_self(&self) -> Retained<Self> {
        objc2::Message::retain(self)
    }

    fn act(&self, a: Action) {
        match a {
            Action::Close => self.close(),
            Action::Quit => NSApplication::sharedApplication(self.mtm()).terminate(None),
            Action::Activate(pid) => {
                self.close();
                activate(pid);
            }
        }
    }

    fn sample(&self) {
        let iv = self.ivars();
        let now = procs::sample();
        let prev = iv.prev.replace(None);
        let mut icons = vec![];
        let apps: Vec<App> = NSWorkspace::sharedWorkspace()
            .runningApplications()
            .iter()
            .filter(|a| a.activationPolicy() == NSApplicationActivationPolicy::Regular && !a.isTerminated())
            .map(|a| {
                let pid = a.processIdentifier();
                if iv.view.needs_icon(pid)
                    && let Some(i) = a.icon()
                {
                    icons.push((pid, i));
                }
                App {
                    pid,
                    name: a.localizedName().map_or_else(|| format!("pid {pid}"), |s| s.to_string()),
                    cpu: prev.as_ref().and_then(|p| procs::cpu_pct(p, &now, pid)),
                    mem: now.groups.get(&pid).map_or(0, |u| u.mem),
                }
            })
            .collect();
        iv.prev.replace(Some(now));

        let before = iv.view.content_height();
        iv.view.set_apps(apps, icons);
        if self.is_open() && iv.view.content_height() != before {
            self.place();
            iv.panel.invalidateShadow();
        }
    }

    /// Centered under the status item, kept on its screen.
    fn place(&self) {
        let iv = self.ivars();
        let Some(bar) = iv.button.window() else { return };
        let (item, h) = (bar.frame(), iv.view.content_height());
        let mut x = item.origin.x + (item.size.width - WIDTH) / 2.0;
        if let Some(screen) = bar.screen() {
            let v = screen.visibleFrame();
            x = x.min(v.origin.x + v.size.width - WIDTH - 8.0).max(v.origin.x + 8.0);
        }
        iv.panel.setFrame_display(rect(x.round(), item.origin.y - 6.0 - h, WIDTH, h), true);
    }
}

fn activate(pid: libc::pid_t) {
    let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) else { return };
    #[allow(deprecated)]
    let ok = app.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows);
    // macOS 14+ may refuse activation requests from a background app; Launch Services doesn't.
    if !ok && let Some(url) = app.bundleURL() {
        NSWorkspace::sharedWorkspace().openApplicationAtURL_configuration_completionHandler(
            &url,
            &NSWorkspaceOpenConfiguration::configuration(),
            None,
        );
    }
}
