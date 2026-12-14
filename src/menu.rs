//! Status-item menu: running Dock apps with their CPU % and memory, refreshed live
//! while the menu is open. Clicking an app brings it to the front.

use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol};
use objc2::{define_class, msg_send, sel, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplicationActivationOptions, NSApplicationActivationPolicy, NSFont, NSFontAttributeName,
    NSFontWeightRegular, NSMenu, NSMenuDelegate, NSMenuItem, NSMutableParagraphStyle,
    NSParagraphStyleAttributeName, NSRunningApplication, NSTextAlignment, NSTextTab, NSWorkspace,
};
use objc2_foundation::{
    NSArray, NSAttributedString, NSAttributedStringKey, NSDate, NSDictionary, NSRunLoop,
    NSRunLoopCommonModes, NSSize, NSString, NSTimer,
};

use crate::procs::{self, Snapshot};

const REFRESH_SECS: f64 = 1.5;
const FIRST_REFRESH_SECS: f64 = 0.4;
const CPU_TAB: f64 = 250.0;
const MEM_TAB: f64 = 330.0;
const MAX_NAME: usize = 26;

#[derive(Default)]
pub struct Ivars {
    prev: RefCell<Option<Snapshot>>,
    timer: RefCell<Option<Retained<NSTimer>>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "MaistatMenuDelegate"]
    #[ivars = Ivars]
    pub struct MenuDelegate;

    unsafe impl NSObjectProtocol for MenuDelegate {}

    unsafe impl NSMenuDelegate for MenuDelegate {
        #[unsafe(method(menuWillOpen:))]
        fn menu_will_open(&self, menu: &NSMenu) {
            // Baseline sample: memory is shown immediately, CPU after the first refresh.
            self.ivars().prev.replace(None);
            self.rebuild(menu);

            let timer = unsafe {
                NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(
                    REFRESH_SECS,
                    self,
                    sel!(refresh:),
                    Some(menu),
                    true,
                )
            };
            timer.setFireDate(&NSDate::dateWithTimeIntervalSinceNow(FIRST_REFRESH_SECS));
            // Common modes so it keeps firing while the menu is being tracked.
            unsafe { NSRunLoop::currentRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
            if let Some(old) = self.ivars().timer.replace(Some(timer)) {
                old.invalidate();
            }
        }

        #[unsafe(method(menuDidClose:))]
        fn menu_did_close(&self, _menu: &NSMenu) {
            if let Some(t) = self.ivars().timer.take() {
                t.invalidate();
            }
            self.ivars().prev.replace(None);
        }
    }

    impl MenuDelegate {
        #[unsafe(method(refresh:))]
        fn refresh(&self, timer: &NSTimer) {
            let menu = timer.userInfo().and_then(|o| o.downcast::<NSMenu>().ok());
            if let Some(menu) = menu {
                self.rebuild(&menu);
            }
        }

        #[unsafe(method(activateApp:))]
        fn activate_app(&self, sender: &NSMenuItem) {
            let pid = sender.tag() as libc::pid_t;
            if let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) {
                #[allow(deprecated)]
                app.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows);
            }
        }
    }
);

struct Row {
    pid: libc::pid_t,
    app: Retained<NSRunningApplication>,
    name: String,
    cpu: Option<f64>,
    mem: u64,
}

impl MenuDelegate {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars::default());
        unsafe { msg_send![super(this), init] }
    }

    fn rebuild(&self, menu: &NSMenu) {
        let mtm = self.mtm();
        let now = procs::sample();
        let prev = self.ivars().prev.replace(None);

        let mut rows: Vec<Row> = NSWorkspace::sharedWorkspace()
            .runningApplications()
            .iter()
            .filter(|a| a.activationPolicy() == NSApplicationActivationPolicy::Regular && !a.isTerminated())
            .map(|app| {
                let pid = app.processIdentifier();
                let name = app.localizedName().map(|s| s.to_string()).unwrap_or_else(|| format!("pid {pid}"));
                let mem = now.groups.get(&pid).map_or(0, |u| u.mem);
                let cpu = prev.as_ref().and_then(|p| procs::cpu_pct(p, &now, pid));
                Row { pid, app, name, cpu, mem }
            })
            .collect();
        rows.sort_by(|a, b| b.mem.cmp(&a.mem));
        self.ivars().prev.replace(Some(now));

        menu.removeAllItems();

        let header = NSMenuItem::new(mtm);
        header.setAttributedTitle(Some(&styled("Ứng dụng đang mở\tCPU\tRAM", true)));
        header.setEnabled(false);
        menu.addItem(&header);

        let total_cpu: f64 = rows.iter().filter_map(|r| r.cpu).sum();
        let total_mem: u64 = rows.iter().map(|r| r.mem).sum();

        for r in &rows {
            let cpu = r.cpu.map_or_else(|| "…".to_string(), |c| format!("{c:.1}%"));
            let line = format!("{}\t{}\t{}", truncate(&r.name, MAX_NAME), cpu, procs::fmt_mem(r.mem));
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(mtm),
                    &NSString::from_str(&r.name),
                    Some(sel!(activateApp:)),
                    &NSString::from_str(""),
                )
            };
            item.setAttributedTitle(Some(&styled(&line, false)));
            item.setTag(r.pid as isize);
            unsafe { item.setTarget(Some(self)) };
            if let Some(icon) = r.app.icon() {
                icon.setSize(NSSize::new(16.0, 16.0));
                item.setImage(Some(&icon));
            }
            menu.addItem(&item);
        }

        menu.addItem(&NSMenuItem::separatorItem(mtm));
        let total = NSMenuItem::new(mtm);
        let cpu = if prev.is_some() { format!("{total_cpu:.1}%") } else { "…".into() };
        total.setAttributedTitle(Some(&styled(
            &format!("Tổng ({} app)\t{}\t{}", rows.len(), cpu, procs::fmt_mem(total_mem)),
            true,
        )));
        total.setEnabled(false);
        menu.addItem(&total);

        menu.addItem(&NSMenuItem::separatorItem(mtm));
        let quit = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str("Quit maistat"),
                Some(sel!(terminate:)),
                &NSString::from_str("q"),
            )
        };
        menu.addItem(&quit);
    }
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(max - 1).collect();
        t.push('…');
        t
    }
}

/// Name, then right-aligned CPU and RAM columns with monospaced digits.
fn styled(text: &str, bold: bool) -> Retained<NSAttributedString> {
    unsafe {
        let style = NSMutableParagraphStyle::new();
        let tab = |loc| {
            NSTextTab::initWithTextAlignment_location_options(
                NSTextTab::alloc(),
                NSTextAlignment::Right,
                loc,
                &NSDictionary::new(),
            )
        };
        style.setTabStops(Some(&NSArray::from_retained_slice(&[tab(CPU_TAB), tab(MEM_TAB)])));

        let weight = if bold { objc2_app_kit::NSFontWeightSemibold } else { NSFontWeightRegular };
        let font = NSFont::monospacedDigitSystemFontOfSize_weight(13.0, weight);

        let keys: [&NSAttributedStringKey; 2] = [NSFontAttributeName, NSParagraphStyleAttributeName];
        let vals: [&AnyObject; 2] = [&font, &style];
        let attrs = NSDictionary::from_slices(&keys, &vals);
        NSAttributedString::new_with_attributes(&NSString::from_str(text), &attrs)
    }
}
