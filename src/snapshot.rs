//! Debug builds only: `maistat --snapshot out.png [dark] [heavy] [cpu]` renders the panel
//! with sample data, to check the design without clicking the menu bar.

use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    NSBitmapImageFileType, NSImage, NSWorkspace,
};
use objc2_foundation::{NSDictionary, NSString};

use crate::model::{rect, App, Hit, Pid, Sort, System, HIST, WIDTH};
use crate::panel::KeyPanel;
use crate::view::PanelView;

pub fn run(mtm: MainThreadMarker) -> bool {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) != Some("--snapshot") {
        return false;
    }
    let out = args.get(1).expect("--snapshot needs a file name");
    let has = |f: &str| args.iter().any(|a| a == f);
    let heavy = has("heavy");

    let mut data = vec![
        ("Safari", 33.2, 5171), ("Photos", 1.2, 3860), ("Maps", 0.7, 1700),
        ("Music", 31.1, 1485), ("Notes", 0.1, 708), ("Mail", 0.0, 75),
    ];
    if heavy {
        data[0].1 = 1286.4;
        data.extend([
            ("Calendar", 3.0, 640), ("A Really Long Application Name Indeed", 214.7, 4310),
            ("Preview", 2.0, 500), ("Reminders", 0.0, 90), ("TextEdit", 0.4, 60),
        ]);
    }
    let mut icons: Vec<(Pid, Retained<NSImage>)> = vec![];
    let apps = data
        .iter()
        .enumerate()
        .map(|(i, &(name, cpu, mb))| {
            // Safari alone lives in /Applications.
            let dir = if name == "Safari" { "/Applications" } else { "/System/Applications" };
            let path = NSString::from_str(&format!("{dir}/{name}.app"));
            icons.push((i as Pid, NSWorkspace::sharedWorkspace().iconForFile(&path)));
            App { pid: i as Pid, name: name.into(), cpu: Some(cpu), mem: mb << 20 }
        })
        .collect();

    let mut sys = System { total_mem: 32 << 30, ..Default::default() };
    let mid = if heavy { 92.0 } else { 27.0 };
    (0..HIST).for_each(|i| sys.push_cpu(mid + ((i * 7) % 11) as f64 - 5.0));
    sys.cpu = if heavy { 100.0 } else { 27.0 };
    sys.ram = if heavy { 100.0 } else { 80.0 };

    let (panel, view) = (KeyPanel::new(mtm), PanelView::new(mtm));
    let name = unsafe { if has("dark") { NSAppearanceNameDarkAqua } else { NSAppearanceNameAqua } };
    panel.setAppearance(NSAppearance::appearanceNamed(name).as_deref());
    panel.setContentView(Some(&view));
    view.set_system(sys);
    view.set_apps(apps, icons);
    if has("cpu") {
        view.debug_sort(Sort::Cpu);
    }
    if has("hover") {
        view.set_hot(Some(Hit::Row(3)));
    }
    let r = rect(0.0, 0.0, WIDTH, view.content_height());
    panel.setFrame_display(r, false);
    let rep = view.bitmapImageRepForCachingDisplayInRect(r).expect("bitmap");
    view.cacheDisplayInRect_toBitmapImageRep(r, &rep);
    let png = unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) };
    std::fs::write(out, png.expect("png").to_vec()).expect("write");
    true
}
