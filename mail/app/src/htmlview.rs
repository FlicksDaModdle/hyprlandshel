//! Formatted mail. The HTML is drawn by `hyprshell-mail-html` (Blitz: Stylo,
//! Firefox's CSS engine, and Taffy layout), off the UI thread, and comes back
//! as pictures this window shows. Clicks on them are turned into links by the
//! same helper. Nothing in a message runs, and pictures that live on the web
//! stay unloaded.

use futures::channel::oneshot;
use gpui::RenderImage;
use image::{Frame, RgbaImage};
use smallvec::SmallVec;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{mpsc, Arc};

/// One line of text as laid out: clusters of (text, x, width, link index or -1).
pub struct Line {
    pub y: f32,
    pub h: f32,
    pub root: i64,
    pub c: Vec<(String, f32, f32, i64)>,
}

pub struct Rendered {
    /// Drawn without the web pictures while they download; the full one follows.
    pub partial: bool,
    /// Pictures from the web that were left out.
    pub blocked: usize,
    pub lines: Vec<Line>,
    pub links: Vec<String>,
    /// Logical size of the whole message.
    pub w: f32,
    pub h: f32,
    /// Each strip with its logical height.
    pub strips: Vec<(Arc<RenderImage>, f32)>,
}

enum Req {
    Render { id: i64, width: u32, scale: f32, html: String, allow: bool, reply: oneshot::Sender<Option<Rendered>> },
    Link { id: i64, x: f32, y: f32, reply: oneshot::Sender<Option<String>> },
}

#[derive(Clone)]
pub struct Html {
    tx: mpsc::Sender<Req>,
}

struct Proc {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    /// Messages the helper still holds, so a link question isn't asked of a fresh process.
    known: Vec<i64>,
}

fn spawn() -> Option<Proc> {
    let sibling = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("hyprshell-mail-html")));
    let mut cmd = match sibling.filter(|p| p.exists()) {
        Some(p) => Command::new(p),
        None => Command::new("hyprshell-mail-html"),
    };
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let stdin = child.stdin.take()?;
    let stdout = BufReader::new(child.stdout.take()?);
    Some(Proc { child, stdin, stdout, known: vec![] })
}

fn render(p: &mut Proc, id: i64, width: u32, scale: f32, html: &str, allow: bool) -> Option<Rendered> {
    write!(p.stdin, "R {id} {width} {scale} {} {}\n", html.len(), allow as u8).ok()?;
    p.stdin.write_all(html.as_bytes()).ok()?;
    p.stdin.flush().ok()?;
    let mut line = String::new();
    p.stdout.read_line(&mut line).ok()?;
    let head: serde_json::Value = serde_json::from_str(&line).ok()?;
    let pw = head["w"].as_u64()? as u32;
    let mut strips = vec![];
    let mut total = 0.0;
    for sh in head["strips"].as_array()? {
        let sh = sh.as_u64()? as u32;
        let mut buf = vec![0u8; (pw * sh * 4) as usize];
        p.stdout.read_exact(&mut buf).ok()?;
        let img = RgbaImage::from_raw(pw, sh, buf)?;
        let image = Arc::new(RenderImage::new(SmallVec::from_elem(Frame::new(img), 1)));
        let lh = sh as f32 / scale;
        total += lh;
        strips.push((image, lh));
    }
    if !p.known.contains(&id) {
        p.known.push(id);
    }
    // Where the text sits, for selecting and copying it.
    write!(p.stdin, "T {id}\n").ok()?;
    p.stdin.flush().ok()?;
    let mut line = String::new();
    p.stdout.read_line(&mut line).ok()?;
    let t: serde_json::Value = serde_json::from_str(&line).ok()?;
    let lines = t["lines"].as_array()?.iter().filter_map(|l| {
        let c = l["c"].as_array()?.iter().filter_map(|c| Some((c[0].as_str()?.to_string(), c[1].as_f64()? as f32, c[2].as_f64()? as f32, c[3].as_i64()?))).collect();
        Some(Line { y: l["y"].as_f64()? as f32, h: l["h"].as_f64()? as f32, root: l["root"].as_i64()?, c })
    }).collect();
    let links = t["links"].as_array()?.iter().filter_map(|l| l.as_str().map(str::to_string)).collect();
    Some(Rendered { partial: false, blocked: head["blocked"].as_u64().unwrap_or(0) as usize, w: pw as f32 / scale, h: total, strips, lines, links })
}

fn link(p: &mut Proc, id: i64, x: f32, y: f32) -> Option<String> {
    if !p.known.contains(&id) {
        return None;
    }
    write!(p.stdin, "L {id} {x} {y}\n").ok()?;
    p.stdin.flush().ok()?;
    let mut line = String::new();
    p.stdout.read_line(&mut line).ok()?;
    let v: serde_json::Value = serde_json::from_str(&line).ok()?;
    v["href"].as_str().map(str::to_string)
}

impl Html {
    pub fn start() -> Html {
        let (tx, rx) = mpsc::channel::<Req>();
        std::thread::spawn(move || {
            let mut proc: Option<Proc> = None;
            while let Ok(req) = rx.recv() {
                if proc.is_none() {
                    proc = spawn();
                }
                match req {
                    Req::Render { id, width, scale, html, allow, reply } => {
                        let r = proc.as_mut().and_then(|p| render(p, id, width, scale, &html, allow));
                        if r.is_none() {
                            // A helper that stopped answering is replaced next time.
                            if let Some(mut p) = proc.take() {
                                let _ = p.child.kill();
                            }
                        }
                        let _ = reply.send(r);
                    }
                    Req::Link { id, x, y, reply } => {
                        let _ = reply.send(proc.as_mut().and_then(|p| link(p, id, x, y)));
                    }
                }
            }
        });
        Html { tx }
    }

    pub fn render(&self, id: i64, width: u32, scale: f32, html: String, allow: bool) -> oneshot::Receiver<Option<Rendered>> {
        let (reply, rx) = oneshot::channel();
        let _ = self.tx.send(Req::Render { id, width, scale, html, allow, reply });
        rx
    }

    pub fn link(&self, id: i64, x: f32, y: f32) -> oneshot::Receiver<Option<String>> {
        let (reply, rx) = oneshot::channel();
        let _ = self.tx.send(Req::Link { id, x, y, reply });
        rx
    }
}

/// Mail without real formatting reads better as the text it is.
pub fn worth_rendering(html: &str) -> bool {
    !html.trim().is_empty()
}

/// A place between two characters: the line, and how many clusters come before it.
pub type Pos = (usize, usize);

impl Rendered {
    /// The nearest place to a point (message pixels).
    pub fn pos_at(&self, x: f32, y: f32) -> Option<Pos> {
        if self.lines.is_empty() {
            return None;
        }
        let mut best = 0;
        let mut dist = f32::MAX;
        for (i, l) in self.lines.iter().enumerate() {
            let d = if y < l.y { l.y - y } else if y > l.y + l.h { y - l.y - l.h } else { 0.0 };
            if d < dist {
                dist = d;
                best = i;
            }
        }
        let l = &self.lines[best];
        let mut n = 0;
        for (i, c) in l.c.iter().enumerate() {
            if x > c.1 + c.2 / 2.0 {
                n = i + 1;
            }
        }
        Some((best, n))
    }

    /// The link at a point, if the pointer is on linked text.
    pub fn link_at(&self, x: f32, y: f32) -> Option<&str> {
        let l = self.lines.iter().find(|l| y >= l.y && y <= l.y + l.h)?;
        let c = l.c.iter().find(|c| x >= c.1 && x <= c.1 + c.2)?;
        usize::try_from(c.3).ok().and_then(|i| self.links.get(i)).map(String::as_str)
    }

    /// The word around a place.
    pub fn word_at(&self, p: Pos) -> (Pos, Pos) {
        let l = &self.lines[p.0];
        let i = p.1.min(l.c.len().saturating_sub(1));
        let word = |s: &str| s.chars().any(|c| c.is_alphanumeric());
        if l.c.is_empty() || !word(&l.c[i].0) {
            return (p, (p.0, (p.1 + 1).min(l.c.len())));
        }
        let (mut a, mut b) = (i, i + 1);
        while a > 0 && word(&l.c[a - 1].0) {
            a -= 1;
        }
        while b < l.c.len() && word(&l.c[b].0) {
            b += 1;
        }
        ((p.0, a), (p.0, b))
    }

    /// The whole paragraph (lines of one block) around a place.
    pub fn block_at(&self, p: Pos) -> (Pos, Pos) {
        let root = self.lines[p.0].root;
        let mut a = p.0;
        while a > 0 && self.lines[a - 1].root == root {
            a -= 1;
        }
        let mut b = p.0;
        while b + 1 < self.lines.len() && self.lines[b + 1].root == root {
            b += 1;
        }
        ((a, 0), (b, self.lines[b].c.len()))
    }

    pub fn all(&self) -> (Pos, Pos) {
        ((0, 0), (self.lines.len().saturating_sub(1), self.lines.last().map(|l| l.c.len()).unwrap_or(0)))
    }

    /// The highlight rectangles (x, y, w, h) for a selection.
    pub fn rects(&self, a: Pos, b: Pos) -> Vec<(f32, f32, f32, f32)> {
        let (s, e) = if a <= b { (a, b) } else { (b, a) };
        let mut out = vec![];
        for li in s.0..=e.0.min(self.lines.len().saturating_sub(1)) {
            let l = &self.lines[li];
            let from = if li == s.0 { s.1 } else { 0 };
            let to = if li == e.0 { e.1 } else { l.c.len() };
            if from >= to || l.c.is_empty() {
                continue;
            }
            let x0 = l.c[from].1;
            let last = &l.c[to - 1];
            out.push((x0, l.y, last.1 + last.2 - x0, l.h));
        }
        out
    }

    /// The selected text: wrapped lines join with a space, separate blocks with a new line.
    pub fn text(&self, a: Pos, b: Pos) -> String {
        let (s, e) = if a <= b { (a, b) } else { (b, a) };
        let mut out = String::new();
        let mut prev_root = None;
        for li in s.0..=e.0.min(self.lines.len().saturating_sub(1)) {
            let l = &self.lines[li];
            let from = if li == s.0 { s.1 } else { 0 };
            let to = if li == e.0 { e.1 } else { l.c.len() };
            if from >= to {
                continue;
            }
            if let Some(r) = prev_root {
                if r != l.root {
                    out.push('\n');
                } else if !out.ends_with(char::is_whitespace) {
                    out.push(' ');
                }
            }
            prev_root = Some(l.root);
            for c in &l.c[from..to] {
                out.push_str(&c.0);
            }
        }
        out
    }
}
