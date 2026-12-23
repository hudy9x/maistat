//! maistat — menu bar CPU% / RAM% monitor for macOS. No dock icon, no main window.
//! Click it to see running Dock apps with their own CPU % and memory.

mod draw;
mod model;
mod panel;
mod procs;
#[cfg(debug_assertions)]
mod snapshot;
mod view;

use std::cell::{Cell, RefCell};
use std::mem::size_of;

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSStatusBar};
use objc2_foundation::{NSString, NSTimer};

use model::System;

const INTERVAL_SECS: f64 = 2.0;

// ---- Mach / sysctl bindings (all cheap, no per-process scanning) ----
type MachPort = u32;
unsafe extern "C" {
    fn mach_host_self() -> MachPort;
    fn host_statistics(host: MachPort, flavor: i32, info: *mut i32, count: *mut u32) -> i32;
    fn host_statistics64(host: MachPort, flavor: i32, info: *mut i32, count: *mut u32) -> i32;
}
const HOST_CPU_LOAD_INFO: i32 = 3;
const HOST_VM_INFO64: i32 = 4;

#[repr(C)]
#[derive(Default)]
struct CpuLoadInfo {
    ticks: [u32; 4], // user, system, idle, nice
}

#[repr(C)]
#[derive(Default)]
struct VmStatistics64 {
    free_count: u32,
    active_count: u32,
    inactive_count: u32,
    wire_count: u32,
    zero_fill_count: u64,
    reactivations: u64,
    pageins: u64,
    pageouts: u64,
    faults: u64,
    cow_faults: u64,
    lookups: u64,
    hits: u64,
    purges: u64,
    purgeable_count: u32,
    speculative_count: u32,
    decompressions: u64,
    compressions: u64,
    swapins: u64,
    swapouts: u64,
    compressor_page_count: u32,
    throttled_count: u32,
    external_page_count: u32,
    internal_page_count: u32,
    total_uncompressed_pages_in_compressor: u64,
}

fn cpu_ticks() -> Option<[u32; 4]> {
    let mut info = CpuLoadInfo::default();
    let mut count = (size_of::<CpuLoadInfo>() / size_of::<i32>()) as u32;
    let r = unsafe {
        host_statistics(mach_host_self(), HOST_CPU_LOAD_INFO, &mut info as *mut _ as *mut i32, &mut count)
    };
    (r == 0).then_some(info.ticks)
}

fn total_mem() -> u64 {
    let mut mem: u64 = 0;
    let mut len = size_of::<u64>();
    unsafe {
        libc::sysctlbyname(
            c"hw.memsize".as_ptr(),
            &mut mem as *mut _ as *mut _,
            &mut len,
            std::ptr::null_mut(),
            0,
        );
    }
    mem
}

/// Same definition Activity Monitor uses for "Memory Used":
/// app memory (internal - purgeable) + wired + compressed.
fn used_mem_pct(total: u64) -> Option<f64> {
    let mut vm = VmStatistics64::default();
    let mut count = (size_of::<VmStatistics64>() / size_of::<i32>()) as u32;
    let r = unsafe {
        host_statistics64(mach_host_self(), HOST_VM_INFO64, &mut vm as *mut _ as *mut i32, &mut count)
    };
    if r != 0 || total == 0 {
        return None;
    }
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64;
    let pages = (vm.internal_page_count.saturating_sub(vm.purgeable_count)) as u64
        + vm.wire_count as u64
        + vm.compressor_page_count as u64;
    Some((pages * page) as f64 / total as f64 * 100.0)
}

/// Busy share of all cores between two tick readings; None if no time has passed.
fn cpu_busy(prev: [u32; 4], now: [u32; 4]) -> Option<f64> {
    let d: [u64; 4] = std::array::from_fn(|i| now[i].wrapping_sub(prev[i]) as u64);
    let all: u64 = d.iter().sum();
    (all > 0).then(|| (all - d[2]) as f64 / all as f64 * 100.0)
}

fn main() {
    let mtm = MainThreadMarker::new().expect("must run on main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    #[cfg(debug_assertions)]
    if snapshot::run(mtm) {
        return;
    }

    let item = NSStatusBar::systemStatusBar().statusItemWithLength(-1.0); // variable length
    let button = item.button(mtm).expect("status item button");
    let controller = panel::Controller::new(mtm, button.clone());

    let total = total_mem();
    let sys = RefCell::new(System { total_mem: total, ..Default::default() });
    let prev = Cell::new(cpu_ticks().unwrap_or_default());
    let first = Cell::new(true);
    let shown = RefCell::new(String::new());

    let tick = RcBlock::new(move |_timer: std::ptr::NonNull<NSTimer>| {
        let mut sys = sys.borrow_mut();
        // The first tick fires right away, too soon after `prev` to mean anything.
        if !first.replace(false)
            && let Some(now) = cpu_ticks()
            && let Some(pct) = cpu_busy(prev.replace(now), now)
        {
            sys.push_cpu(pct);
        }
        sys.ram = used_mem_pct(total).unwrap_or(0.0);
        // Fixed-width digits so the item doesn't jitter.
        let s = format!("CPU {:>2.0}%  RAM {:>2.0}%", sys.cpu, sys.ram);
        if *shown.borrow() != s {
            button.setTitle(&NSString::from_str(&s)); // redraws the menu bar, so only on change
            shown.replace(s);
        }
        controller.set_system(&sys);
    });

    unsafe {
        let timer = NSTimer::scheduledTimerWithTimeInterval_repeats_block(INTERVAL_SECS, true, &tick);
        timer.setTolerance(INTERVAL_SECS / 10.0); // lets macOS batch wake-ups
        timer.fire();
    }

    app.run();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_share() {
        assert_eq!(cpu_busy([0; 4], [20, 10, 70, 0]), Some(30.0));
        assert_eq!(cpu_busy([5; 4], [5; 4]), None);
        // Counters wrap.
        assert_eq!(cpu_busy([u32::MAX, 0, 0, 0], [49, 0, 50, 0]), Some(50.0));
    }
}
