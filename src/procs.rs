//! Per-app CPU / memory sampling. Only runs while the menu is open.
//!
//! Every process is attributed to its "responsible" process (the same grouping
//! Activity Monitor uses), so helpers like Chrome renderers or Safari's WebContent
//! XPC services are counted toward the app that spawned them.

use std::collections::HashMap;
use std::mem::{size_of, MaybeUninit};
use std::time::Instant;

unsafe extern "C" {
    // Private but stable libSystem export (used by Activity Monitor & friends).
    fn responsibility_get_pid_responsible_for_pid(pid: libc::pid_t) -> libc::pid_t;
}

/// Totals per responsible pid.
#[derive(Default, Clone, Copy)]
pub struct Usage {
    /// Cumulative CPU time (ns) across the whole group.
    pub cpu_ns: u64,
    /// Physical footprint in bytes (Activity Monitor's "Memory" column).
    pub mem: u64,
}

pub struct Snapshot {
    pub at: Instant,
    pub groups: HashMap<libc::pid_t, Usage>,
}

#[allow(deprecated)] // libc points to the mach2 crate; not worth a dependency for one call.
fn timebase() -> (u64, u64) {
    let mut tb = libc::mach_timebase_info { numer: 0, denom: 0 };
    unsafe { libc::mach_timebase_info(&mut tb) };
    if tb.denom == 0 { (1, 1) } else { (tb.numer as u64, tb.denom as u64) }
}

pub fn sample() -> Snapshot {
    let at = Instant::now();
    let (numer, denom) = timebase();

    let mut pids: Vec<libc::pid_t> = vec![0; 4096];
    let n = unsafe {
        libc::proc_listallpids(pids.as_mut_ptr().cast(), (pids.len() * size_of::<libc::pid_t>()) as i32)
    };
    pids.truncate(n.max(0) as usize);

    let mut groups: HashMap<libc::pid_t, Usage> = HashMap::new();
    for pid in pids {
        if pid <= 0 {
            continue;
        }
        let mut ri = MaybeUninit::<libc::rusage_info_v2>::zeroed();
        // Fails for processes owned by other users (root daemons); those are never Dock apps.
        if unsafe { libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V2, ri.as_mut_ptr().cast()) } != 0 {
            continue;
        }
        let ri = unsafe { ri.assume_init() };
        let owner = match unsafe { responsibility_get_pid_responsible_for_pid(pid) } {
            r if r > 0 => r,
            _ => pid,
        };
        let g = groups.entry(owner).or_default();
        g.cpu_ns += (ri.ri_user_time + ri.ri_system_time) * numer / denom;
        g.mem += ri.ri_phys_footprint;
    }
    Snapshot { at, groups }
}

/// CPU % (100 = one full core, like Activity Monitor) between two snapshots.
pub fn cpu_pct(prev: &Snapshot, now: &Snapshot, pid: libc::pid_t) -> Option<f64> {
    let wall = now.at.duration_since(prev.at).as_nanos() as f64;
    let (a, b) = (prev.groups.get(&pid)?, now.groups.get(&pid)?);
    (wall > 0.0).then(|| b.cpu_ns.saturating_sub(a.cpu_ns) as f64 / wall * 100.0)
}

pub fn fmt_mem(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 1024.0 { format!("{:.2} GB", mb / 1024.0) } else { format!("{:.0} MB", mb) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_own_process() {
        let a = sample();
        let me = std::process::id() as libc::pid_t;
        let owner = unsafe { responsibility_get_pid_responsible_for_pid(me) };
        let key = if owner > 0 { owner } else { me };
        assert!(a.groups.get(&key).is_some_and(|u| u.mem > 0));

        // Burn some CPU, then make sure it shows up in the delta.
        let t = Instant::now();
        let mut x = 0u64;
        while t.elapsed().as_millis() < 300 { x = x.wrapping_add(std::hint::black_box(1)); }
        let b = sample();
        let pct = cpu_pct(&a, &b, key).unwrap();
        eprintln!("group {key}: cpu {pct:.1}%, mem {}", fmt_mem(b.groups[&key].mem));
        assert!(pct > 30.0, "{pct} ({x})");
    }
}
