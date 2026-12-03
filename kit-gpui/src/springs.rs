//! Springs kept by name: ask for where one is, heading for a target, and it
//! starts there the first time and travels after.

use crate::spring::{Motion, Spring};
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use std::time::Instant;

pub const MOTION: Motion = Motion { springy: true, bounce: 100.0, speed: 100.0 };

pub struct Springs {
    pub map: HashMap<String, (Spring, f64)>,
    last: Instant,
    touched: HashSet<String>,
}

impl Springs {
    pub fn new() -> Springs {
        Springs { map: HashMap::default(), last: Instant::now(), touched: HashSet::default() }
    }
    /// Where `key` is now, heading for `to` (a new one starts there).
    pub fn get(&mut self, key: &str, to: f64, response: f64, bounce: f64) -> f64 {
        // Looked up by the name as given: a String is made only for a new one (asked every frame).
        if !self.map.contains_key(key) {
            self.map.insert(key.to_string(), (Spring::new(to), to));
        }
        let e = self.map.get_mut(key).unwrap();
        if (e.1 - to).abs() > 1e-9 {
            e.1 = to;
            e.0.go(to, response, bounce, &MOTION);
        }
        e.0.value
    }
    /// 0 when `key` first shows up, travelling to 1: for things that appear. A key that
    /// starts with "e:" is forgotten the frame it is not asked for, so it enters again
    /// the next time it shows up.
    pub fn enter(&mut self, key: &str, response: f64, bounce: f64) -> f64 {
        if !self.touched.contains(key) {
            self.touched.insert(key.to_string());
        }
        if !self.map.contains_key(key) {
            self.map.insert(key.to_string(), (Spring::new(0.0), 0.0));
        }
        self.get(key, 1.0, response, bounce)
    }
    /// Whether anything is still travelling.
    /// The keys still moving (for finding what keeps a window drawing).
    pub fn moving_keys(&self) -> Vec<String> {
        self.map.iter().filter(|(_, (s, _))| s.moving).map(|(k, _)| k.clone()).collect()
    }
    pub fn any_moving(&self) -> bool {
        self.map.values().any(|(s, _)| s.moving)
    }
    /// Where `key` is now (0 if it has not been asked for).
    pub fn value(&self, key: &str) -> f64 {
        self.map.get(key).map(|e| e.0.value).unwrap_or(0.0)
    }
    pub fn snap(&mut self, key: &str, v: f64) {
        match self.map.get_mut(key) {
            Some(e) => *e = (Spring::new(v), v),
            None => {
                self.map.insert(key.to_string(), (Spring::new(v), v));
            }
        }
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
        let touched = std::mem::take(&mut self.touched);
        self.map.retain(|k, _| !k.starts_with("e:") || touched.contains(k));
        moving
    }
}

