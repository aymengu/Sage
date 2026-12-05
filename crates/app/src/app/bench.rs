//! Automated in-app viewport benchmark. Off unless `SAGE_BENCH=<polygons>` is set (see README, "Performance").
//!
//! The app builds a cube sphere of that many quads, drives the real viewport through fixed scenarios (Object / Edit /
//! Sculpt Mode; orbit, still, stroke), prints one JSON line per scenario to stdout and quits. A frame time is the
//! interval between two `render` calls, so it holds everything: building the frame, the GPU solid, painting, present.

use crate::prelude::*;
use std::cell::{Cell, RefCell};

thread_local! {
    static ON: Cell<bool> = const { Cell::new(false) };
    /// Stage name -> milliseconds summed over the measured frames of the running scenario.
    static SPANS: RefCell<BTreeMap<&'static str, f64>> = RefCell::new(BTreeMap::new());
}

/// Times a stage until dropped. Costs one flag test when the benchmark is off.
pub(crate) struct Span(Option<(&'static str, Instant)>);

pub(crate) fn span(name: &'static str) -> Span {
    Span(ON.with(Cell::get).then(|| (name, Instant::now())))
}

impl Drop for Span {
    fn drop(&mut self) {
        if let Some((name, t)) = self.0 {
            let ms = t.elapsed().as_secs_f64() * 1e3;
            SPANS.with(|s| *s.borrow_mut().entry(name).or_insert(0.0) += ms);
        }
    }
}

/// The live benchmark (F9) switches the stage timers on for its run and clears them.
pub(crate) fn live_spans(on: bool) {
    ON.with(|o| o.set(on));
    SPANS.with(|s| s.borrow_mut().clear());
}

/// Takes the stage sums collected since the last call (name, ms summed over the frames).
pub(crate) fn take_spans() -> Vec<(&'static str, f64)> {
    SPANS.with(|s| std::mem::take(&mut *s.borrow_mut()).into_iter().collect())
}

/// Resident memory of this process in MiB (Linux only; 0 elsewhere).
pub(crate) fn rss_mib() -> f64 {
    mem_mib("VmRSS")
}

/// A scenario named `nooverlays_<x>` is scenario `<x>` with the viewport overlays switched off (every other one runs with them on).
const NO_OVERLAYS: &str = "nooverlays_";
const SCENARIOS: [&str; 12] = [
    "object_orbit",
    "object_still",
    "edit_orbit",
    "edit_still",
    "sculpt_stroke",
    "sculpt_orbit",
    "wire_edit_orbit",
    "nooverlays_object_orbit",
    "nooverlays_edit_orbit",
    "nooverlays_edit_still",
    "nooverlays_sculpt_orbit",
    "nooverlays_wire_edit_orbit",
];
const WARMUP: usize = 3;

pub(crate) struct Bench {
    polys: usize,
    max_frames: usize,
    max_secs: f32,
    scenarios: Vec<&'static str>,
    at: usize,
    seen: usize,
    last: Instant,
    started: Instant,
    cpu0: f64,
    frames: Vec<f64>,
    base: Vec<[f32; 3]>,
}

fn env_num(name: &str, d: usize) -> usize {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(d)
}

impl Bench {
    pub(crate) fn from_env() -> Option<Self> {
        let polys = env_num("SAGE_BENCH", 0);
        if polys == 0 {
            return None;
        }
        let only = std::env::var("SAGE_BENCH_SCENARIOS").unwrap_or_default();
        let scenarios = SCENARIOS.into_iter().filter(|s| only.is_empty() || only.split(',').any(|o| o == *s)).collect();
        ON.with(|o| o.set(true));
        let now = Instant::now();
        Some(Self { polys, max_frames: env_num("SAGE_BENCH_FRAMES", 40), max_secs: env_num("SAGE_BENCH_SECS", 20) as f32, scenarios, at: 0, seen: 0, last: now, started: now, cpu0: 0.0, frames: vec![], base: vec![] })
    }
}

/// CPU seconds this process has used (user + system, all threads). Linux only; 0 elsewhere.
fn cpu_secs() -> f64 {
    let Ok(s) = std::fs::read_to_string("/proc/self/stat") else { return 0.0 };
    let Some(rest) = s.rsplit(')').next() else { return 0.0 };
    let f: Vec<&str> = rest.split_whitespace().collect();
    let t = |i: usize| f.get(i).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
    (t(11) + t(12)) / 100.0
}

/// A `Vm...` line of /proc/self/status in MiB. Linux only; 0 elsewhere.
fn mem_mib(key: &str) -> f64 {
    let Ok(s) = std::fs::read_to_string("/proc/self/status") else { return 0.0 };
    s.lines().find(|l| l.starts_with(key)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse::<f64>().ok()).map_or(0.0, |k| k / 1024.0)
}

impl Blender {
    fn bench_enter(&mut self, name: &str) {
        let Some(b) = &self.bench else { return };
        self.ed.mesh.pos = b.base.clone();
        self.ed.select = Selection::none(self.ed.mesh.pos.len());
        self.ed.mode = SelectMode::Vertex;
        let base = name.strip_prefix(NO_OVERLAYS).unwrap_or(name);
        self.view.overlays = base == name;
        self.edit = base.contains("edit");
        self.sculpt = base.starts_with("sculpt");
        self.view.shading = if base.starts_with("wire") { 0 } else { 1 };
        self.view.yaw = 66.0 * D2R;
        self.view.dist = 6.0;
        self.sel = Some(self.mesh_slot);
        self.toast = None;
        self.mouse = [-1000.0; 2];
    }

    /// Called at the start of every frame: records the last frame, moves the scene on for the next one.
    pub(crate) fn bench_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.bench.is_none() {
            return;
        }
        window.request_animation_frame();
        let now = Instant::now();
        // The viewport rectangle is known after the first frame.
        if self.vp.is_none() {
            return;
        }
        let Some(b) = &mut self.bench else { return };
        if b.base.is_empty() {
            let n = ((b.polys as f64 / 6.0).sqrt().round() as usize).max(1);
            let (pos, faces) = forge_geometry::bench_scene::cube_sphere(n);
            b.base = pos.clone();
            self.ed.mesh.pos = pos;
            self.ed.mesh.faces = faces;
            self.ed.mesh.creases.clear();
            self.ed.mesh.loose.clear();
            let name = b.scenarios.first().copied().unwrap_or("object_orbit");
            self.bench_enter(name);
            return;
        }
        let name = b.scenarios[b.at];
        b.seen += 1;
        if b.seen == WARMUP + 1 {
            b.started = now;
            b.last = now;
            b.cpu0 = cpu_secs();
            SPANS.with(|s| s.borrow_mut().clear());
        } else if b.seen > WARMUP + 1 {
            b.frames.push(now.duration_since(b.last).as_secs_f64() * 1e3);
            b.last = now;
        }
        let done = b.frames.len() >= b.max_frames || (b.frames.len() >= 5 && b.started.elapsed().as_secs_f32() > b.max_secs);
        if done {
            self.bench_report(name);
            let Some(b) = &mut self.bench else { return };
            b.at += 1;
            b.seen = 0;
            b.frames.clear();
            if b.at >= b.scenarios.len() {
                cx.quit();
                self.bench = None;
                return;
            }
            let next = b.scenarios[b.at];
            self.bench_enter(next);
            return;
        }
        let step = b.seen;
        if name.ends_with("orbit") {
            self.view.yaw += 0.02;
        } else if name.ends_with("stroke") {
            if let Some(a) = self.vp {
                // A short back-and-forth stroke over the middle of the object.
                let t = (step % 20) as f32 - 10.0;
                self.mouse = [a[0] + a[2] / 2.0 + t * 4.0, a[1] + a[3] / 2.0];
                let _s = span("sculpt_stamp");
                self.sculpt_at(a, self.mouse, [4.0, 0.0]);
            }
        }
    }

    fn bench_report(&self, name: &str) {
        let Some(b) = &self.bench else { return };
        let n = b.frames.len().max(1) as f64;
        let wall = b.started.elapsed().as_secs_f64();
        let total: f64 = b.frames.iter().sum();
        let mut sorted = b.frames.clone();
        sorted.sort_by(|a, c| c.total_cmp(a));
        let worst = &sorted[..(sorted.len() / 100).max(1).min(sorted.len())];
        let low = worst.iter().sum::<f64>() / worst.len().max(1) as f64;
        let median = sorted.get(sorted.len() / 2).copied().unwrap_or(0.0);
        let stages = SPANS.with(|s| s.borrow().iter().map(|(k, v)| format!("\"{k}\":{:.2}", v / n)).collect::<Vec<_>>().join(","));
        let objects = (0..self.objs.len()).filter(|i| self.visible(*i)).count();
        println!(
            "{{\"scenario\":\"{name}\",\"overlays\":{},\"polygons\":{},\"objects\":{objects},\"frames\":{},\"seconds\":{wall:.2},\"fps\":{:.2},\"frame_ms\":{:.2},\"median_ms\":{median:.2},\"low1_fps\":{:.2},\"cpu_pct\":{:.0},\"gpu_pct\":null,\"vram_mib\":null,\"mesh_buffers_mib\":{:.0},\"rss_mib\":{:.0},\"peak_rss_mib\":{:.0},\"stages_ms\":{{{stages}}}}}",
            self.view.overlays,
            self.ed.mesh.faces.len(),
            b.frames.len(),
            1000.0 * n / total.max(1e-9),
            total / n,
            1000.0 / low.max(1e-9),
            100.0 * (cpu_secs() - b.cpu0) / wall.max(1e-9),
            self.gpu.mesh_bytes() as f64 / 1048576.0,
            mem_mib("VmRSS"),
            mem_mib("VmHWM"),
        );
    }
}
