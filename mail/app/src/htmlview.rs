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

pub struct Rendered {
    /// Logical size of the whole message.
    pub w: f32,
    pub h: f32,
    /// Each strip with its logical height.
    pub strips: Vec<(Arc<RenderImage>, f32)>,
}

enum Req {
    Render { id: i64, width: u32, scale: f32, html: String, reply: oneshot::Sender<Option<Rendered>> },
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

fn render(p: &mut Proc, id: i64, width: u32, scale: f32, html: &str) -> Option<Rendered> {
    write!(p.stdin, "R {id} {width} {scale} {}\n", html.len()).ok()?;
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
    Some(Rendered { w: pw as f32 / scale, h: total, strips })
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
                    Req::Render { id, width, scale, html, reply } => {
                        let r = proc.as_mut().and_then(|p| render(p, id, width, scale, &html));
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

    pub fn render(&self, id: i64, width: u32, scale: f32, html: String) -> oneshot::Receiver<Option<Rendered>> {
        let (reply, rx) = oneshot::channel();
        let _ = self.tx.send(Req::Render { id, width, scale, html, reply });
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
