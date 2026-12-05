#[path = "../engine.rs"]
mod engine;
#[path = "../screen.rs"]
mod screen;
#[path = "../translate.rs"]
#[allow(dead_code)]
mod translate;

/// What the browser's own crate root gives engine.rs: the home folder.
pub fn home_var() -> Result<String, std::env::VarError> {
    std::env::var("HOME")
}
use futures::StreamExt;
fn main() {
    let url = std::env::args().nth(1).unwrap_or("https://example.com".into());
    let resize = std::env::args().nth(2).is_some();
    let (e, mut rx) = engine::start();
    e.send(engine::Cmd::New { id: 1, url: Some(url), w: 1000, h: 700, scale: 1.0, private: false });
    if resize {
        let e2 = e.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(std::env::var("RESIZE_AT").ok().and_then(|v| v.parse().ok()).unwrap_or(1500)));
            e2.send(engine::Cmd::Resize { id: 1, w: 1296, h: 885, scale: 1.0 });
        });
    }
    let n = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let n2 = n.clone();
    std::thread::spawn(move || {
        for t in 1..=7 {
            std::thread::sleep(std::time::Duration::from_secs(2));
            println!("t={}s frames {}", t * 2, n2.load(std::sync::atomic::Ordering::Relaxed));
        }
        std::process::exit(0);
    });
    futures::executor::block_on(async {
        while let Some(ev) = rx.next().await {
            match ev {
                engine::Ev::Frame(id) => {
                    n.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let _ = e.take_frame(id);
                }
                engine::Ev::Title(_, t) => println!("title: {t}"),
                engine::Ev::Uri(_, u) => println!("uri: {u}"),
                engine::Ev::Loading { loading, progress, .. } => println!("loading={loading} {progress:.2}"),
                engine::Ev::Crashed(_) => println!("CRASHED"),
                engine::Ev::DlStart { name, .. } => println!("downloading {name}"),
                engine::Ev::DlEnd { ok, .. } => println!("download ended ok={ok}"),
                engine::Ev::DlProgress { .. } => {}
                _ => {}
            }
        }
    });
}
