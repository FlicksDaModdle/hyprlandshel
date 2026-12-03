//! tt-ptr X Y [left|right|middle|move|up|down|drag X2 Y2|hover SECS]: a
//! virtual pointer moved to X,Y (logical pixels on the test's output,
//! TT_W×TT_H) and what it does there: a click (left by default), a move, a
//! scroll, a drag, or resting there SECS seconds (the pointer goes when this
//! program does, as if it had left: what reacts to hovering needs it held).
use wayland_client::protocol::wl_pointer::{self, Axis, ButtonState};
use wayland_client::{globals::{registry_queue_init, GlobalListContents}, protocol::{wl_registry, wl_seat}, Connection, Dispatch, QueueHandle};
use wayland_protocols_wlr::virtual_pointer::v1::client::{zwlr_virtual_pointer_manager_v1 as m, zwlr_virtual_pointer_v1 as p};
use std::time::Duration;

struct S;
impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for S { fn event(_: &mut S, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<S>) {} }
impl Dispatch<wl_seat::WlSeat, ()> for S { fn event(_: &mut S, _: &wl_seat::WlSeat, _: wl_seat::Event, _: &(), _: &Connection, _: &QueueHandle<S>) {} }
impl Dispatch<m::ZwlrVirtualPointerManagerV1, ()> for S { fn event(_: &mut S, _: &m::ZwlrVirtualPointerManagerV1, _: m::Event, _: &(), _: &Connection, _: &QueueHandle<S>) {} }
impl Dispatch<p::ZwlrVirtualPointerV1, ()> for S { fn event(_: &mut S, _: &p::ZwlrVirtualPointerV1, _: p::Event, _: &(), _: &Connection, _: &QueueHandle<S>) {} }

fn env(k: &str, d: u32) -> u32 {
    std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d)
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 3 {
        eprintln!("tt-ptr X Y [left|right|middle|move|up|down|drag X2 Y2|path X2 Y2 X3 Y3 …]");
        std::process::exit(2);
    }
    let (x, y): (u32, u32) = (a[1].parse().expect("X"), a[2].parse().expect("Y"));
    let what = a.get(3).cloned().unwrap_or_default();
    let (w, h) = (env("TT_W", 1536), env("TT_H", 960));
    let conn = Connection::connect_to_env().expect("a Wayland display");
    let (g, mut q) = registry_queue_init::<S>(&conn).expect("registry");
    let qh = q.handle();
    let seat: wl_seat::WlSeat = g.bind(&qh, 1..=7, ()).expect("a seat");
    let mgr: m::ZwlrVirtualPointerManagerV1 = g.bind(&qh, 1..=2, ()).expect("virtual pointers");
    let ptr = mgr.create_virtual_pointer(Some(&seat), &qh, ());
    let mut t = 1u32;
    let mut sync = |ms: u64| {
        q.roundtrip(&mut S).expect("roundtrip");
        std::thread::sleep(Duration::from_millis(ms));
    };
    sync(100);
    ptr.motion_absolute(t, x, y, w, h);
    ptr.frame();
    sync(100);
    t += 1;
    match what.as_str() {
        "drag" => {
            let (x2, y2): (u32, u32) = (a[4].parse().expect("X2"), a[5].parse().expect("Y2"));
            ptr.button(t, 0x110, ButtonState::Pressed);
            ptr.frame();
            sync(80);
            for i in 1..=20i64 {
                t += 1;
                let xi = (x as i64 + (x2 as i64 - x as i64) * i / 20) as u32;
                let yi = (y as i64 + (y2 as i64 - y as i64) * i / 20) as u32;
                ptr.motion_absolute(t, xi, yi, w, h);
                ptr.frame();
                sync(30);
            }
            // "drag X2 Y2 SECS": held there that long before letting go (to see it mid-drag).
            let hold: f64 = a.get(6).and_then(|s| s.parse().ok()).unwrap_or(0.15);
            sync((hold * 1000.0) as u64);
            ptr.button(t + 1, 0x110, ButtonState::Released);
            ptr.frame();
        }
        // Held down through a list of points (X2 Y2 X3 Y3 …): a lasso, a curve.
        "path" => {
            let mut at = (x as i64, y as i64);
            ptr.button(t, 0x110, ButtonState::Pressed);
            ptr.frame();
            sync(80);
            for pair in a[4..].chunks(2) {
                let (nx, ny): (i64, i64) = (pair[0].parse().expect("X"), pair[1].parse().expect("Y"));
                for i in 1..=10i64 {
                    t += 1;
                    ptr.motion_absolute(t, (at.0 + (nx - at.0) * i / 10) as u32, (at.1 + (ny - at.1) * i / 10) as u32, w, h);
                    ptr.frame();
                    sync(30);
                }
                at = (nx, ny);
            }
            sync(150);
            ptr.button(t + 1, 0x110, ButtonState::Released);
            ptr.frame();
        }
        "up" | "down" => {
            // One wheel notch: as a mouse wheel sends it (source, value and
            // the notch itself), which toolkits that tell a wheel from a
            // touchpad by its source need.
            ptr.axis_source(wl_pointer::AxisSource::Wheel);
            let sign = if what == "up" { -1.0 } else { 1.0 };
            ptr.axis(t, Axis::VerticalScroll, 15.0 * sign);
            ptr.axis_discrete(t, Axis::VerticalScroll, 15.0 * sign, sign as i32);
            ptr.frame();
        }
        "swipe" => {
            // Two fingers on a touchpad: tt-ptr X Y swipe DY — a quick stroke of DY pixels over about
            // 100 ms, then the fingers lift (a fling, for toolkits with momentum).
            let total: f64 = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(300.0);
            let steps = 8;
            for i in 0..steps {
                ptr.axis_source(wl_pointer::AxisSource::Finger);
                ptr.axis(t + i * 12, Axis::VerticalScroll, total / steps as f64);
                ptr.frame();
                sync(12);
            }
            ptr.axis_source(wl_pointer::AxisSource::Finger);
            ptr.axis_stop(t + steps * 12, Axis::VerticalScroll);
            ptr.frame();
        }
        "move" => {}
        "hover" => {
            let secs: f64 = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(1.0);
            sync((secs * 1000.0) as u64);
        }
        _ => {
            let b = match what.as_str() { "right" => 0x111, "middle" => 0x112, _ => 0x110 };
            ptr.button(t, b, ButtonState::Pressed);
            ptr.frame();
            sync(60);
            ptr.button(t + 1, b, ButtonState::Released);
            ptr.frame();
        }
    }
    sync(250);
}
