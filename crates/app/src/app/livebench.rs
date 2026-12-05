//! Live benchmark inside the app: Window > Live Benchmark (F9).
//!
//! A floating panel in the viewport. Start spins a sphere of 10k, 100k, 500k, 1M, 2M (and 5M with "Heavy") polygons one
//! after the other, in Object, Edit or Sculpt Mode, and shows the speed of the real viewport while it runs: the row being
//! measured updates every frame (fps and frame ms over the last 20 frames), a finished row keeps its average fps, frame
//! ms, 1 % low and GPU ms. Results are kept per mode so Object and Edit can be compared. Esc or Stop ends it; the
//! user's own mesh, selection, mode and view are put back when it ends (`Saved`).
//!
//! A frame time is the interval between two `render` calls, the same definition as the automated `SAGE_BENCH` run
//! (`bench.rs`), so it holds building the frame, the GPU solid, painting and presenting.

use crate::prelude::*;
use std::collections::VecDeque;

/// Polygon counts a run goes through; `HEAVY` is added by the Heavy button (needs about 1 GB of memory).
const LIGHT: [usize; 5] = [10_000, 100_000, 500_000, 1_000_000, 2_000_000];
const HEAVY: [usize; 1] = [5_000_000];
pub(crate) const MODES: [&str; 3] = ["Object", "Edit", "Sculpt"];
/// Frames not counted after a new mesh went in (its upload happens in the first one).
const WARMUP: usize = 3;
/// A step ends after this many measured frames, or after `MAX_SECS` seconds once it has `MIN_FRAMES`.
const MAX_FRAMES: usize = 120;
const MIN_FRAMES: usize = 5;
const MAX_SECS: f32 = 3.0;
/// The running row shows the speed over this many latest frames.
const LIVE_WINDOW: usize = 20;
const PANEL_W: f32 = 520.0;
const ROW_H: f32 = 20.0;

/// What an earlier run measured: (polygons asked for, fps, frame ms), per mode. Kept in the config folder so the
/// next run (also after a restart) can show how each size moved.
type Mem = Vec<(usize, f32, f32)>;

fn mem_file() -> Option<std::path::PathBuf> {
    super::files::config_file("livebench_prev.txt")
}

/// One line per result: `mode,polygons,fps,ms`. Anything unreadable is skipped.
fn load_mem() -> [Mem; 3] {
    let mut m: [Mem; 3] = [vec![], vec![], vec![]];
    let Some(text) = mem_file().and_then(|p| std::fs::read_to_string(p).ok()) else { return m };
    for line in text.lines() {
        let v: Vec<&str> = line.split(',').collect();
        if let [a, b, c, d] = v[..] {
            if let (Ok(a), Ok(b), Ok(c), Ok(d)) = (a.parse::<usize>(), b.parse::<usize>(), c.parse::<f32>(), d.parse::<f32>()) {
                if a < 3 && c.is_finite() && d.is_finite() {
                    m[a].push((b, c, d));
                }
            }
        }
    }
    m
}

fn save_mem(m: &[Mem; 3]) {
    let Some(p) = mem_file() else { return };
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let mut o = String::new();
    for (i, v) in m.iter().enumerate() {
        for (want, fps, ms) in v {
            o += &format!("{i},{want},{fps:.3},{ms:.3}\n");
        }
    }
    let _ = std::fs::write(p, o);
}

/// The change of a result against the same size in the previous run: text and colour. `None` = nothing to compare with.
fn delta(base: &Mem, want: usize, fps: f32) -> Option<(String, u32)> {
    let (_, old, _) = *base.iter().find(|b| b.0 == want)?;
    let d = fps - old;
    Some(if d.abs() < 0.5 { ("same".to_string(), 0x8a8a8a) } else if d > 0.0 { (format!("+{d:.1}"), 0x4caf50) } else { (format!("{d:.1}"), 0xe05a4a) })
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Step {
    Waiting,
    Building,
    Running,
    Done,
}

#[derive(Clone)]
pub(crate) struct Row {
    want: usize,
    polys: usize,
    step: Step,
    fps: f32,
    ms: f32,
    low_fps: f32,
    gpu_ms: f32,
    /// Average time of the app's own `render()` call (build + GPU solid + elements); `ms` minus this is gpui's paint + present.
    cpu_ms: f32,
    median_ms: f32,
    p95_ms: f32,
    max_ms: f32,
    frames: usize,
    rss_mib: f32,
    /// Average ms per frame of each timed stage, slowest first (stages nest, so they do not add up).
    stages: Vec<(&'static str, f32)>,
}

impl Row {
    fn new(want: usize) -> Self {
        Self { want, polys: 0, step: Step::Waiting, fps: 0.0, ms: 0.0, low_fps: 0.0, gpu_ms: 0.0, cpu_ms: 0.0, median_ms: 0.0, p95_ms: 0.0, max_ms: 0.0, frames: 0, rss_mib: 0.0, stages: vec![] }
    }
}

/// What the user had before the run; `live_restore` puts it back.
struct Saved {
    mesh: EditMesh,
    select: Selection,
    mode: SelectMode,
    edit: bool,
    sculpt: bool,
    view: View,
    sel: Option<usize>,
    mouse: [f32; 2],
}

struct Run {
    saved: Saved,
    mode: usize,
    at: usize,
    steps: usize,
    seen: usize,
    /// The next frame builds the mesh of row `at` (the frame before showed "building").
    build: bool,
    started: Instant,
    last: Instant,
    frames: Vec<f64>,
    recent: VecDeque<f64>,
    gpu_sum: f64,
    cpu_sum: f64,
}

pub(crate) struct LiveBench {
    pub(crate) open: bool,
    pub(crate) mode: usize,
    pub(crate) heavy: bool,
    /// Results per mode (empty = never run in that mode).
    rows: [Vec<Row>; 3],
    run: Option<Run>,
    /// The latest finished result per mode and size (what is on disk), and the copy of it the running / last run is compared with.
    last: [Mem; 3],
    base: [Mem; 3],
    /// Where the panel was drawn last frame (the pointer only counts over it while a run locks the viewport).
    pub(crate) panel: R4,
    /// How long the previous `render()` took, in ms (set at its end by `render`, read by `live_step`).
    pub(crate) last_cpu: f64,
}

impl Default for LiveBench {
    fn default() -> Self {
        {
        let last = load_mem();
        Self { open: false, mode: 0, heavy: false, rows: [vec![], vec![], vec![]], run: None, last: last.clone(), base: last, panel: [0.0; 4], last_cpu: 0.0 }
    }
    }
}

impl LiveBench {
    pub(crate) fn running(&self) -> bool {
        self.run.is_some()
    }

    fn sizes(&self) -> Vec<usize> {
        let mut s = LIGHT.to_vec();
        if self.heavy {
            s.extend(HEAVY);
        }
        s
    }
}

/// 10k, 100k, 1.0M ... for the table.
fn compact(n: usize) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1e6)
    } else if n >= 1_000 {
        format!("{}k", (n as f64 / 1e3).round() as usize)
    } else {
        n.to_string()
    }
}

/// Bar length 0..1 on a log scale (0.1 fps empty, 250 fps full) and its colour: green from 30 fps, yellow from 10, orange from 3.
fn bar(fps: f32) -> (f32, u32) {
    let f = ((fps.max(0.1).log10() + 1.0) / 3.4).clamp(0.0, 1.0);
    (f, if fps >= 30.0 { 0x4caf50 } else if fps >= 10.0 { 0xd8b640 } else if fps >= 3.0 { 0xe8802c } else { 0xd04a3c })
}

impl Blender {
    pub(crate) fn live_running(&self) -> bool {
        self.live.running()
    }

    /// Window > Live Benchmark / F9: show or hide the panel (hiding it during a run stops the run).
    pub(crate) fn live_toggle(&mut self) {
        if self.live.open {
            self.live_stop("Benchmark stopped");
            self.live.open = false;
        } else {
            self.live.open = true;
        }
    }

    pub(crate) fn live_start(&mut self) {
        if self.live.running() {
            return;
        }
        if self.bench.is_some() {
            self.say("The automated SAGE_BENCH run is active");
            return;
        }
        if self.vp.is_none() {
            self.say("Open a tab with a 3D viewport first");
            return;
        }
        if !self.visible(self.mesh_slot) {
            self.say("Show the mesh first (it is hidden or deleted)");
            return;
        }
        if self.gpu.patch_on || !self.mods.is_empty() {
            self.say("Switch off the patch surface (Shift+P) and the modifiers first");
            return;
        }
        // A running tool keeps what it did (like leaving Edit Mode does), and nothing may be half done under the run.
        self.modal_end(true);
        self.rename = None;
        self.menu = None;
        self.drag = None;
        self.help = false;
        let mode = self.live.mode;
        let sizes = self.live.sizes();
        // This run is compared with what the run before it measured in this mode.
        self.live.base[mode] = self.live.last[mode].clone();
        self.live.rows[mode] = sizes.iter().map(|n| Row::new(*n)).collect();
        self.live.rows[mode][0].step = Step::Building;
        super::bench::live_spans(true);
        let now = Instant::now();
        let saved = Saved {
            mesh: self.ed.mesh.clone(),
            select: self.ed.select.clone(),
            mode: self.ed.mode,
            edit: self.edit,
            sculpt: self.sculpt,
            view: self.view.clone(),
            sel: self.sel,
            mouse: self.mouse,
        };
        self.live.run = Some(Run { saved, mode, at: 0, steps: sizes.len(), seen: 0, build: true, started: now, last: now, frames: vec![], recent: VecDeque::new(), gpu_sum: 0.0, cpu_sum: 0.0 });
        self.view = View { shading: 1, dist: 6.0, yaw: 66.0 * D2R, ..View::new() };
    }

    /// Ends a run (button, Esc, F9, closing the panel) and puts the user's scene back. The row being measured is dropped.
    pub(crate) fn live_stop(&mut self, why: &str) {
        let Some(run) = self.live.run.take() else { return };
        let rows = &mut self.live.rows[run.mode];
        for r in rows.iter_mut().filter(|r| matches!(r.step, Step::Building | Step::Running)) {
            *r = Row::new(r.want);
        }
        self.live_restore(run);
        self.say(why);
    }

    fn live_restore(&mut self, run: Run) {
        super::bench::live_spans(false);
        self.live_save_report();
        let s = run.saved;
        self.ed.mesh = s.mesh;
        self.ed.select = s.select;
        self.ed.mode = s.mode;
        self.edit = s.edit;
        self.sculpt = s.sculpt;
        self.stroke = None;
        self.view = s.view;
        self.sel = s.sel;
        self.mouse = s.mouse;
    }

    /// Called at the start of every frame (next to `bench_step`): measures the last frame and moves the scene on.
    pub(crate) fn live_step(&mut self, window: &mut Window) {
        let Some(mut run) = self.live.run.take() else { return };
        window.request_animation_frame();
        if self.vp.is_none() {
            self.live.run = Some(run);
            return;
        }
        let now = Instant::now();
        let (mode, at) = (run.mode, run.at);
        if run.build {
            // The frame before drew "building"; now the mesh is made (a big one takes a second or two).
            run.build = false;
            let want = self.live.rows[mode][at].want;
            let n = ((want as f64 / 6.0).sqrt().round() as usize).max(1);
            let (pos, faces) = forge_geometry::bench_scene::cube_sphere(n);
            let row = &mut self.live.rows[mode][at];
            row.polys = faces.len();
            row.step = Step::Running;
            self.ed.mesh = EditMesh { pos, faces, ..Default::default() };
            self.ed.select = Selection::none(self.ed.mesh.pos.len());
            self.ed.mode = SelectMode::Vertex;
            self.edit = mode == 1;
            self.sculpt = mode == 2;
            // A new row starts a new stroke (no spacing state from the row before).
            self.stroke = None;
            self.sel = Some(self.mesh_slot);
            // No hover work in the viewport while measuring.
            self.mouse = [-1000.0; 2];
            self.view.yaw = 66.0 * D2R;
            run.seen = 0;
            run.frames.clear();
            run.recent.clear();
            run.gpu_sum = 0.0;
            run.cpu_sum = 0.0;
            super::bench::take_spans();
            self.live.run = Some(run);
            return;
        }
        run.seen += 1;
        if run.seen == WARMUP + 1 {
            run.started = now;
            run.last = now;
            super::bench::take_spans();
        } else if run.seen > WARMUP + 1 {
            let ms = now.duration_since(run.last).as_secs_f64() * 1e3;
            run.last = now;
            run.frames.push(ms);
            run.gpu_sum += f64::from(self.gpu.ms);
            run.cpu_sum += self.live.last_cpu;
            run.recent.push_back(ms);
            if run.recent.len() > LIVE_WINDOW {
                run.recent.pop_front();
            }
            let avg = run.recent.iter().sum::<f64>() / run.recent.len() as f64;
            let row = &mut self.live.rows[mode][at];
            row.ms = avg as f32;
            row.fps = (1000.0 / avg.max(1e-6)) as f32;
        }
        let done = run.frames.len() >= MAX_FRAMES || (run.frames.len() >= MIN_FRAMES && run.started.elapsed().as_secs_f32() > MAX_SECS);
        if !done {
            if mode == 2 {
                // A back-and-forth stroke over the middle of the object: one mouse event per frame, 4 units
                // apart, going there and back (no jump at the turn). It goes through `sculpt_move` like a real
                // drag, so dabs are spaced along the path and the dab count follows distance, not frames.
                if let Some(a) = self.vp {
                    let ph = (run.seen % 40) as f32;
                    let t = if ph < 20.0 { ph } else { 40.0 - ph } - 10.0;
                    self.mouse = [a[0] + a[2] / 2.0 + t * 4.0, a[1] + a[3] / 2.0];
                    self.sculpt_move(a, self.mouse, [4.0, 0.0]);
                }
            } else {
                self.view.yaw += 0.02;
            }
            self.live.run = Some(run);
            return;
        }
        // The row is finished: its average, 1 % low (mean of the worst 1 % of frames) and GPU ms replace the live numbers.
        let n = run.frames.len().max(1) as f64;
        let total: f64 = run.frames.iter().sum();
        let mut worst = run.frames.clone();
        worst.sort_by(|a, b| b.total_cmp(a));
        let worst = &worst[..(worst.len() / 100).max(1).min(worst.len())];
        let low = worst.iter().sum::<f64>() / worst.len().max(1) as f64;
        let row = &mut self.live.rows[mode][at];
        row.step = Step::Done;
        row.ms = (total / n) as f32;
        row.fps = (1000.0 * n / total.max(1e-9)) as f32;
        row.low_fps = (1000.0 / low.max(1e-9)) as f32;
        row.gpu_ms = (run.gpu_sum / n) as f32;
        row.cpu_ms = (run.cpu_sum / n) as f32;
        let mut asc = run.frames.clone();
        asc.sort_by(|a, b| a.total_cmp(b));
        if !asc.is_empty() {
            row.median_ms = asc[asc.len() / 2] as f32;
            row.p95_ms = asc[(asc.len() * 95 / 100).min(asc.len() - 1)] as f32;
            row.max_ms = asc[asc.len() - 1] as f32;
        }
        row.frames = run.frames.len();
        row.rss_mib = super::bench::rss_mib() as f32;
        row.stages = super::bench::take_spans().into_iter().map(|(k, v)| (k, (v / n) as f32)).collect();
        row.stages.sort_by(|a, b| b.1.total_cmp(&a.1));
        let (want, fps, ms) = (row.want, row.fps, row.ms);
        match self.live.last[mode].iter_mut().find(|b| b.0 == want) {
            Some(e) => *e = (want, fps, ms),
            None => self.live.last[mode].push((want, fps, ms)),
        }
        save_mem(&self.live.last);
        run.at += 1;
        if run.at >= run.steps {
            self.live_restore(run);
            self.say("Benchmark done - your scene is back");
            return;
        }
        self.live.rows[mode][run.at].step = Step::Building;
        run.build = true;
        self.live.run = Some(run);
    }

    /// Everything measured, as text for a chat or a bug report: system + GPU info, then per mode and size the frame
    /// statistics and the per-stage times (stages nest, so they do not add up).
    pub(crate) fn live_report(&self) -> String {
        let mut o = String::from("Sage live benchmark report\n");
        let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        o += &format!("time_unix: {unix}\n");
        o += &format!("build: {}\n", if cfg!(debug_assertions) { "DEBUG (numbers mean little)" } else { "release" });
        o += &format!("os: {} {}, cpu threads: {}\n", std::env::consts::OS, std::env::consts::ARCH, std::thread::available_parallelism().map_or(0, |n| n.get()));
        o += &format!("gpu: {}\n", self.gpu.renderer.as_ref().map_or("none (no GPU renderer)".to_string(), |r| r.adapter_info().to_string()));
        o += &format!("viewport image: {}x{} px, render scale {:.2} (adaptive x{:.2} when the run ended), ui scale {:.2}\n", self.gpu.size.0, self.gpu.size.1, self.gpu.scale, self.gpu.adapt, self.ui);
        o += &format!("objects: {}, heavy 5M: {}\n", self.objs.len(), self.live.heavy);
        o += "columns: polygons | fps | ms avg | median | p95 | max | 1% low fps | gpu ms | cpu ms (render() call) | ms - cpu (paint + present) | frames | rss MiB\n";
        o += "frame = interval between two render() calls; gpu = solid render + read-back + swap; stage lines are avg ms per frame\n";
        for (m, name) in MODES.iter().enumerate() {
            if !self.live.rows[m].iter().any(|r| r.step == Step::Done) {
                continue;
            }
            o += &format!("\n== {name} ==\n");
            for r in self.live.rows[m].iter().filter(|r| r.step == Step::Done) {
                o += &format!(
                    "{:>8} | {:5.1} fps | {:6.1} | {:6.1} | {:6.1} | {:6.1} | {:5.1} fps | gpu {:5.1} | cpu {:6.1} | other {:6.1} | {} frames | {}\n",
                    r.polys, r.fps, r.ms, r.median_ms, r.p95_ms, r.max_ms, r.low_fps, r.gpu_ms, r.cpu_ms, (r.ms - r.cpu_ms).max(0.0), r.frames, if r.rss_mib > 0.0 { format!("{:.0} MiB", r.rss_mib) } else { "n/a".to_string() }
                );
                if let Some((t, _)) = delta(&self.live.base[m], r.want, r.fps) {
                    o += &format!("         vs previous run: {t} fps\n");
                }
                if !r.stages.is_empty() {
                    let st: Vec<String> = r.stages.iter().map(|(k, v)| format!("{k}={v:.2}")).collect();
                    o += &format!("         stages: {}\n", st.join(" "));
                }
            }
        }
        o
    }

    /// Writes the report next to `recent.json` (called when a run ends); nothing to write without a finished row.
    fn live_save_report(&self) {
        if !self.live.rows.iter().any(|v| v.iter().any(|r| r.step == Step::Done)) {
            return;
        }
        if let Some(p) = super::files::config_file("livebench_report.txt") {
            if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(p, self.live_report());
        }
    }

    /// The floating panel, drawn in the overlay layer over the top right of the viewport.
    pub(crate) fn live_panel(&mut self, d: &mut Dl, w: f32, h: f32) {
        if !self.live.open {
            return;
        }
        let running = self.live.running();
        let mode = self.live.mode;
        let rows: Vec<Row> = if self.live.rows[mode].is_empty() { self.live.sizes().into_iter().map(Row::new).collect() } else { self.live.rows[mode].clone() };
        let ph = 96.0 + rows.len() as f32 * ROW_H + 88.0;
        let (ax, ay, aw) = self.vp.map_or((0.0, 30.0, w), |v| (v[0], v[1], v[2]));
        let px = (ax + aw - PANEL_W - 10.0).clamp(4.0, (w - PANEL_W - 4.0).max(4.0));
        let py = (ay + 10.0).min((h - ph - 4.0).max(4.0));
        let panel = [px, py, PANEL_W, ph];
        self.live.panel = panel;
        d.rect([px + 2.0, py + 3.0, PANEL_W, ph], 6.0, ca(0x000000, 0.35));
        d.rect(panel, 6.0, c(0x1b1b1b));
        d.frame(panel, 6.0, 1.0, c(0x3d3d3d));
        d.hit(panel, Act::Nop);

        d.text(px + 12.0, py + 15.0, "Live Benchmark", 11.0, c(0xffffff), 0);
        let xr = [px + PANEL_W - 26.0, py + 7.0, 18.0, 16.0];
        d.rect(xr, 3.0, if self.hov(xr) { c(0x3a3a3a) } else { c(0x2b2b2b) });
        d.text(xr[0] + 9.0, xr[1] + 8.0, "x", 10.0, c(0xdddddd), 1);
        d.hit(xr, Act::LiveClose);
        d.tip(xr, "Close (stops a running benchmark)");

        // Mode and size choice (locked while it runs).
        d.text(px + 12.0, py + 38.0, "Mode", 9.5, c(0x9a9a9a), 0);
        let mut x = px + 48.0;
        for (i, n) in MODES.iter().enumerate() {
            let bw = n.len() as f32 * 6.2 + 16.0;
            let r = [x, py + 30.0, bw, 16.0];
            d.rect(r, 3.0, if mode == i { c(0x3d6fe0) } else if self.hov(r) && !running { c(0x3a3a3a) } else { c(0x2b2b2b) });
            d.text(x + bw / 2.0, py + 38.0, n, 10.0, if running && mode != i { c(0x6a6a6a) } else { c(0xdddddd) }, 1);
            if !running {
                d.hit(r, Act::LiveMode(i));
            }
            x += bw + 3.0;
        }
        let hl = "Heavy +5M";
        let hw = hl.len() as f32 * 6.2 + 16.0;
        let hr = [px + PANEL_W - hw - 12.0, py + 30.0, hw, 16.0];
        d.rect(hr, 3.0, if self.live.heavy { c(0x3d6fe0) } else if self.hov(hr) && !running { c(0x3a3a3a) } else { c(0x2b2b2b) });
        d.text(hr[0] + hw / 2.0, py + 38.0, hl, 10.0, if running { c(0x6a6a6a) } else { c(0xdddddd) }, 1);
        if !running {
            d.hit(hr, Act::LiveHeavy);
            d.tip(hr, "Also measure 5 million polygons (about 1 GB of memory)");
        }

        // Start / Stop and what is going on.
        let br = [px + 12.0, py + 52.0, 74.0, 22.0];
        d.rect(br, 4.0, if running { if self.hov(br) { c(0xc0463a) } else { c(0xa63a30) } } else if self.hov(br) { c(0x4a7cf0) } else { c(0x3d6fe0) });
        d.text(br[0] + br[2] / 2.0, br[1] + 11.0, if running { "Stop" } else { "Start" }, 10.5, c(0xffffff), 1);
        d.hit(br, if running { Act::LiveStop } else { Act::LiveStart });
        if !running && rows.iter().any(|r| r.step == Step::Done) {
            let cr = [px + PANEL_W - 100.0, py + 52.0, 88.0, 22.0];
            d.rect(cr, 4.0, if self.hov(cr) { c(0x3a3a3a) } else { c(0x2b2b2b) });
            d.text(cr[0] + cr[2] / 2.0, cr[1] + 11.0, "Copy report", 10.0, c(0xdddddd), 1);
            d.hit(cr, Act::LiveCopy);
            d.tip(cr, "Copies every result, the stage timings and the GPU / system info as text");
        }
        let status = match self.live.run.as_ref() {
            Some(r) if r.build => format!("Building {} polygons ...", compact(rows.get(r.at).map_or(0, |q| q.want))),
            Some(r) => format!("Measuring {}  |  step {}/{}  |  {} frames", compact(rows.get(r.at).map_or(0, |q| q.polys)), r.at + 1, r.steps, r.frames.len()),
            None if rows.iter().any(|r| r.step == Step::Done) => format!("{} results (kept per mode)", MODES[mode]),
            None => "Spins a sphere at each size and times the real viewport".to_string(),
        };
        d.text(px + 96.0, py + 63.0, &status, 9.5, c(0xbdbdbd), 0);

        // Table.
        let hy = py + 86.0;
        for (tx, t) in [(12.0, "Polygons"), (184.0, "FPS"), (230.0, "ms"), (276.0, "1% low"), (332.0, "GPU ms"), (390.0, "CPU ms"), (442.0, "vs last")] {
            d.text(px + tx, hy, t, 9.0, c(0x8a8a8a), 0);
        }
        d.line([px + 8.0, hy + 8.0], [px + PANEL_W - 8.0, hy + 8.0], 1.0, c(0x333333));
        for (i, r) in rows.iter().enumerate() {
            let ry = py + 96.0 + i as f32 * ROW_H;
            let cy = ry + ROW_H / 2.0;
            if matches!(r.step, Step::Running | Step::Building) {
                d.rect([px + 6.0, ry, PANEL_W - 12.0, ROW_H - 1.0], 3.0, ca(0x3d6fe0, 0.22));
            }
            d.text(px + 12.0, cy, &compact(if r.polys > 0 { r.polys } else { r.want }), 10.0, c(0xe4e4e4), 0);
            match r.step {
                Step::Waiting => d.text(px + 184.0, cy, "-", 10.0, c(0x5a5a5a), 0),
                Step::Building => d.text(px + 184.0, cy, "building the mesh ...", 10.0, c(0xbdbdbd), 0),
                Step::Running | Step::Done => {
                    let (f, col) = bar(r.fps);
                    d.rect([px + 60.0, cy - 4.5, 112.0, 9.0], 2.0, c(0x2a2a2a));
                    if r.fps > 0.0 {
                        d.rect([px + 60.0, cy - 4.5, 112.0 * f, 9.0], 2.0, c(col));
                    }
                    let live = r.step == Step::Running;
                    let txt = if r.fps > 0.0 { format!("{:.1}", r.fps) } else { "...".to_string() };
                    d.text(px + 184.0, cy, &txt, 10.0, if live { c(0xffffff) } else { c(col) }, 0);
                    if r.fps > 0.0 {
                        d.text(px + 230.0, cy, &format!("{:.1}", r.ms), 10.0, c(0xe4e4e4), 0);
                    }
                    if !live {
                        d.text(px + 276.0, cy, &format!("{:.1}", r.low_fps), 10.0, c(0xe4e4e4), 0);
                        d.text(px + 332.0, cy, &format!("{:.1}", r.gpu_ms), 10.0, c(0xe4e4e4), 0);
                        d.text(px + 390.0, cy, &format!("{:.1}", r.cpu_ms), 10.0, c(0xe4e4e4), 0);
                        match delta(&self.live.base[mode], r.want, r.fps) {
                            Some((t, col)) => d.text(px + 442.0, cy, &t, 10.0, c(col), 0),
                            None => d.text(px + 442.0, cy, "new", 10.0, c(0x6a6a6a), 0),
                        }
                    }
                }
            }
        }
        let fy = py + 96.0 + rows.len() as f32 * ROW_H + 10.0;
        d.text(px + 12.0, fy, if running { "Esc or Stop ends it. The row in blue is live (last 20 frames)." } else { "Your scene is put back when it ends. Close the panel with F9." }, 9.0, c(0x8a8a8a), 0);
        d.text(px + 12.0, fy + 14.0, "ms = whole frame; GPU = solid render + read-back; CPU = the render() call.", 9.0, c(0x8a8a8a), 0);
        d.text(px + 12.0, fy + 28.0, "ms - CPU = paint + present. 60 Hz vsync rounds a frame up in 16.7 ms steps.", 9.0, c(0x8a8a8a), 0);
        // The slowest stages of the last finished row (they nest, so they do not add up).
        if let Some(r) = rows.iter().rev().find(|r| r.step == Step::Done && !r.stages.is_empty()) {
            let top: Vec<String> = r.stages.iter().take(4).map(|(k, v)| format!("{k} {v:.1}")).collect();
            d.text(px + 12.0, fy + 42.0, &fit(&format!("{}: {}", compact(r.polys), top.join("  |  ")), 92), 9.0, c(0xbdbdbd), 0);
            d.text(px + 12.0, fy + 56.0, "Report file: livebench_report.txt in the Sage config folder.", 9.0, c(0x8a8a8a), 0);
        }
    }
}

/// `t` cut to at most `max` characters (with "..."), so a line never runs past the panel edge.
fn fit(t: &str, max: usize) -> String {
    if t.chars().count() <= max {
        return t.to_string();
    }
    let mut o: String = t.chars().take(max.saturating_sub(3)).collect();
    o.push_str("...");
    o
}
