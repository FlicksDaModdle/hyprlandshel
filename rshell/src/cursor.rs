//! The pointer, in the shell's accent colour (services/Cursor.qml).
//!
//! hyprshell-cursors draws the set (its shapes.rs) in the accent and turns
//! it into a theme in ~/.local/share/icons/Hyprshell — hyprcursor for
//! Hyprland and the apps that ask it by name, XCursor for those that load
//! one themselves — and then it is put in use everywhere an app reads it
//! from (see `USE`). Rebuilt when the accent, light or dark, the body or
//! the size change, after a moment's pause so dragging through accents
//! builds it once. "System" puts the chosen system theme back the same way.

use crate::theme::{Rgba, Theme};
use serde_json::Value;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}
fn env_dir(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home().join(fallback))
}

/// hyprshell-cursors: beside this shell's own binary, where the installer
/// puts the shell's tools, or on PATH.
fn tool() -> Option<PathBuf> {
    let mut places = Vec::new();
    if let Ok(me) = std::fs::read_link("/proc/self/exe") {
        if let Some(d) = me.parent() {
            places.push(d.join("hyprshell-cursors"));
        }
    }
    places.push(env_dir("XDG_CONFIG_HOME", ".config").join("quickshell/hyprshell/bin/hyprshell-cursors"));
    places.push(env_dir("XDG_DATA_HOME", ".local/share").join("hyprshell/rust/bin/hyprshell-cursors"));
    if let Some(path) = std::env::var_os("PATH") {
        places.extend(std::env::split_paths(&path).map(|d| d.join("hyprshell-cursors")));
    }
    places.into_iter().find(|p| p.is_file())
}

fn hex(c: Rgba) -> String {
    format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2)
}

/// Puts a theme in use, by name: Hyprland's own pointer (and its
/// environment, for what it starts from now on), a session.env that
/// hyprland.lua and launched apps read, the systemd and D-Bus environment,
/// X resources, GTK, KDE's kcminputrc, and ~/.icons/default when it is not
/// someone else's.
const USE: &str = r##"name=$1 size=$2 ours=$3 envf=$4
if command -v hyprctl >/dev/null 2>&1; then echo "hyprctl:$(hyprctl setcursor "$name" "$size" 2>&1 | head -n1)"
  hyprctl eval "hl.env(\"XCURSOR_THEME\", \"$name\") hl.env(\"XCURSOR_SIZE\", \"$size\") hl.env(\"HYPRCURSOR_THEME\", \"$name\") hl.env(\"HYPRCURSOR_SIZE\", \"$size\")" >/dev/null 2>&1
else echo "hyprctl:-"; fi
mkdir -p "$(dirname "$envf")" && printf "export XCURSOR_THEME=\"%s\" XCURSOR_SIZE=%s HYPRCURSOR_THEME=\"%s\" HYPRCURSOR_SIZE=%s\n" "$name" "$size" "$name" "$size" > "$envf"
export XCURSOR_THEME="$name" XCURSOR_SIZE="$size" HYPRCURSOR_THEME="$name" HYPRCURSOR_SIZE="$size"
if command -v dbus-update-activation-environment >/dev/null 2>&1; then
  dbus-update-activation-environment --systemd XCURSOR_THEME XCURSOR_SIZE HYPRCURSOR_THEME HYPRCURSOR_SIZE >/dev/null 2>&1
elif command -v systemctl >/dev/null 2>&1; then
  systemctl --user import-environment XCURSOR_THEME XCURSOR_SIZE HYPRCURSOR_THEME HYPRCURSOR_SIZE >/dev/null 2>&1
fi
if command -v xrdb >/dev/null 2>&1 && [ -n "$DISPLAY" ]; then
  printf "Xcursor.theme: %s\nXcursor.size: %s\n" "$name" "$size" | xrdb -merge 2>/dev/null
fi
if command -v gsettings >/dev/null 2>&1; then
  gsettings set org.gnome.desktop.interface cursor-theme "$name" 2>/dev/null
  gsettings set org.gnome.desktop.interface cursor-size "$size" 2>/dev/null
fi
for k in kwriteconfig6 kwriteconfig5; do
  if command -v $k >/dev/null 2>&1; then
    $k --file kcminputrc --group Mouse --key cursorTheme "$name"
    $k --file kcminputrc --group Mouse --key cursorSize "$size"; break
  fi
done
d="$HOME/.icons/default"; f="$d/index.theme"
if [ ! -e "$f" ] || grep -q "^# hyprshell" "$f"; then
  if [ "$ours" = 1 ]; then
    mkdir -p "$d" && printf "# hyprshell: the accent cursor (Settings → Appearance)\n[Icon Theme]\nName=Default\nInherits=%s\n" "$name" > "$f"
  else rm -f "$f"; fi
fi"##;

fn use_theme(name: &str, size: u32) {
    let envf = env_dir("XDG_STATE_HOME", ".local/state").join("hyprshell/session.env");
    let out = std::process::Command::new("sh")
        .args(["-c", USE, "sh", name, &size.to_string(), if name == "Hyprshell" { "1" } else { "0" }])
        .arg(&envf)
        .stderr(std::process::Stdio::null())
        .output();
    let said = out.map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    let reply = said.lines().find_map(|l| l.strip_prefix("hyprctl:")).unwrap_or("").trim().to_string();
    eprintln!("cursor: {name} at {size} in use (hyprctl said {reply:?})");
}

#[derive(Default)]
pub struct Cursor {
    /// What the pointer was last built or set for.
    done: String,
    /// What it should be, and when the wait for it is over.
    want: Option<(String, Instant)>,
}

impl Cursor {
    /// What the theme asks for: "accent:<body><outline><accent><size>" or
    /// "system:<name><size>".
    fn key(t: &Theme, raw: &Value) -> (String, bool, [String; 3], u32, String) {
        let size = raw["cursorSize"].as_u64().unwrap_or(24).clamp(16, 96) as u32;
        let accent = raw["cursorTheme"].as_str().unwrap_or("accent") == "accent";
        let dark_body = match raw["cursorFill"].as_str().unwrap_or("auto") {
            "dark" => true,
            "light" => false,
            _ => t.dark,
        };
        let base = if dark_body { "#161515" } else { "#ffffff" };
        let ink = if dark_body { "#ffffff" } else { "#1a1919" };
        let system = raw["cursorSystemTheme"].as_str().filter(|s| !s.is_empty()).unwrap_or("Adwaita").to_string();
        let colours = [base.to_string(), ink.to_string(), hex(t.accent)];
        let key = if accent { format!("accent:{}{}{}{size}", colours[0], colours[1], colours[2]) } else { format!("system:{system}{size}") };
        (key, accent, colours, size, system)
    }

    /// Called with each theme read: a change waits a moment, then is built.
    pub fn follow(&mut self, t: &Theme, raw: &Value) {
        let (key, ..) = Self::key(t, raw);
        // Nothing to do at start-up for the system theme: it is what the
        // session already has.
        if self.done.is_empty() && key.starts_with("system:") {
            self.done = key;
            return;
        }
        if key != self.done && self.want.as_ref().map(|w| &w.0) != Some(&key) {
            self.want = Some((key, Instant::now() + Duration::from_millis(900)));
        }
    }

    /// When the loop should look again.
    pub fn due(&self) -> Option<Duration> {
        self.want.as_ref().map(|w| w.1.saturating_duration_since(Instant::now()))
    }

    /// Builds and puts in use what was asked for, once its wait is over.
    pub fn step(&mut self, t: &Theme, raw: &Value) {
        let Some((key, at)) = self.want.clone() else { return };
        if Instant::now() < at {
            return;
        }
        self.want = None;
        let (now, accent, colours, size, system) = Self::key(t, raw);
        if now != key {
            return self.follow(t, raw);
        }
        self.done = key;
        std::thread::spawn(move || {
            if !accent {
                use_theme(&system, size);
                return;
            }
            let Some(tool) = tool() else {
                eprintln!("cursor: hyprshell-cursors isn't installed (shell/install.sh builds it)");
                return;
            };
            let dir = env_dir("XDG_DATA_HOME", ".local/share").join("icons/Hyprshell");
            let out = std::process::Command::new(&tool).arg("--draw").args(&colours).arg(size.to_string()).arg(&dir).output();
            match out {
                Ok(o) if o.status.success() => use_theme("Hyprshell", size),
                Ok(o) => eprintln!("cursor: hyprshell-cursors: {}", String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("failed")),
                Err(e) => eprintln!("cursor: can't run {}: {e}", tool.display()),
            }
        });
    }
}
