//! maistat — menu bar CPU% / RAM% monitor for macOS. No dock icon, no windows.

use std::cell::Cell;
use std::mem::size_of;

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2::sel;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSMenu, NSMenuItem, NSStatusBar};
use objc2_foundation::{NSString, NSTimer};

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

fn main() {
    let mtm = MainThreadMarker::new().expect("must run on main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    let item = NSStatusBar::systemStatusBar().statusItemWithLength(-1.0); // variable length
    let button = item.button(mtm).expect("status item button");

    // Right/left click menu with Quit.
    let menu = NSMenu::new(mtm);
    let quit = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            mtm.alloc(),
            &NSString::from_str("Quit maistat"),
            Some(sel!(terminate:)),
            &NSString::from_str("q"),
        )
    };
    menu.addItem(&quit);
    item.setMenu(Some(&menu));

    let total = total_mem();
    let prev = Cell::new(cpu_ticks().unwrap_or_default());

    let tick = RcBlock::new(move |_timer: std::ptr::NonNull<NSTimer>| {
        let cpu = match cpu_ticks() {
            Some(now) => {
                let p = prev.replace(now);
                let d: Vec<u32> = (0..4).map(|i| now[i].wrapping_sub(p[i])).collect();
                let all: u64 = d.iter().map(|&x| x as u64).sum();
                if all == 0 { 0.0 } else { (all - d[2] as u64) as f64 / all as f64 * 100.0 }
            }
            None => 0.0,
        };
        let ram = used_mem_pct(total).unwrap_or(0.0);
        // Fixed-width digits so the item doesn't jitter.
        let s = format!("CPU {:>2.0}%  RAM {:>2.0}%", cpu, ram);
        button.setTitle(&NSString::from_str(&s));
    });

    unsafe {
        let timer = NSTimer::scheduledTimerWithTimeInterval_repeats_block(INTERVAL_SECS, true, &tick);
        timer.fire();
    }

    app.run();
}
