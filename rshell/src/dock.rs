//! The dock's side of things (modules/dock/Dock.qml): the windows Hyprland
//! has, which pinned app each belongs to, the tiles that makes, and what
//! clicking one does: focus, cycle, minimise, launch, close; pin and unpin.

use crate::hypr;
use crate::launcher::{self, Pinned};
use serde_json::Value;

/// Where minimised windows wait, as Compositor.qml keeps them.
pub const MINIMISED: &str = "special:minimized";

#[derive(Clone)]
pub struct Client {
    pub address: String,
    pub class: String,
    pub workspace: i64,
    pub minimised: bool,
    pub monitor: i64,
    pub pinned: bool,
    pub fullscreen: i64,
}

pub fn clients() -> Vec<Client> {
    hypr::json("j/clients")
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["mapped"] != false)
        .map(|c| Client {
            address: c["address"].as_str().unwrap_or("").to_string(),
            class: c["class"].as_str().unwrap_or("").to_string(),
            workspace: c["workspace"]["id"].as_i64().unwrap_or(0),
            minimised: c["workspace"]["name"].as_str() == Some(MINIMISED),
            monitor: c["monitor"].as_i64().unwrap_or(-1),
            pinned: c["pinned"] == true,
            fullscreen: c["fullscreen"].as_i64().unwrap_or(0),
        })
        .filter(|c| !c.class.is_empty())
        .collect()
}

/// A monitor's id and the workspace it shows.
pub fn monitor(name: &str) -> (i64, i64) {
    let ms = hypr::json("j/monitors");
    ms.as_array()
        .and_then(|a| a.iter().find(|m| m["name"] == name))
        .map(|m| (m["id"].as_i64().unwrap_or(-1), m["activeWorkspace"]["id"].as_i64().unwrap_or(0)))
        .unwrap_or((-1, 0))
}

/// The windows a monitor's dock counts (dockScope "workspace"): those on
/// the workspace it shows, those pinned to it, and the minimised.
pub fn shown_on(all: &[Client], name: &str, scope_all: bool) -> Vec<Client> {
    if scope_all {
        return all.to_vec();
    }
    let (id, ws) = monitor(name);
    all.iter().filter(|c| c.workspace == ws || (c.pinned && c.monitor == id) || c.minimised).cloned().collect()
}

/// A tile's label for a window class: its desktop entry's name, else the
/// last part of the class with a capital ("org.gnome.Nautilus" → "Nautilus").
pub fn label_for(cls: &str) -> String {
    if let Some(e) = launcher::entry_for_class(cls) {
        return e.name;
    }
    let tail = cls.rsplit('.').next().unwrap_or(cls);
    let mut c = tail.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// One tile, in the order the dock lays them out.
#[derive(Clone)]
pub enum Tile {
    Start,
    Divider,
    /// The taskbar's search tile (it opens the launcher, Windows 11's Start menu with its field).
    Search,
    Pin { index: usize, windows: Vec<String> },
    App { class: String, windows: Vec<String> },
    Desktop,
}

/// The tiles: Start, the pinned apps, the running apps not pinned, show
/// desktop; dividers between.
pub fn tiles(pinned: &[Pinned], shown: &[Client], desktop_tile: bool, taskbar: bool) -> Vec<Tile> {
    let mut out = vec![Tile::Start];
    if taskbar {
        out.push(Tile::Search);
    }
    let mut unpinned: Vec<String> = Vec::new();
    for c in shown {
        if !pinned.iter().any(|p| p.matches(&c.class)) && !unpinned.contains(&c.class) {
            unpinned.push(c.class.clone());
        }
    }
    if !pinned.is_empty() || !unpinned.is_empty() {
        out.push(Tile::Divider);
    }
    for (i, p) in pinned.iter().enumerate() {
        let windows = shown.iter().filter(|c| p.matches(&c.class)).map(|c| c.address.clone()).collect();
        out.push(Tile::Pin { index: i, windows });
    }
    if !unpinned.is_empty() && !pinned.is_empty() {
        out.push(Tile::Divider);
    }
    for cls in unpinned {
        let windows = shown.iter().filter(|c| c.class == cls).map(|c| c.address.clone()).collect();
        out.push(Tile::App { class: cls, windows });
    }
    // The taskbar has a sliver for it at its far end instead.
    if desktop_tile && !taskbar {
        out.push(Tile::Divider);
        out.push(Tile::Desktop);
    }
    out
}

fn sel(address: &str) -> String {
    let a = if address.starts_with("0x") { address.to_string() } else { format!("0x{address}") };
    hypr::lua_str(&format!("address:{a}"))
}

pub fn focus(address: &str, minimised: bool, current_ws: i64) {
    let s = sel(address);
    if minimised {
        // Back from the minimised workspace to the one in view.
        let ws = if current_ws > 0 { current_ws } else { 1 };
        if !grow_back(address, ws) {
            hypr::dispatch(
                &format!("hl.dsp.window.move({{ workspace = {ws}, follow = false, window = {s} }})"),
                &format!("movetoworkspacesilent {ws},address:{address}"),
            );
        }
    }
    hypr::dispatch(&format!("hl.dsp.focus({{ window = {s} }})"), &format!("focuswindow address:{address}"));
}

/// Back from the minimised workspace to workspace `ws`, without focusing it.
pub fn restore(address: &str, ws: i64) {
    if grow_back(address, ws) {
        return;
    }
    let s = sel(address);
    hypr::dispatch(
        &format!("hl.dsp.window.move({{ workspace = {ws}, follow = false, window = {s} }})"),
        &format!("movetoworkspacesilent {ws},address:{address}"),
    );
}

/// Where each window's dock icon is on the screen (logical pixels, in Hyprland's layout), kept
/// by the shell for the minimise animation to aim at.
static TARGETS: std::sync::Mutex<Vec<(String, (f64, f64))>> = std::sync::Mutex::new(Vec::new());

pub fn set_targets(t: Vec<(String, (f64, f64))>) {
    if let Ok(mut g) = TARGETS.lock() {
        *g = t;
    }
}

fn target_of(address: &str) -> Option<(f64, f64)> {
    TARGETS.lock().ok()?.iter().find(|(a, _)| a == address).map(|(_, p)| *p)
}

/// Each minimised window's size and place, and whether it floated: what it grows back to.
static REMEMBERED: std::sync::Mutex<Vec<(String, (f64, f64, f64, f64, bool))>> = std::sync::Mutex::new(Vec::new());

/// The curve of the minimise animation, and the unminimise one along it backwards: the middle
/// eases in and out, and the size leads the position a little, so the window gathers itself
/// before it travels, as it does on a Mac. `p` is 0 at the window, 1 at the icon.
fn glide(from: (f64, f64, f64, f64), icon: (f64, f64, f64, f64), p: f64) -> (f64, f64, f64, f64) {
    let ease = |t: f64| if t < 0.5 { 4.0 * t * t * t } else { 1.0 - (-2.0 * t + 2.0).powi(3) / 2.0 };
    let (e, es) = (ease(p.clamp(0.0, 1.0)), ease((p * 1.25).clamp(0.0, 1.0)));
    let (x, y, w, h) = from;
    let (cx, cy, tw, th) = icon;
    let (cw, ch) = (w + (tw - w) * es, h + (th - h) * es);
    let (ccx, ccy) = (x + w / 2.0 + (cx - x - w / 2.0) * e, y + h / 2.0 + (cy - y - h / 2.0) * e);
    (ccx - cw / 2.0, ccy - ch / 2.0, cw, ch)
}

/// Resize and move in one request, so a frame never has one without the other.
fn place(s: &str, x: f64, y: f64, w: f64, h: f64) {
    hypr::ask(&format!(
        "[[BATCH]]dispatch hl.dsp.window.resize({{ x = {}, y = {}, window = {s} }});dispatch hl.dsp.window.move({{ x = {}, y = {}, window = {s} }})",
        w.round(),
        h.round(),
        x.round(),
        y.round()
    ));
}

/// Hyprland's own smoothing for one window, off for the trip: the frames are drawn here.
fn no_anim(s: &str, on: bool) {
    hypr::ask(&format!("dispatch hl.dsp.window.set_prop({{ window = {s}, prop = \"no_anim\", value = \"{}\" }})", if on { 1 } else { 0 }));
}

/// The unminimise animation: the window grows out of its dock icon back to the size and place it
/// had. False when it doesn't apply, and the caller brings it back at once.
fn grow_back(address: &str, ws: i64) -> bool {
    if crate::theme::raw()["minimizeAnim"].as_str() == Some("fade") {
        return false;
    }
    let Some((x, y, w, h, floating)) = REMEMBERED.lock().ok().and_then(|mut g| g.iter().position(|(a, _)| a == address).map(|i| g.remove(i).1)) else { return false };
    let monitors = hypr::json("j/monitors");
    let mon = monitors.as_array().and_then(|a| a.iter().find(|m| m["activeWorkspace"]["id"].as_i64() == Some(ws)).or_else(|| a.first()));
    let Some(m) = mon else { return false };
    let scale = m["scale"].as_f64().unwrap_or(1.0).max(0.1);
    let (mx, my, mw, mh) = (m["x"].as_f64().unwrap_or(0.0), m["y"].as_f64().unwrap_or(0.0), m["width"].as_f64().unwrap_or(0.0) / scale, m["height"].as_f64().unwrap_or(0.0) / scale);
    let known = target_of(address);
    let (cx, cy) = known.unwrap_or((mx + mw / 2.0, my + mh - 30.0));
    let tw = if known.is_some() { 44.0_f64.min(w) } else { (w * 0.12).clamp(96.0, 220.0).min(w) };
    let th = (h * tw / w).max(24.0);
    let s = sel(address);
    let icon = (cx, cy, tw, th);
    let (ix, iy, iw, ih) = glide((x, y, w, h), icon, 1.0);

    // Out of the minimised workspace and straight to the icon, in one request: it is never seen
    // anywhere else.
    no_anim(&s, true);
    hypr::ask(&format!(
        "[[BATCH]]dispatch hl.dsp.window.move({{ workspace = {ws}, follow = false, window = {s} }});dispatch hl.dsp.window.float({{ action = \"enable\", window = {s} }});dispatch hl.dsp.window.resize({{ x = {}, y = {}, window = {s} }});dispatch hl.dsp.window.move({{ x = {}, y = {}, window = {s} }})",
        iw.round(),
        ih.round(),
        ix.round(),
        iy.round()
    ));
    let address = address.to_string();
    std::thread::spawn(move || {
        let dur = std::time::Duration::from_millis(270);
        let start = std::time::Instant::now();
        loop {
            let t = (start.elapsed().as_secs_f64() / dur.as_secs_f64()).min(1.0);
            // Quick off the icon, settling into place.
            let p = 1.0 - (1.0 - t).powi(2);
            let (gx, gy, gw, gh) = glide((x, y, w, h), icon, 1.0 - p);
            place(&s, gx, gy, gw, gh);
            if t >= 1.0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        place(&s, x, y, w, h);
        // Smoothing back on before it is tiled again: if the layout puts it somewhere else than
        // it was, it glides there instead of jumping.
        no_anim(&s, false);
        if !floating {
            hypr::dispatch(&format!("hl.dsp.window.float({{ action = \"disable\", window = {s} }})"), &format!("settiled address:{address}"));
        }
    });
    true
}

/// Puts a window away on the minimised workspace.
pub fn minimise(address: &str) {
    if !shrink_away(address) {
        put_away(address);
    }
}

fn put_away(address: &str) {
    let s = sel(address);
    hypr::dispatch(
        &format!("hl.dsp.window.move({{ workspace = \"{MINIMISED}\", follow = false, window = {s} }})"),
        &format!("movetoworkspacesilent {MINIMISED},address:{address}"),
    );
}

/// The minimise animation: the window shrinks toward the dock at the bottom of its screen
/// (Hyprland's own spring carries the move) instead of fading where it stands, and is put
/// away once it is small. A window that was tiled is floated for the trip and tiled again
/// out of sight; a floating one gets its size and place back, so both return as they were.
/// False when it doesn't apply (switched off, fullscreen, already away): the caller then
/// puts it away at once.
fn shrink_away(address: &str) -> bool {
    if crate::theme::raw()["minimizeAnim"].as_str() == Some("fade") {
        return false;
    }
    let clients = hypr::json("j/clients");
    let Some(c) = clients.as_array().and_then(|a| a.iter().find(|c| c["address"].as_str() == Some(address))) else { return false };
    if c["fullscreen"].as_i64().unwrap_or(0) != 0 || c["workspace"]["name"].as_str() == Some(MINIMISED) {
        return false;
    }
    let (ax, ay, aw, ah) = (c["at"][0].as_f64(), c["at"][1].as_f64(), c["size"][0].as_f64(), c["size"][1].as_f64());
    let (Some(x), Some(y), Some(w), Some(h)) = (ax, ay, aw, ah) else { return false };
    if w < 80.0 || h < 60.0 {
        return false;
    }
    let floating = c["floating"] == true;
    let mon = c["monitor"].as_i64().unwrap_or(-1);
    let monitors = hypr::json("j/monitors");
    let Some(m) = monitors.as_array().and_then(|a| a.iter().find(|m| m["id"].as_i64() == Some(mon))) else { return false };
    let scale = m["scale"].as_f64().unwrap_or(1.0).max(0.1);
    let (mx, my, mw, mh) = (m["x"].as_f64().unwrap_or(0.0), m["y"].as_f64().unwrap_or(0.0), m["width"].as_f64().unwrap_or(0.0) / scale, m["height"].as_f64().unwrap_or(0.0) / scale);
    if mw < 100.0 || mh < 100.0 {
        return false;
    }
    // Into its icon on the dock, as small as the icon; failing that, down at the bottom centre.
    let (cx, cy) = target_of(address).unwrap_or((mx + mw / 2.0, my + mh - 30.0));
    let tw = if target_of(address).is_some() { 44.0_f64.min(w) } else { (w * 0.12).clamp(96.0, 220.0).min(w) };
    let th = (h * tw / w).max(24.0);

    if let Ok(mut g) = REMEMBERED.lock() {
        g.retain(|(a, _)| a != address);
        g.push((address.to_string(), (x, y, w, h, floating)));
    }
    let address = address.to_string();
    let s = sel(&address);
    let icon = (cx, cy, tw, th);
    std::thread::spawn(move || {
        no_anim(&s, true);
        if !floating {
            hypr::dispatch(&format!("hl.dsp.window.float({{ action = \"enable\", window = {s} }})"), &format!("setfloating address:{address}"));
            // It keeps where it stood, rather than jumping to a floating size.
            place(&s, x, y, w, h);
        }
        let dur = std::time::Duration::from_millis(270);
        let start = std::time::Instant::now();
        loop {
            let t = (start.elapsed().as_secs_f64() / dur.as_secs_f64()).min(1.0);
            let (gx, gy, gw, gh) = glide((x, y, w, h), icon, t);
            place(&s, gx, gy, gw, gh);
            if t >= 1.0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        put_away(&address);
        std::thread::sleep(std::time::Duration::from_millis(40));
        if floating {
            place(&s, x, y, w, h);
        } else {
            hypr::dispatch(&format!("hl.dsp.window.float({{ action = \"disable\", window = {s} }})"), &format!("settiled address:{address}"));
        }
        no_anim(&s, false);
    });
    true
}

pub fn close(address: &str) {
    let s = sel(address);
    hypr::dispatch(&format!("hl.dsp.window.close({{ window = {s} }})"), &format!("closewindow address:{address}"));
}

/// Show desktop: to the stash workspace (99) and back.
pub fn toggle_desktop() {
    let ws = hypr::json("j/activeworkspace")["id"].as_i64().unwrap_or(1);
    if ws == 99 {
        hypr::dispatch("hl.dsp.focus({ workspace = \"previous\" })", "workspace previous");
    } else {
        hypr::dispatch("hl.dsp.focus({ workspace = 99 })", "workspace 99");
    }
}

/// Activates an app's windows as Compositor.activateOrMinimise: the next
/// one after the focused one; with one window, already focused, in the
/// Windows-style window mode, minimise it.
pub fn activate(windows: &[String], all: &[Client], active: &str, windows_mode: bool, current_ws: i64) {
    let at = windows.iter().position(|a| a == active && !all.iter().any(|c| &c.address == a && c.minimised));
    if let Some(i) = at {
        if windows.len() == 1 && windows_mode {
            minimise(&windows[i]);
            return;
        }
    }
    let next = at.map(|i| &windows[(i + 1) % windows.len()]).or(windows.first());
    if let Some(a) = next {
        let min = all.iter().any(|c| &c.address == a && c.minimised);
        focus(a, min, current_ws);
    }
}

/// The command that opens a pinned app (its own, or the shell's tile's).
pub fn command_for(p: &Pinned) -> Option<Vec<String>> {
    if p.exec.is_empty() { launcher::tile_command(&p.key) } else { Some(p.exec.clone()) }
}

/// Pins a running app's class to the end of the dock, as Apps.pinClass.
pub fn pin_class(raw: &Value, cls: &str) {
    let mut list = launcher::pinned(raw);
    let key = format!("app:{cls}");
    if list.iter().any(|p| p.key == key) {
        return;
    }
    let entry = launcher::entry_for_class(cls);
    list.push(Pinned {
        key,
        label: entry.as_ref().map(|e| e.name.clone()).unwrap_or_else(|| label_for(cls)),
        icon: launcher::glyph_for_class(cls).to_string(),
        exec: entry.map(|e| e.exec).filter(|e| !e.is_empty()).unwrap_or_else(|| vec![cls.to_string()]),
        matcher: format!("^{}$", regex::escape(cls)),
    });
    launcher::save_pinned(&list);
}

/// The class a desktop entry's windows carry: its StartupWMClass, else its file's name.
fn entry_class(e: &launcher::Entry) -> String {
    if e.class.is_empty() { e.id.trim_end_matches(".desktop").to_string() } else { e.class.clone() }
}

/// Whether the dock already has this application pinned.
pub fn is_pinned_entry(raw: &Value, e: &launcher::Entry) -> bool {
    let key = format!("app:{}", entry_class(e));
    launcher::pinned(raw).iter().any(|p| p.key == key || (!e.exec.is_empty() && p.exec == e.exec))
}

/// Pins an application from the launcher's results, at the end of the dock.
pub fn pin_entry(raw: &Value, e: &launcher::Entry) {
    if is_pinned_entry(raw, e) {
        return;
    }
    let cls = entry_class(e);
    let mut names = vec![regex::escape(&cls)];
    let stem = e.id.trim_end_matches(".desktop");
    if !stem.is_empty() && stem != cls {
        names.push(regex::escape(stem));
    }
    let mut list = launcher::pinned(raw);
    list.push(Pinned {
        key: format!("app:{cls}"),
        label: e.name.clone(),
        icon: launcher::glyph_for_class(&cls).to_string(),
        exec: e.exec.clone(),
        matcher: format!("^(?:{})$", names.join("|")),
    });
    launcher::save_pinned(&list);
}

pub fn unpin_entry(raw: &Value, e: &launcher::Entry) {
    let key = format!("app:{}", entry_class(e));
    let list: Vec<Pinned> = launcher::pinned(raw).into_iter().filter(|p| !(p.key == key || (!e.exec.is_empty() && p.exec == e.exec))).collect();
    launcher::save_pinned(&list);
}

pub fn unpin(raw: &Value, key: &str) {
    let list: Vec<Pinned> = launcher::pinned(raw).into_iter().filter(|p| p.key != key).collect();
    launcher::save_pinned(&list);
}

/// Puts a pin in the slot another one holds (a drag and drop), the rest shifting.
pub fn move_pin_to(raw: &Value, key: &str, to: usize) {
    let mut list = launcher::pinned(raw);
    let Some(from) = list.iter().position(|p| p.key == key) else { return };
    let to = to.min(list.len().saturating_sub(1));
    if to != from {
        let p = list.remove(from);
        list.insert(to, p);
        launcher::save_pinned(&list);
    }
}

pub fn move_pin(raw: &Value, key: &str, by: i32) {
    let mut list = launcher::pinned(raw);
    let Some(from) = list.iter().position(|p| p.key == key) else { return };
    let to = (from as i32 + by).clamp(0, list.len() as i32 - 1) as usize;
    if to != from {
        let p = list.remove(from);
        list.insert(to, p);
        launcher::save_pinned(&list);
    }
}

/// Re-points a tile at another application, keeping its slot (Apps.assign).
/// What it runs stays unless something new is given.
pub fn assign(raw: &Value, key: &str, label: &str, exec: Vec<String>, icon: &str, cls: &str) {
    let mut list = launcher::pinned(raw);
    let Some(p) = list.iter_mut().find(|p| p.key == key) else { return };
    let source = if !cls.is_empty() { cls.to_string() } else { exec.first().cloned().unwrap_or_default() };
    if !label.is_empty() {
        p.label = label.to_string();
    }
    if !icon.is_empty() {
        p.icon = icon.to_string();
    }
    if !exec.is_empty() {
        p.exec = exec;
    }
    p.matcher = if source.is_empty() { "$^".into() } else { format!("^{}$", regex::escape(&source)) };
    launcher::save_pinned(&list);
}

/// Just the picture on a tile (Apps.setIcon).
pub fn set_icon(raw: &Value, key: &str, icon: &str) {
    let mut list = launcher::pinned(raw);
    if let Some(p) = list.iter_mut().find(|p| p.key == key) {
        p.icon = icon.to_string();
        launcher::save_pinned(&list);
    }
}
