//! The screen the engine's pages believe they are on. WPE's windowless display has none, and WebKit
//! then draws 60 frames a second whatever the monitor does: it is given one with the monitor's rate.

use std::os::raw::c_uint;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use wpe_platform as wp;
use glib::gobject_ffi;
use glib::translate::ToGlibPtr;

static mut SCREEN: *mut wp::ffi::WPEScreen = std::ptr::null_mut();

static HZ: AtomicU32 = AtomicU32::new(60);
/// Which run of the ticking is current: a thread of an earlier one ends.
static RUN: AtomicU64 = AtomicU64::new(0);
static mut OBSERVER: *mut wp::ffi::WPEScreenSyncObserver = std::ptr::null_mut();

// The screen's tick, which WebKit draws to: without one it keeps to 60 frames a second whatever the
// screen's rate says. Ticks only while something is being drawn (WebKit starts and stops it); what
// reaches the monitor is still paced by the compositor.
unsafe extern "C" fn start(observer: *mut wp::ffi::WPEScreenSyncObserver) {
    let run = RUN.fetch_add(1, Ordering::SeqCst) + 1;
    let at = observer as usize;
    let every = std::time::Duration::from_secs_f64(1.0 / f64::from(HZ.load(Ordering::Relaxed).max(1)));
    let _ = std::thread::Builder::new().name("hs-vsync".into()).spawn(move || {
        let observer = at as *mut wp::ffi::WPEScreenSyncObserver;
        let mut due = std::time::Instant::now() + every;
        while RUN.load(Ordering::SeqCst) == run {
            let now = std::time::Instant::now();
            if due > now {
                std::thread::sleep(due - now);
            } else if now - due > every * 4 {
                // Far behind (the machine slept): from here, not all of them at once.
                due = now;
            }
            due += every;
            if RUN.load(Ordering::SeqCst) != run {
                break;
            }
            unsafe {
                let class = (*(observer as *mut gobject_ffi::GTypeInstance)).g_class as *mut wp::ffi::WPEScreenSyncObserverClass;
                if let Some(sync) = (*class).sync {
                    sync(observer);
                }
            }
        }
    });
}

unsafe extern "C" fn stop(_: *mut wp::ffi::WPEScreenSyncObserver) {
    RUN.fetch_add(1, Ordering::SeqCst);
}

unsafe extern "C" fn sync_observer(_: *mut wp::ffi::WPEScreen) -> *mut wp::ffi::WPEScreenSyncObserver {
    unsafe { OBSERVER }
}

unsafe extern "C" fn observer_class(class: glib::ffi::gpointer, _: glib::ffi::gpointer) {
    let class = class as *mut wp::ffi::WPEScreenSyncObserverClass;
    unsafe {
        (*class).start = Some(start);
        (*class).stop = Some(stop);
    }
}

unsafe extern "C" fn screen_class(class: glib::ffi::gpointer, _: glib::ffi::gpointer) {
    unsafe { (*(class as *mut wp::ffi::WPEScreenClass)).get_sync_observer = Some(sync_observer) };
}

/// A type of our own under `parent`, its class set up by `init`.
unsafe fn subtype(parent: glib::ffi::GType, name: &std::ffi::CStr, init: unsafe extern "C" fn(glib::ffi::gpointer, glib::ffi::gpointer)) -> Option<glib::ffi::GType> {
    unsafe {
        let mut q: gobject_ffi::GTypeQuery = std::mem::zeroed();
        gobject_ffi::g_type_query(parent, &mut q);
        (q.type_ != 0).then(|| gobject_ffi::g_type_register_static_simple(parent, name.as_ptr(), q.class_size, Some(init), q.instance_size, None, 0))
    }
}

unsafe extern "C" fn n_screens(_: *mut wp::ffi::WPEDisplay) -> c_uint {
    1
}

unsafe extern "C" fn screen_at(_: *mut wp::ffi::WPEDisplay, n: c_uint) -> *mut wp::ffi::WPEScreen {
    if n == 0 { unsafe { SCREEN } } else { std::ptr::null_mut() }
}

unsafe extern "C" fn toplevel_screen(_: *mut wp::ffi::WPEToplevel) -> *mut wp::ffi::WPEScreen {
    unsafe { SCREEN }
}

/// A page is on that screen: its window (WPE's windowless one) says so.
pub fn place(toplevel: &wp::Toplevel) {
    unsafe {
        if SCREEN.is_null() {
            return;
        }
        let t: *mut wp::ffi::WPEToplevel = toplevel.to_glib_none().0;
        let class = (*(t as *mut gobject_ffi::GTypeInstance)).g_class as *mut wp::ffi::WPEToplevelClass;
        (*class).get_screen = Some(toplevel_screen);
        wp::ffi::wpe_toplevel_screen_changed(t);
    }
}

/// The fastest rate of any monitor now, in Hz. (Frames a slower one cannot show are not asked for:
/// each waits until the compositor wants the next.)
pub fn monitor_rate() -> u32 {
    if let Some(r) = std::env::var("BROWSER_REFRESH").ok().and_then(|v| v.parse().ok()) {
        return r;
    }
    let out = std::process::Command::new("hyprctl").args(["monitors", "-j"]).output().ok().filter(|o| o.status.success());
    let v: Option<serde_json::Value> = out.and_then(|o| serde_json::from_slice(&o.stdout).ok());
    // Any mode the monitors have: one switched down to save battery may be switched back up.
    let rates = v.iter().filter_map(|v| v.as_array()).flatten().flat_map(|m| {
        let modes = m["availableModes"].as_array().into_iter().flatten().filter_map(|s| s.as_str()?.rsplit_once('@')?.1.trim_end_matches("Hz").parse::<f64>().ok());
        modes.chain(m["refreshRate"].as_f64())
    });
    rates.fold(0.0_f64, f64::max).round().clamp(0.0, 360.0) as u32
}

/// Give `display` (WPE's windowless one, before any page is made) a screen of `hz`.
pub fn add(display: &wp::Display, hz: u32) {
    unsafe {
        HZ.store(hz, Ordering::Relaxed);
        let Some(ticks) = subtype(wp::ffi::wpe_screen_sync_observer_get_type(), c"HsScreenTick", observer_class) else { return };
        OBSERVER = gobject_ffi::g_object_new(ticks, std::ptr::null()) as *mut wp::ffi::WPEScreenSyncObserver;
        let Some(kind) = subtype(wp::ffi::wpe_screen_get_type(), c"HsScreen", screen_class) else { return };
        let screen = gobject_ffi::g_object_new(kind, c"id".as_ptr(), 1u32, std::ptr::null::<u8>()) as *mut wp::ffi::WPEScreen;
        if screen.is_null() || OBSERVER.is_null() {
            return;
        }
        wp::ffi::wpe_screen_set_size(screen, 1920, 1080);
        wp::ffi::wpe_screen_set_refresh_rate(screen, (hz * 1000) as i32);
        SCREEN = screen;
        let d: *mut wp::ffi::WPEDisplay = display.to_glib_none().0;
        let inst = d as *mut gobject_ffi::GTypeInstance;
        let class = (*inst).g_class as *mut wp::ffi::WPEDisplayClass;
        (*class).get_n_screens = Some(n_screens);
        (*class).get_screen = Some(screen_at);
        wp::ffi::wpe_display_screen_added(d, screen);
    }
}
