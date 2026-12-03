//! Files written off the window's thread: the newest contents of each file go to disk on a thread of
//! their own (one written while another write of it waits is replaced, not queued), so a slow disk
//! never holds a frame up. `flush` waits for all of it (before the process ends).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, OnceLock};

struct Queue {
    files: Mutex<(HashMap<PathBuf, Vec<u8>>, bool)>,
    cv: Condvar,
}

fn queue() -> &'static Queue {
    static Q: OnceLock<&'static Queue> = OnceLock::new();
    Q.get_or_init(|| {
        let q: &'static Queue = Box::leak(Box::new(Queue { files: Mutex::new((HashMap::new(), false)), cv: Condvar::new() }));
        std::thread::Builder::new()
            .name("writer".into())
            .spawn(move || loop {
                let batch: Vec<(PathBuf, Vec<u8>)> = {
                    let mut g = q.files.lock().unwrap();
                    while g.0.is_empty() {
                        g.1 = false;
                        q.cv.notify_all();
                        g = q.cv.wait(g).unwrap();
                    }
                    g.1 = true;
                    g.0.drain().collect()
                };
                for (p, data) in batch {
                    write_now(&p, &data);
                }
            })
            .expect("writer thread");
        q
    })
}

/// Written whole: to a file beside it, then put in its place (a crash never leaves half a file).
fn write_now(p: &PathBuf, data: &[u8]) {
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = p.with_extension("tmp-w");
    if std::fs::write(&tmp, data).is_ok() {
        let _ = std::fs::rename(&tmp, p);
    }
}

/// `data` to go to `path` soon.
pub fn write(path: PathBuf, data: impl Into<Vec<u8>>) {
    let q = queue();
    q.files.lock().unwrap().0.insert(path, data.into());
    q.cv.notify_all();
}

/// Everything asked for is on disk when this returns.
pub fn flush() {
    let q = queue();
    let mut g = q.files.lock().unwrap();
    while !g.0.is_empty() || g.1 {
        g = q.cv.wait(g).unwrap();
    }
}
