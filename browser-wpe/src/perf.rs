//! BROWSER_PERF=1: how often the window is drawn and how long building it takes, every five seconds.

use std::cell::Cell;
use std::time::{Duration, Instant};

thread_local! {
    static ON: bool = std::env::var_os("BROWSER_PERF").is_some();
    static STATS: Cell<(u32, Duration, Duration, Option<Instant>)> = const { Cell::new((0, Duration::ZERO, Duration::ZERO, None)) };
}

pub fn start() -> Option<Instant> {
    ON.with(|on| on.then(Instant::now))
}

pub fn frame(t0: Option<Instant>) {
    let Some(t0) = t0 else { return };
    let took = t0.elapsed();
    STATS.with(|s| {
        let (n, sum, max, since) = s.get();
        let since = since.unwrap_or(t0);
        let (n, sum, max) = (n + 1, sum + took, max.max(took));
        if since.elapsed() >= Duration::from_secs(5) {
            eprintln!("perf: {n} frames in {:.1} s, build avg {:.2} ms, max {:.2} ms", since.elapsed().as_secs_f32(), sum.as_secs_f64() * 1000.0 / n as f64, max.as_secs_f64() * 1000.0);
            s.set((0, Duration::ZERO, Duration::ZERO, Some(Instant::now())));
        } else {
            s.set((n, sum, max, Some(since)));
        }
    });
}
