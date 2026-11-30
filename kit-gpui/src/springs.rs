//! Springs kept by name: ask for where one is, heading for a target, and it
//! starts there the first time and travels after.

use crate::spring::{Motion, Spring};
use std::collections::HashMap;
use std::time::Instant;

pub const MOTION: Motion = Motion { springy: true, bounce: 100.0, speed: 100.0 };

pub struct Springs {
    pub map: HashMap<String, (Spring, f64)>,
    last: Instant,
}

impl Springs {
    pub fn new() -> Springs {
        Springs { map: HashMap::new(), last: Instant::now() }
    }
    /// Where `key` is now, heading for `to` (a new one starts there).
    pub fn get(&mut self, key: &str, to: f64, response: f64, bounce: f64) -> f64 {
        let e = self.map.entry(key.to_string()).or_insert_with(|| (Spring::new(to), to));
        if (e.1 - to).abs() > 1e-9 {
            e.1 = to;
            e.0.go(to, response, bounce, &MOTION);
        }
        e.0.value
    }
    pub fn snap(&mut self, key: &str, v: f64) {
        self.map.insert(key.to_string(), (Spring::new(v), v));
    }
    /// Exactly `to`, no travel (what a spring that is switched off does).
    pub fn track(&mut self, key: &str, to: f64) -> f64 {
        self.snap(key, to);
        to
    }
    pub fn step(&mut self) -> bool {
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f64();
        self.last = now;
        let mut moving = false;
        for (s, _) in self.map.values_mut() {
            s.step(dt, &MOTION);
            moving |= s.moving;
        }
        moving
    }
}

