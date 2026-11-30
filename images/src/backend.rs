//! What the viewer does with files: the folder's pictures in natural order,
//! their details, and the things the buttons ask of the system.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const SUFFIXES: &[&str] = &["png", "jpg", "jpeg", "jfif", "gif", "webp", "bmp", "tif", "tiff", "ico", "svg", "svgz"];

pub fn is_image(p: &Path) -> bool {
    p.is_file() && p.extension().and_then(|e| e.to_str()).is_some_and(|e| SUFFIXES.contains(&e.to_lowercase().as_str()))
}

/// "photo 2" before "photo 10": runs of digits compare as numbers, the rest
/// without regard to case.
pub fn natural_less(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i].is_ascii_digit() && b[j].is_ascii_digit() {
            let (mut si, mut sj) = (i, j);
            while si < a.len() && a[si] == '0' { si += 1; }
            while sj < b.len() && b[sj] == '0' { sj += 1; }
            let (mut ei, mut ej) = (si, sj);
            while ei < a.len() && a[ei].is_ascii_digit() { ei += 1; }
            while ej < b.len() && b[ej].is_ascii_digit() { ej += 1; }
            if ei - si != ej - sj { return ei - si < ej - sj; }
            let (x, y): (String, String) = (a[si..ei].iter().collect(), b[sj..ej].iter().collect());
            if x != y { return x < y; }
            i = ei;
            j = ej;
            continue;
        }
        let (ca, cb) = (a[i].to_lowercase().next().unwrap_or(a[i]), b[j].to_lowercase().next().unwrap_or(b[j]));
        if ca != cb { return ca < cb; }
        i += 1;
        j += 1;
    }
    if (a.len() - i) != (b.len() - j) { return (a.len() - i) < (b.len() - j); }
    a < b
}

/// Every picture in the folder of `path` (or in `path`, if it is a folder).
pub fn siblings(path: &Path) -> Vec<PathBuf> {
    let dir = if path.is_dir() { path.to_path_buf() } else { path.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from(".")) };
    let mut v: Vec<PathBuf> = std::fs::read_dir(&dir).map(|d| d.flatten().map(|e| e.path()).filter(|p| is_image(p)).collect()).unwrap_or_default();
    v.sort_by(|a, b| {
        let (x, y) = (a.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), b.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
        if natural_less(&x, &y) { std::cmp::Ordering::Less } else if natural_less(&y, &x) { std::cmp::Ordering::Greater } else { std::cmp::Ordering::Equal }
    });
    v
}

pub struct Info {
    pub name: String,
    pub folder: String,
    pub bytes: u64,
    pub modified: String,
}

pub fn info(path: &Path) -> Info {
    let md = std::fs::metadata(path).ok();
    let secs = md.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
    let modified = Command::new("date").arg("-d").arg(format!("@{secs}")).arg("+%-d %b %Y, %H:%M").output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    Info {
        name: path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
        folder: path.parent().map(|p| p.display().to_string()).unwrap_or_default(),
        bytes: md.map(|m| m.len()).unwrap_or(0),
        modified,
    }
}

pub fn trash(path: &Path) -> bool {
    Command::new("gio").arg("trash").arg(path).status().is_ok_and(|s| s.success())
}

/// The picture on the clipboard, as PNG.
pub fn copy_image(path: &Path) -> bool {
    let Some(l) = crate::decode::load(path) else { return false };
    let Some(bytes) = l.image.as_bytes(0) else { return false };
    // Back to RGBA for the encoder.
    let mut rgba = bytes.to_vec();
    for px in rgba.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    let Some(img) = image::RgbaImage::from_raw(l.w, l.h, rgba) else { return false };
    let mut png = Vec::new();
    if img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).is_err() {
        return false;
    }
    let Ok(mut child) = Command::new("wl-copy").args(["--type", "image/png"]).stdin(Stdio::piped()).spawn() else { return false };
    if let Some(mut sin) = child.stdin.take() {
        let _ = sin.write_all(&png);
    }
    true
}

pub fn show_in_folder(path: &Path) {
    let uri = format!("file://{}", path.display());
    let ok = Command::new("dbus-send")
        .args(["--session", "--dest=org.freedesktop.FileManager1", "--type=method_call", "/org/freedesktop/FileManager1", "org.freedesktop.FileManager1.ShowItems"])
        .arg(format!("array:string:{uri}"))
        .arg("string:")
        .spawn()
        .is_ok();
    if !ok {
        let _ = Command::new("xdg-open").arg(path.parent().unwrap_or(Path::new("."))).spawn();
    }
}

/// The shell's wallpaper, through the command file it reads.
pub fn set_wallpaper(path: &Path) -> bool {
    let Ok(rt) = std::env::var("XDG_RUNTIME_DIR") else { return false };
    let f = format!("{rt}/hyprshell.cmd");
    if !Path::new(&f).exists() {
        return false;
    }
    std::fs::OpenOptions::new().append(true).open(f).and_then(|mut f| writeln!(f, "setWallpaper {}", path.display())).is_ok()
}

/// Files' own dialog: the path chosen, if one was.
pub fn pick(start_dir: Option<&Path>) -> Option<PathBuf> {
    let patterns: Vec<String> = SUFFIXES.iter().map(|s| format!("*.{s}")).collect();
    let mut c = Command::new("hyprshell-files");
    c.args(["--pick", "--filter"]).arg(format!("Pictures:{}", patterns.join(" ")));
    if let Some(d) = start_dir {
        c.arg(d);
    }
    let out = c.output().ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout).lines().next().map(PathBuf::from).filter(|p| !p.as_os_str().is_empty())
}
