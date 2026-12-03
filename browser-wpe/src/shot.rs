//! Screenshots of the page: all of it, top to bottom, or what is in view. A PNG in
//! Pictures/Screenshots, on the clipboard too.

use crate::engine::Cmd;
use crate::{web, Browser};
use gpui::Context;
use std::io::Write;

/// BGRA as the engine gives it (its alpha premultiplied) into a PNG at `path`.
fn write_png(w: u32, h: u32, stride: usize, bgra: &[u8], path: &str) -> Result<Vec<u8>, String> {
    if w == 0 || h == 0 || stride < w as usize * 4 || bgra.len() < stride * (h as usize - 1) + w as usize * 4 {
        return Err("the picture came out wrong".into());
    }
    let mut rgb = Vec::with_capacity(w as usize * h as usize * 3);
    for y in 0..h as usize {
        for p in bgra[y * stride..y * stride + w as usize * 4].chunks_exact(4) {
            // (Over white, as a page with nothing behind it is seen.)
            let under = 255 - p[3] as u16;
            rgb.extend([p[2], p[1], p[0]].map(|c| (c as u16 + under).min(255) as u8));
        }
    }
    let img = image::RgbImage::from_raw(w, h, rgb).ok_or("the picture came out wrong")?;
    let mut png = std::io::Cursor::new(Vec::new());
    img.write_to(&mut png, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    let png = png.into_inner();
    if let Some(d) = std::path::Path::new(path).parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, &png).map_err(|e| e.to_string())?;
    Ok(png)
}

fn copy_png(png: &[u8]) -> bool {
    let Ok(mut c) = std::process::Command::new("wl-copy").args(["-t", "image/png"]).stdin(std::process::Stdio::piped()).spawn() else { return false };
    let ok = c.stdin.take().is_some_and(|mut i| i.write_all(png).is_ok());
    std::thread::spawn(move || {
        let _ = c.wait();
    });
    ok
}

/// A name for the file: the site, and when.
fn path_for(uri: &str) -> String {
    let home = crate::home_var().unwrap_or_default();
    let host: String = web::split_uri(uri).0.split(':').next().unwrap_or("").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-').take(60).collect();
    let host = if host.is_empty() { "page".to_string() } else { host };
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let now = unsafe { libc::time(std::ptr::null_mut()) };
    unsafe { libc::localtime_r(&now, &mut tm) };
    let stamp = format!("{:04}-{:02}-{:02} {:02}.{:02}.{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec);
    format!("{home}/Pictures/Screenshots/{host} {stamp}.png")
}

impl Browser {
    pub fn screenshot(&mut self, full: bool, cx: &mut Context<Self>) {
        self.close_menus();
        let id = self.current;
        if self.tabs.iter().any(|t| t.id == id && (t.internal || t.lazy || web::is_newtab(&t.uri))) {
            self.say("Screenshots are of web pages", cx);
            return;
        }
        self.engine.send(Cmd::Shot { id, full });
        cx.notify();
    }

    pub fn finish_shot(&mut self, id: u64, picture: Option<(u32, u32, usize, Vec<u8>)>, cx: &mut Context<Self>) {
        let Some((w, h, stride, bgra)) = picture else {
            self.say("The page couldn't be captured (a very long one may be too big)", cx);
            return;
        };
        let uri = self.tabs.iter().find(|t| t.id == id).map(|t| t.uri.clone()).unwrap_or_default();
        let path = path_for(&uri);
        let (tx, rx) = futures::channel::oneshot::channel();
        std::thread::spawn(move || {
            let r = write_png(w, h, stride, &bgra, &path).map(|png| (copy_png(&png), path));
            let _ = tx.send(r);
        });
        cx.spawn(async move |this, cx| {
            let Ok(r) = rx.await else { return };
            let _ = this.update(cx, |b: &mut Browser, cx| match r {
                Ok((copied, path)) => {
                    let short = path.replace(&crate::home_var().unwrap_or_default(), "~");
                    b.say(&if copied { format!("Copied, and saved to {short}") } else { format!("Saved to {short}") }, cx)
                }
                Err(e) => b.say(&format!("The screenshot couldn't be saved: {e}"), cx),
            });
        })
        .detach();
    }
}
