//! An **endless** world for the Test button, plus the walking physics that goes with it.
//!
//! The terrain is a function of position, [`world_height`], built from hashed noise, so it never
//! repeats and has no edge (positions are `f64` and the cells are `i64`). Only a window around the
//! player is ever turned into geometry: [`window_points`] / [`window_faces`] make a closed block of
//! `2 * N * N + 4 * N` quads (a top grid, one-quad-tall walls, a flat bottom). The window is
//! re-centred when the player walks away from its middle, by whole lattice cells, so the terrain
//! under the player never moves and the player's coordinates stay small (no precision loss far away).
//!
//! The lattice is uniform (`WORLD_CELL`) for `WORLD_UNI` cells around the middle and then widens by
//! `GROW` per cell, so one small cage reaches a far horizon (about 700 units; the host hides the rim
//! with fog and a sky). Far vertices sample a low-pass version of the terrain (`cell` argument): every
//! feature fades in and out *smoothly* with the cell size (never an on/off switch), so when the window
//! slides and a far vertex lands on a new spot the land changes by a hair instead of popping.
//!
//! Collision uses the *same* surface that is drawn: on a regular grid the Catmull-Clark limit
//! surface is the uniform bicubic B-spline of the vertex heights, which [`surface_height`] evaluates
//! (only in the uniform middle part, where the grid is regular).

use glam::Vec3;

use crate::mesh::Mesh;

/// Quads per side of the window (even).
pub const WORLD_N: usize = 48;
/// Half-width, in cells, of the uniform middle part of the lattice.
pub const WORLD_UNI: usize = 12;
/// Width of a cell in the uniform part, in world units.
pub const WORLD_CELL: f32 = 2.5;
/// Cells outside the uniform part grow by this factor per step.
const GROW: f32 = 1.45;
/// Height of the flat bottom of the window.
pub const WORLD_FLOOR: f32 = -60.0;
/// The terrain never goes below this.
const MIN_HEIGHT: f64 = -22.0;

// ───────────────────────── noise ─────────────────────────

fn mix(mut h: u64) -> u64 {
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^= h >> 33;
    h = h.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    h ^ (h >> 33)
}

/// A repeatable pseudo-random number in `[0, 1)` for an integer cell.
fn hash(ix: i64, iy: i64, seed: u64) -> f64 {
    let a = mix((ix as u64) ^ seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let h = mix(a.wrapping_add((iy as u64).wrapping_mul(0xD6E8_FEB8_6659_FD93)));
    (h >> 11) as f64 / (1u64 << 53) as f64
}

fn fade(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// Smooth value noise in `[-1, 1]`.
fn noise(x: f64, y: f64, seed: u64) -> f64 {
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (fade(x - x0), fade(y - y0));
    let (ix, iy) = (x0 as i64, y0 as i64);
    let (a, b) = (hash(ix, iy, seed), hash(ix + 1, iy, seed));
    let (c, d) = (hash(ix, iy + 1, seed), hash(ix + 1, iy + 1, seed));
    let top = a + (b - a) * fx;
    let bot = c + (d - c) * fx;
    (top + (bot - top) * fy) * 2.0 - 1.0
}

/// Layered noise, normalised to about `[-1, 1]`.
fn fbm(x: f64, y: f64, seed: u64, octaves: u32) -> f64 {
    let (mut sum, mut amp, mut norm) = (0.0, 1.0, 0.0);
    let (mut fx, mut fy) = (x, y);
    for o in 0..octaves {
        sum += amp * noise(fx + o as f64 * 17.3, fy - o as f64 * 9.1, seed + o as u64);
        norm += amp;
        amp *= 0.5;
        fx *= 2.03;
        fy *= 2.03;
    }
    sum / norm
}

/// Layered noise that fades octaves out smoothly as they get too fine for a lattice cell of
/// `cell_n` noise units: an octave is fully in when its wavelength is 4 cells or more and gone at 2.
/// The normalisation does not depend on the cell, so the far land is the near land minus its fine
/// detail, never a different height.
fn fbm_lod(x: f64, y: f64, seed: u64, octaves: u32, cell_n: f64) -> f64 {
    let (mut sum, mut amp, mut norm) = (0.0, 1.0, 0.0);
    let (mut fx, mut fy) = (x, y);
    let mut wavelength = 1.0;
    for o in 0..octaves {
        let w = smooth(2.0, 4.0, wavelength / cell_n.max(1e-9));
        sum += w * amp * noise(fx + o as f64 * 17.3, fy - o as f64 * 9.1, seed + o as u64);
        norm += amp;
        amp *= 0.5;
        fx *= 2.03;
        fy *= 2.03;
        wavelength /= 2.03;
    }
    sum / norm
}

/// 1 for features much bigger than `cell`, 0 when `cell` reaches `hi`; smooth in between.
fn fade_out(cell: f64, lo: f64, hi: f64) -> f64 {
    1.0 - smooth(lo, hi, cell)
}

fn smooth(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

// ───────────────────────── terrain ─────────────────────────

/// Height of the endless world at `(x, y)`. `cell` is the size of the lattice cell the sample stands
/// for. Every feature is faded out smoothly (see [`fade_out`], [`fbm_lod`]) once it is no bigger than
/// a few cells, so the coarse far part of the window shows a smooth version of the same land and
/// nothing switches on or off with distance.
///
/// Elements: plains with dunes and knolls, rolling hills, ridged mountain ranges, terraced mesas,
/// lake basins, canyon networks, tall spires, hoodoos, boulder fields and impact craters. A circle of
/// 28 units around the origin is kept free of spires, hoodoos and craters and 9 of boulders, so the
/// player starts on open ground with scenery all around.
pub fn world_height(x: f64, y: f64, cell: f64) -> f32 {
    // Where things are: two slow noises pick the region (plains / hills / mountains / mesas).
    let b = 0.5 + 0.5 * fbm(x / 1500.0, y / 1500.0, 1, 2);
    let m = 0.5 + 0.5 * fbm(x / 1100.0, y / 1100.0, 2, 2);
    let hilly = smooth(0.38, 0.5, b);
    let mount = smooth(0.52, 0.62, b);
    let mesa = smooth(0.55, 0.65, m) * hilly;
    let plains = 1.0 - hilly;
    let lod = |scale: f64, seed: u64, oct: u32| fbm_lod(x / scale, y / scale, seed, oct, cell / scale);

    let mut h = 6.0 + 3.0 * lod(90.0, 3, 3);
    h += hilly * 14.0 * lod(55.0, 4, 3);
    // Knolls: gentle rises and dips everywhere, so there is always some relief within reach.
    h += 2.6 * lod(24.0, 10, 2) * fade_out(cell, 4.0, 9.0);
    // Mountain ranges: ridged noise, sharp crests.
    let ridge = 1.0 - lod(260.0, 5, 3).abs();
    h += mount * (95.0 * ridge * ridge + 12.0 * lod(60.0, 6, 3));
    // Mesas: the land snaps to flat steps with steep walls (the walls fade out far away).
    let t = (h + 14.0) / 9.0;
    let terraced = 9.0 * (t.floor() + smooth(0.8, 1.0, t - t.floor()));
    h += mesa * (terraced - h) * fade_out(cell, 25.0, 80.0);
    // Lake basins (no water is drawn yet, they are bowls).
    let lake = smooth(0.3, 0.55, noise(x / 240.0, y / 240.0, 6));
    h -= 12.0 * lake * (1.0 - mount) * (1.0 - mesa);
    // Canyons along the zero lines of a slow noise.
    let canyon = fade_out(cell, 6.0, 14.0);
    if canyon > 0.0 {
        let c = noise(x / 320.0, y / 320.0, 8).abs();
        h -= 17.0 * canyon * (-(c / 0.05).powi(2)).exp();
    }
    // Dunes on the plains.
    let dunes = fade_out(cell, 2.5, 6.0);
    if dunes > 0.0 {
        h += dunes * plains * 1.5 * ((x * 0.8 + y * 0.6) / 7.0 + 5.0 * noise(x / 50.0, y / 50.0, 9)).sin();
    }
    // Boulder fields: rounded rocks 7 to 11 units across, about one cell of 20 units in two has one.
    h += bumps(x, y, cell, &Bumps { grid: 20.0, seed: 40, chance: 0.5, clear: 9.0, sigma: (3.0, 1.6), height: (3.0, 6.0) });
    // Hoodoos: squat towers, 10 to 28 units tall.
    h += bumps(x, y, cell, &Bumps { grid: 45.0, seed: 50, chance: 0.4, clear: 18.0, sigma: (5.0, 2.5), height: (10.0, 18.0) });
    // Spires: narrow tall towers.
    h += bumps(x, y, cell, &Bumps { grid: 64.0, seed: 20, chance: 0.4, clear: 28.0, sigma: (8.0, 7.0), height: (22.0, 48.0) });
    // Craters: a bowl with a raised rim.
    let crater = fade_out(cell, 15.0, 45.0);
    if crater > 0.0 {
        let (cx, cy) = ((x / 260.0).floor() as i64, (y / 260.0).floor() as i64);
        for j in cy - 1..=cy + 1 {
            for i in cx - 1..=cx + 1 {
                if hash(i, j, 30) > 0.22 {
                    continue;
                }
                let px = (i as f64 + 0.2 + 0.6 * hash(i, j, 31)) * 260.0;
                let py = (j as f64 + 0.2 + 0.6 * hash(i, j, 32)) * 260.0;
                if px * px + py * py < 3600.0 {
                    continue;
                }
                let radius = 30.0 + 45.0 * hash(i, j, 33);
                let d = ((x - px).powi(2) + (y - py).powi(2)).sqrt();
                if d < 1.6 * radius {
                    let u = d / radius;
                    h -= crater * 14.0 * (1.0 - u * u).max(0.0);
                    h += crater * 7.0 * (-((d - radius) / (0.18 * radius)).powi(2)).exp();
                }
            }
        }
    }
    h.max(MIN_HEIGHT) as f32
}

/// One kind of Gaussian bump scattered over a jittered grid.
struct Bumps {
    /// Size of the grid cells that each may hold one bump.
    grid: f64,
    seed: u64,
    /// Chance that a grid cell has one.
    chance: f64,
    /// No bump centre within this distance of the origin.
    clear: f64,
    /// Width: `(base, random extra)`.
    sigma: (f64, f64),
    /// Height: `(base, random extra)`.
    height: (f64, f64),
}

/// Sum of the bumps of one kind near `(x, y)`; each fades out smoothly once the lattice cell is about
/// as wide as the bump (a bump narrower than a cell cannot be shown and would flicker).
fn bumps(x: f64, y: f64, cell: f64, k: &Bumps) -> f64 {
    if cell > 1.8 * (k.sigma.0 + k.sigma.1) {
        return 0.0;
    }
    let (cx, cy) = ((x / k.grid).floor() as i64, (y / k.grid).floor() as i64);
    let mut sum = 0.0;
    for j in cy - 1..=cy + 1 {
        for i in cx - 1..=cx + 1 {
            if hash(i, j, k.seed) > k.chance {
                continue;
            }
            let px = (i as f64 + 0.15 + 0.7 * hash(i, j, k.seed + 1)) * k.grid;
            let py = (j as f64 + 0.15 + 0.7 * hash(i, j, k.seed + 2)) * k.grid;
            if px * px + py * py < k.clear * k.clear {
                continue;
            }
            let sigma = k.sigma.0 + k.sigma.1 * hash(i, j, k.seed + 4);
            let height = k.height.0 + k.height.1 * hash(i, j, k.seed + 3);
            let d2 = ((x - px).powi(2) + (y - py).powi(2)) / (sigma * sigma);
            sum += fade_out(cell, 0.9 * sigma, 1.8 * sigma) * height * (-d2).exp();
        }
    }
    sum
}

/// Height of the land as a lattice cell of width `cell` should show it: the **average of the full-detail
/// land over the cell's footprint**, taken on a small grid of sample points (1 for the near cells, up
/// to 4x4 for the widest). Averaging keeps the *mass* of every feature at every distance: a far
/// mountain is a broad low shape that is really there and simply sharpens as you walk to it, and a
/// boulder or spire you leave behind blurs into the ground instead of switching off. (Dropping detail by
/// cell size, as `world_height`'s own `cell` argument does, loses features and even flips ridged
/// mountains to a plateau, which is why the window does not use it.) With `cell <= 5` it is exactly
/// `world_height(x, y, 2.5)`, so the walking surface in the uniform middle is unchanged.
pub fn world_height_filtered(x: f64, y: f64, cell: f64) -> f32 {
    const NEAR: f64 = 2.5;
    let n = ((cell / 5.0).ceil() as usize).clamp(1, 4);
    if n == 1 {
        return world_height(x, y, NEAR);
    }
    let step = cell / n as f64;
    let start = -0.5 * cell + 0.5 * step;
    let mut sum = 0.0f64;
    for j in 0..n {
        for i in 0..n {
            sum += world_height(x + start + i as f64 * step, y + start + j as f64 * step, NEAR) as f64;
        }
    }
    (sum / (n * n) as f64) as f32
}

// ───────────────────────── the window ─────────────────────────

/// Distance from the window's middle of lattice line `k` (`-N/2 ..= N/2`), in world units.
pub fn lattice_offset(k: i32) -> f32 {
    let (mut d, mut c) = (0.0f32, WORLD_CELL);
    for i in 0..k.unsigned_abs() as usize {
        if i >= WORLD_UNI {
            c *= GROW;
        }
        d += c;
    }
    k.signum() as f32 * d
}

/// Distance from the window's middle to its far rim along an axis, in world units (about 700).
pub fn world_horizon() -> f32 {
    lattice_offset(WORLD_N as i32 / 2)
}

fn top(i: usize, j: usize) -> u32 {
    (j * (WORLD_N + 1) + i) as u32
}

fn bottom(i: usize, j: usize) -> u32 {
    ((WORLD_N + 1) * (WORLD_N + 1) + j * (WORLD_N + 1) + i) as u32
}

/// The window's points for a centre at lattice cell `origin` (world position `origin * WORLD_CELL`),
/// in coordinates relative to that centre, and the heights of the top grid (row `j`, column `i` at
/// `j * (N + 1) + i`, the same order as the first half of the points).
pub fn window_points(origin: [i64; 2]) -> (Vec<Vec3>, Vec<f32>) {
    let n1 = WORLD_N + 1;
    let half = (WORLD_N / 2) as i32;
    let offs: Vec<f32> = (0..n1).map(|i| lattice_offset(i as i32 - half)).collect();
    let spacing: Vec<f32> = (0..n1)
        .map(|i| {
            let k = (i as i32 - half).abs();
            lattice_offset(k + 1) - lattice_offset(k)
        })
        .collect();
    let mut heights = vec![0.0f32; n1 * n1];
    for j in 0..n1 {
        for i in 0..n1 {
            let gx = origin[0] as f64 * WORLD_CELL as f64 + offs[i] as f64;
            let gy = origin[1] as f64 * WORLD_CELL as f64 + offs[j] as f64;
            let cell = spacing[i].max(spacing[j]) as f64;
            // The outer rings fade to 0 so the far rim is a flat edge, not a random cliff.
            let ring = half - (i as i32 - half).abs().max((j as i32 - half).abs());
            let fade = match ring {
                0 => 0.0,
                1 => 0.35,
                2 => 0.7,
                _ => 1.0,
            };
            heights[j * n1 + i] = world_height_filtered(gx, gy, cell) * fade;
        }
    }
    let mut pts = Vec::with_capacity(2 * n1 * n1);
    for j in 0..n1 {
        for i in 0..n1 {
            pts.push(Vec3::new(offs[i], offs[j], heights[j * n1 + i]));
        }
    }
    for j in 0..n1 {
        for i in 0..n1 {
            pts.push(Vec3::new(offs[i], offs[j], WORLD_FLOOR));
        }
    }
    (pts, heights)
}

/// The window's quads (the same for every origin), all wound outward.
pub fn window_faces() -> Vec<[u32; 4]> {
    let n = WORLD_N;
    let mut f: Vec<[u32; 4]> = Vec::with_capacity(2 * n * n + 4 * n);
    for j in 0..n {
        for i in 0..n {
            f.push([top(i, j), top(i + 1, j), top(i + 1, j + 1), top(i, j + 1)]);
            f.push([bottom(i, j), bottom(i, j + 1), bottom(i + 1, j + 1), bottom(i + 1, j)]);
        }
    }
    for k in 0..n {
        f.push([top(k, 0), bottom(k, 0), bottom(k + 1, 0), top(k + 1, 0)]); // -y
        f.push([top(k, n), top(k + 1, n), bottom(k + 1, n), bottom(k, n)]); // +y
        f.push([top(0, k + 1), bottom(0, k + 1), bottom(0, k), top(0, k)]); // -x
        f.push([top(n, k), bottom(n, k), bottom(n, k + 1), top(n, k + 1)]); // +x
    }
    f
}

/// The window as a mesh, with the top heights.
pub fn world_window(origin: [i64; 2]) -> (Mesh, Vec<f32>) {
    let (pts, heights) = window_points(origin);
    let faces = window_faces();
    let refs: Vec<&[u32]> = faces.iter().map(|f| f.as_slice()).collect();
    (Mesh::from_polygons(pts, &refs).expect("world window is valid"), heights)
}

fn bspline(t: f32) -> [f32; 4] {
    let t2 = t * t;
    let t3 = t2 * t;
    [
        (1.0 - t).powi(3) / 6.0,
        (3.0 * t3 - 6.0 * t2 + 4.0) / 6.0,
        (-3.0 * t3 + 3.0 * t2 + 3.0 * t + 1.0) / 6.0,
        t3 / 6.0,
    ]
}

/// Height of the drawn surface at `(x, y)` (window coordinates), or `None` outside the part of the
/// uniform middle where the surface only depends on regular grid points (one cell in from its edge,
/// that is `|x|, |y| < 7 * WORLD_CELL`).
pub fn surface_height(heights: &[f32], x: f32, y: f32) -> Option<f32> {
    let n1 = WORLD_N + 1;
    let half = (WORLD_N / 2) as i32;
    let (u, v) = (x / WORLD_CELL + half as f32, y / WORLD_CELL + half as f32);
    if !u.is_finite() || !v.is_finite() {
        return None;
    }
    let (i0, j0) = (u.floor() as i32, v.floor() as i32);
    let lo = half - WORLD_UNI as i32 + 1;
    let hi = half + WORLD_UNI as i32 - 2;
    if i0 < lo || i0 > hi || j0 < lo || j0 > hi {
        return None;
    }
    let (wx, wy) = (bspline(u - i0 as f32), bspline(v - j0 as f32));
    let mut z = 0.0;
    for (b, wb) in wy.iter().enumerate() {
        for (a, wa) in wx.iter().enumerate() {
            let (i, j) = ((i0 - 1) as usize + a, (j0 - 1) as usize + b);
            z += heights[j * n1 + i] * wa * wb;
        }
    }
    Some(z)
}

// ───────────────────────── walking ─────────────────────────

/// Downward acceleration (units per second squared).
const GRAVITY: f32 = 22.0;
/// Take-off speed of a jump: it rises about 1.6 units.
const JUMP_SPEED: f32 = 8.4;
const WALK_SPEED: f32 = 6.0;
const RUN_SPEED: f32 = 14.0;
const FLY_SPEED: f32 = 20.0;
const FLY_RUN_SPEED: f32 = 70.0;
/// How far ahead the walker looks to judge a slope or ledge, in units.
const PROBE: f32 = 0.4;
/// The most the ground may rise over `PROBE` and still be walked: slopes up to 1.2 (50 degrees), ledges up to 0.48.
const RISE_CAP: f32 = 0.48;
/// Longest physics step; longer frames are split so nothing tunnels through the ground.
const MAX_SUBSTEP: f32 = 1.0 / 120.0;

/// What the player asks for this frame. `yaw` is the view's yaw (forward is `(-sin, cos)`).
#[derive(Clone, Copy, Debug, Default)]
pub struct WalkInput {
    pub forward: f32,
    pub right: f32,
    pub up: f32,
    pub jump: bool,
    pub run: bool,
    pub yaw: f32,
}

/// A player standing on the ground (`pos` is at the feet) with gravity, jumping, slope limits and a
/// fly mode. The ground is any `Fn(x, y) -> height`; `f32::INFINITY` means "solid wall".
#[derive(Clone, Copy, Debug)]
pub struct Walker {
    pub pos: Vec3,
    pub vel: Vec3,
    pub grounded: bool,
    pub flying: bool,
}

impl Walker {
    pub fn new(pos: Vec3) -> Self {
        Self { pos, vel: Vec3::ZERO, grounded: false, flying: false }
    }

    /// Advances by `dt` seconds.
    pub fn step(&mut self, dt: f32, input: &WalkInput, ground: &dyn Fn(f32, f32) -> f32) {
        let dt = dt.clamp(0.0, 0.1);
        let n = ((dt / MAX_SUBSTEP).ceil() as usize).max(1);
        for _ in 0..n {
            self.substep(dt / n as f32, input, ground);
        }
    }

    /// Whether the feet may move to `(tx, ty)` (see the rule in `substep`).
    fn can_go(&self, tx: f32, ty: f32, ground: &dyn Fn(f32, f32) -> f32) -> bool {
        let (dx, dy) = (tx - self.pos.x, ty - self.pos.y);
        let len = dx.hypot(dy);
        if len < 1e-9 {
            return true;
        }
        if !self.grounded {
            return ground(tx, ty) <= self.pos.z + 0.02;
        }
        let (ux, uy) = (dx / len, dy / len);
        ground(tx, ty) - self.pos.z <= RISE_CAP && ground(self.pos.x + ux * PROBE, self.pos.y + uy * PROBE) - self.pos.z <= RISE_CAP
    }

    fn substep(&mut self, h: f32, input: &WalkInput, ground: &dyn Fn(f32, f32) -> f32) {
        let (s, c) = input.yaw.sin_cos();
        let (fwd, right) = ((-s, c), (c, s));
        let (mut wx, mut wy) = (fwd.0 * input.forward + right.0 * input.right, fwd.1 * input.forward + right.1 * input.right);
        let len = (wx * wx + wy * wy).sqrt();
        if len > 1.0 {
            wx /= len;
            wy /= len;
        }
        let speed = match (self.flying, input.run) {
            (false, false) => WALK_SPEED,
            (false, true) => RUN_SPEED,
            (true, false) => FLY_SPEED,
            (true, true) => FLY_RUN_SPEED,
        };
        // Quick to respond on the ground, hardly any steering in the air.
        let k = if self.grounded || self.flying { 14.0 } else { 3.0 };
        let a = 1.0 - (-k * h).exp();
        self.vel.x += (wx * speed - self.vel.x) * a;
        self.vel.y += (wy * speed - self.vel.y) * a;
        if self.flying {
            self.vel.z += (input.up.clamp(-1.0, 1.0) * speed - self.vel.z) * a;
        } else {
            if input.jump && self.grounded {
                self.vel.z = JUMP_SPEED;
                self.grounded = false;
            }
            self.vel.z = (self.vel.z - GRAVITY * h).max(-60.0);
        }

        // Sideways. On the ground the land ahead may rise by `RISE_CAP` (a ledge, or a slope up to
        // `MAX_CLIMB`), judged over a fixed look-ahead so tiny steps cannot creep up a cliff; in the
        // air the ground may not rise above the feet at all.
        let (dx, dy) = (self.vel.x * h, self.vel.y * h);
        let (nx, ny) = (self.pos.x + dx, self.pos.y + dy);
        if self.can_go(nx, ny, ground) {
            self.pos.x = nx;
            self.pos.y = ny;
        } else if self.can_go(nx, self.pos.y, ground) {
            self.pos.x = nx;
            self.vel.y = 0.0;
        } else if self.can_go(self.pos.x, ny, ground) {
            self.pos.y = ny;
            self.vel.x = 0.0;
        } else {
            self.vel.x = 0.0;
            self.vel.y = 0.0;
        }

        // Up and down.
        self.pos.z += self.vel.z * h;
        let g = ground(self.pos.x, self.pos.y);
        if !g.is_finite() {
            return;
        }
        if self.pos.z <= g {
            self.pos.z = g;
            if self.vel.z < 0.0 {
                self.vel.z = 0.0;
            }
            self.grounded = true;
        } else if self.grounded && !self.flying && self.pos.z - g < 0.35 && self.vel.z <= 0.0 {
            self.pos.z = g; // stay on the ground going downhill
        } else {
            self.grounded = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    const FAR: [i64; 2] = [123_456_789, -987_654_321];

    // ── terrain ──

    #[test]
    fn terrain_is_deterministic_and_finite_everywhere() {
        for &(x, y) in &[(0.0, 0.0), (1e6, -3e6), (-2e9, 5e9), (12.3456, -78.91)] {
            let a = world_height(x, y, 2.5);
            assert_eq!(a, world_height(x, y, 2.5));
            assert!(a.is_finite() && a >= MIN_HEIGHT as f32, "({x}, {y}) -> {a}");
        }
    }

    #[test]
    fn terrain_is_varied_and_not_periodic() {
        // Sample a 20 km square: it has deep and tall places, and a good share of each.
        let (mut lo, mut hi, mut tall, mut low, mut n) = (f32::MAX, f32::MIN, 0, 0, 0);
        for j in 0..100 {
            for i in 0..100 {
                let h = world_height(i as f64 * 200.0 - 10_000.0, j as f64 * 200.0 - 10_000.0, 2.5);
                lo = lo.min(h);
                hi = hi.max(h);
                tall += (h > 40.0) as i32;
                low += (h < 4.0) as i32;
                n += 1;
            }
        }
        assert!(hi - lo > 80.0, "relief {lo}..{hi}");
        assert!(tall > n / 50 && tall < n / 2, "tall share {tall}/{n}");
        assert!(low > n / 50, "low share {low}/{n}");
        // Not a repeating tile.
        assert_ne!(world_height(100.0, 100.0, 2.5), world_height(100.0 + 4096.0, 100.0, 2.5));
    }

    #[test]
    fn terrain_is_continuous() {
        // Even the steepest feature (a spire) is a smooth slope: no jumps between close samples.
        let mut worst = 0.0f32;
        for j in 0..200 {
            for i in 0..200 {
                let (x, y) = (i as f64 * 0.9 - 90.0 + 400.0, j as f64 * 0.9 - 90.0 - 300.0);
                let (a, b) = (world_height(x, y, 2.5), world_height(x + 0.25, y, 2.5));
                worst = worst.max((a - b).abs() / 0.25);
            }
        }
        assert!(worst < 12.0, "steepest slope {worst}");
    }

    #[test]
    fn the_start_is_clear() {
        // No boulder, hoodoo, spire or crater centre near the origin: the ground within 5 units is gentle.
        for k in 0..64 {
            let a = k as f64 / 64.0 * std::f64::consts::TAU;
            let (h0, h1) = (world_height(5.0 * a.cos(), 5.0 * a.sin(), 2.5), world_height(4.0 * a.cos(), 4.0 * a.sin(), 2.5));
            assert!((h0 - h1).abs() < 3.0, "a sharp feature at the start, angle {a}");
        }
        // And the big towers stay away for 28 units.
        let (mut tallest, mut at) = (f32::MIN, 0.0);
        for k in 0..64 {
            let a = k as f64 / 64.0 * std::f64::consts::TAU;
            let h = world_height(22.0 * a.cos(), 22.0 * a.sin(), 2.5);
            if h > tallest {
                tallest = h;
                at = a;
            }
        }
        let base = world_height(0.0, 0.0, 2.5);
        assert!(tallest - base < 30.0, "a tower {} units over the start at angle {at}", tallest - base);
    }

    #[test]
    fn there_is_scenery_close_to_the_player() {
        // Within 60 units of the start (a walk of ten seconds) the ground has real rocks on it: count the
        // lattice points that stand clearly above their neighbours' average.
        let cell = WORLD_CELL as f64;
        let mut peaks = 0;
        let r = 24;
        for j in -r..=r {
            for i in -r..=r {
                let (x, y) = (i as f64 * cell, j as f64 * cell);
                let around = [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().map(|(a, b)| world_height(x + *a as f64 * 2.0 * cell, y + *b as f64 * 2.0 * cell, 2.5)).sum::<f32>() / 4.0;
                if world_height(x, y, 2.5) - around > 2.0 {
                    peaks += 1;
                }
            }
        }
        assert!(peaks >= 12, "only {peaks} rocks within 60 units");
    }

    #[test]
    fn features_fade_with_the_cell_size_without_jumps() {
        // The land seen from far away (big cells) is the same land with less detail: no sample may
        // jump by more than a few units when the cell size changes by 2%, anywhere.
        let mut worst = 0.0f32;
        for j in 0..60 {
            for i in 0..60 {
                let (x, y) = (i as f64 * 37.0 - 900.0, j as f64 * 41.0 + 300.0);
                let mut cell = 2.5;
                let mut prev = world_height(x, y, cell);
                while cell < 220.0 {
                    cell *= 1.02;
                    let now = world_height(x, y, cell);
                    worst = worst.max((now - prev).abs());
                    prev = now;
                }
            }
        }
        assert!(worst < 4.0, "a feature popped by {worst} units between neighbouring cell sizes");
    }

    #[test]
    fn far_land_keeps_the_big_shapes() {
        // Coarse cells keep the mountains and basins: the filtered heights at cell 2.5 and cell 40 agree to
        // within the detail that is smaller than 40 units, which is a fraction of the relief.
        let (mut err, mut var, mut n) = (0.0f64, 0.0f64, 0);
        for j in 0..80 {
            for i in 0..80 {
                let (x, y) = (i as f64 * 150.0 - 6000.0, j as f64 * 150.0 - 6000.0);
                let (a, b) = (world_height(x, y, 2.5) as f64, world_height_filtered(x, y, 40.0) as f64);
                err += (a - b).powi(2);
                var += a * a;
                n += 1;
            }
        }
        let _ = n;
        assert!(err < 0.35 * var, "the far land lost its shape: err {err:.0} of {var:.0}");
    }

    // ── window ──

    fn window(origin: [i64; 2]) -> (Mesh, Vec<f32>) {
        world_window(origin)
    }

    #[test]
    fn window_has_the_expected_counts() {
        let (m, h) = window([0, 0]);
        let n = WORLD_N;
        assert_eq!(m.face_count(), 2 * n * n + 4 * n);
        assert_eq!(m.point_count(), 2 * (n + 1) * (n + 1));
        assert_eq!(h.len(), (n + 1) * (n + 1));
        assert!(m.iter_faces().all(|f| f.len() == 4));
    }

    #[test]
    fn window_is_closed_consistently_wound_and_outward() {
        let (m, _) = window(FAR);
        let mut dir: HashMap<(u32, u32), u32> = HashMap::new();
        for f in m.iter_faces() {
            for k in 0..f.len() {
                *dir.entry((f[k], f[(k + 1) % f.len()])).or_default() += 1;
            }
        }
        assert!(dir.values().all(|c| *c == 1), "an edge is used twice (inconsistent winding)");
        for (a, b) in dir.keys() {
            assert!(dir.contains_key(&(*b, *a)), "edge {a}-{b} has no partner (open mesh)");
        }
        let (v, e, f) = (m.point_count() as i64, dir.len() as i64 / 2, m.face_count() as i64);
        assert_eq!(v - e + f, 2);
        let p = m.positions();
        let mut vol = 0.0f64;
        for f in m.iter_faces() {
            for t in 1..f.len() - 1 {
                let (a, b, c) = (p[f[0] as usize].as_dvec3(), p[f[t] as usize].as_dvec3(), p[f[t + 1] as usize].as_dvec3());
                vol += a.dot(b.cross(c)) / 6.0;
            }
        }
        assert!(vol > 0.0, "volume {vol}: faces point inward");
    }

    #[test]
    fn neighbouring_windows_agree_on_the_ground_they_share() {
        // Moving the window by whole cells keeps the terrain under it: same world point, same height.
        let (_, a) = window([10, 20]);
        let (_, b) = window([13, 20]);
        let n1 = WORLD_N + 1;
        let half = WORLD_N / 2;
        for j in half - 4..=half + 4 {
            for i in half - 4..=half + 1 {
                assert_eq!(a[j * n1 + i + 3], b[j * n1 + i], "column {i} row {j}");
            }
        }
    }

    #[test]
    fn the_lattice_is_uniform_in_the_middle_and_widens_outside() {
        assert_eq!(lattice_offset(0), 0.0);
        assert_eq!(lattice_offset(3), 3.0 * WORLD_CELL);
        assert_eq!(lattice_offset(-3), -3.0 * WORLD_CELL);
        let w = |k: i32| lattice_offset(k + 1) - lattice_offset(k);
        assert_eq!(w(WORLD_UNI as i32 - 1), WORLD_CELL);
        assert!(w(WORLD_UNI as i32) > WORLD_CELL && w(WORLD_N as i32 / 2 - 1) > w(WORLD_UNI as i32));
        let horizon = lattice_offset(WORLD_N as i32 / 2);
        assert!((300.0..900.0).contains(&horizon), "horizon {horizon}");
    }

    #[test]
    fn surface_height_matches_the_grid_and_is_smooth() {
        let (pts, h) = window_points([5, -7]);
        let n1 = WORLD_N + 1;
        let half = WORLD_N / 2;
        // At a vertex the B-spline is the (1, 4, 1) average of the neighbouring heights (the limit rule).
        for (i, j) in [(half, half), (half + 2, half - 1), (half - 3, half + 3)] {
            let v = pts[j * n1 + i];
            let at = |di: usize, dj: usize| h[(j + dj - 1) * n1 + i + di - 1];
            let w = [1.0, 4.0, 1.0];
            let mut want = 0.0;
            for dj in 0..3 {
                for di in 0..3 {
                    want += w[di] * w[dj] * at(di, dj) / 36.0;
                }
            }
            let got = surface_height(&h, v.x, v.y).unwrap();
            assert!((got - want).abs() < 1e-3, "({i},{j}) got {got} want {want}");
        }
        // Continuous across cell borders.
        let (a, b) = (surface_height(&h, 2.4999, 1.0).unwrap(), surface_height(&h, 2.5001, 1.0).unwrap());
        assert!((a - b).abs() < 1e-2);
        // And it knows where it stops.
        assert!(surface_height(&h, 1000.0, 0.0).is_none());
        assert!(surface_height(&h, f32::NAN, 0.0).is_none());
        let edge = (WORLD_UNI as f32 - 1.0) * WORLD_CELL;
        assert!(surface_height(&h, edge - 0.1, 0.0).is_some() && surface_height(&h, edge + 0.1, 0.0).is_none());
    }

    #[test]
    fn re_centring_the_window_does_not_move_the_ground_under_the_player() {
        // The app shifts the window by whole cells and subtracts the same from the player: same ground.
        let start = [123_456, -654_321];
        let (_, before) = window_points(start);
        for shift in [[3i64, -2], [-4, 0], [0, 5], [4, 4]] {
            let t = std::time::Instant::now();
            let (_, after) = window_points([start[0] + shift[0], start[1] + shift[1]]);
            let ms = t.elapsed().as_secs_f64() * 1e3;
            for (x, y) in [(0.0f32, 0.0f32), (7.3, -4.9), (-9.1, 3.3), (4.0, 10.0)] {
                let (nx, ny) = (x - shift[0] as f32 * WORLD_CELL, y - shift[1] as f32 * WORLD_CELL);
                // Only compare where both windows are in their regular middle.
                if let (Some(a), Some(b)) = (surface_height(&before, x, y), surface_height(&after, nx, ny)) {
                    assert!((a - b).abs() < 1e-3, "shift {shift:?} at ({x}, {y}): {a} vs {b}");
                }
            }
            eprintln!("window_points for a shift of {shift:?}: {ms:.2} ms");
        }
    }

    #[test]
    fn what_is_far_away_is_still_there_when_you_arrive() {
        // Cell size at the window's far end is about 215 units. The filtered far land must keep the
        // big shapes: compare it with a brute-force 24x24 average of the same land, and check that the
        // far view of a mountain range is high where the near view is high (never a flat plateau).
        let cell = 200.0;
        let mut worst = 0.0f32;
        let (mut hi_far, mut hi_near, mut n) = (0, 0, 0);
        for j in 0..40 {
            for i in 0..40 {
                let (x, y) = (i as f64 * 1300.0 - 26_000.0, j as f64 * 1300.0 - 26_000.0);
                let far = world_height_filtered(x, y, cell);
                let mut sum = 0.0f64;
                for b in 0..24 {
                    for a in 0..24 {
                        sum += world_height(x + (a as f64 + 0.5) * cell / 24.0 - cell / 2.0, y + (b as f64 + 0.5) * cell / 24.0 - cell / 2.0, 2.5) as f64;
                    }
                }
                let truth = (sum / 576.0) as f32;
                worst = worst.max((far - truth).abs());
                hi_far += (far > 30.0) as i32;
                hi_near += (truth > 30.0) as i32;
                n += 1;
            }
        }
        assert!(worst < 14.0, "far height off by {worst} from the true average");
        assert!((hi_far - hi_near).abs() <= n / 25 + 1, "mountain share far {hi_far} vs real {hi_near} of {n}");
    }

    #[test]
    fn near_cells_are_the_exact_land() {
        for &(x, y) in &[(0.0, 0.0), (123.4, -56.7), (5e6, -3e6)] {
            assert_eq!(world_height_filtered(x, y, 2.5), world_height(x, y, 2.5));
            assert_eq!(world_height_filtered(x, y, 5.0), world_height(x, y, 2.5));
        }
    }

    #[test]
    fn a_window_far_away_costs_little_to_build() {
        let t = std::time::Instant::now();
        let _ = window_points([123_456_789, 55]);
        let ms = t.elapsed().as_secs_f64() * 1e3;
        eprintln!("window_points (filtered): {ms:.1} ms");
        assert!(ms < 2000.0, "{ms} ms");
    }

    // ── walking ──

    fn flat(_x: f32, _y: f32) -> f32 {
        0.0
    }

    fn settle(w: &mut Walker, ground: &dyn Fn(f32, f32) -> f32, seconds: f32) {
        for _ in 0..(seconds * 60.0) as usize {
            w.step(1.0 / 60.0, &WalkInput::default(), ground);
        }
    }

    #[test]
    fn gravity_pulls_the_player_down_onto_the_ground() {
        let mut w = Walker::new(Vec3::new(0.0, 0.0, 10.0));
        w.step(1.0 / 60.0, &WalkInput::default(), &flat);
        assert!(w.pos.z < 10.0 && !w.grounded);
        settle(&mut w, &flat, 2.0);
        assert!(w.grounded && w.pos.z == 0.0 && w.vel.z == 0.0);
    }

    #[test]
    fn a_jump_leaves_the_ground_and_comes_back() {
        let mut w = Walker::new(Vec3::ZERO);
        settle(&mut w, &flat, 0.2);
        assert!(w.grounded);
        let jump = WalkInput { jump: true, ..Default::default() };
        let mut peak = 0.0f32;
        w.step(1.0 / 60.0, &jump, &flat);
        assert!(!w.grounded && w.vel.z > 0.0);
        for _ in 0..120 {
            w.step(1.0 / 60.0, &WalkInput::default(), &flat);
            peak = peak.max(w.pos.z);
        }
        let want = JUMP_SPEED * JUMP_SPEED / (2.0 * GRAVITY);
        assert!((peak - want).abs() < 0.1 * want, "peak {peak}, expected about {want}");
        assert!(w.grounded && w.pos.z == 0.0);
    }

    #[test]
    fn no_jump_in_the_air() {
        let mut w = Walker::new(Vec3::new(0.0, 0.0, 5.0));
        let jump = WalkInput { jump: true, ..Default::default() };
        for _ in 0..10 {
            w.step(1.0 / 60.0, &jump, &flat);
        }
        assert!(w.vel.z < 0.0, "jumped while falling: {}", w.vel.z);
    }

    #[test]
    fn walking_is_in_the_direction_of_the_view_and_run_is_faster() {
        // yaw 0 looks along +y; a quarter turn left (yaw +90 degrees) looks along -x.
        let go = |yaw: f32, run: bool| {
            let mut w = Walker::new(Vec3::ZERO);
            settle(&mut w, &flat, 0.1);
            let input = WalkInput { forward: 1.0, yaw, run, ..Default::default() };
            for _ in 0..120 {
                w.step(1.0 / 60.0, &input, &flat);
            }
            w.pos
        };
        let a = go(0.0, false);
        assert!(a.y > 8.0 && a.x.abs() < 0.01, "{a:?}");
        let b = go(std::f32::consts::FRAC_PI_2, false);
        assert!(b.x < -8.0 && b.y.abs() < 0.01, "{b:?}");
        assert!(go(0.0, true).y > 2.0 * a.y);
        // Diagonals are not faster than straight ahead.
        let mut w = Walker::new(Vec3::ZERO);
        settle(&mut w, &flat, 0.1);
        let diag = WalkInput { forward: 1.0, right: 1.0, ..Default::default() };
        for _ in 0..120 {
            w.step(1.0 / 60.0, &diag, &flat);
        }
        assert!(w.pos.truncate().length() < a.y * 1.02);
    }

    #[test]
    fn a_wall_blocks_and_a_small_step_does_not() {
        // A wall 4 units high from y = 5, and a 0.3 step from y = 2.
        let ground = |_x: f32, y: f32| if y >= 5.0 { 4.0 } else if y >= 2.0 { 0.3 } else { 0.0 };
        let mut w = Walker::new(Vec3::ZERO);
        settle(&mut w, &ground, 0.1);
        let input = WalkInput { forward: 1.0, ..Default::default() };
        for _ in 0..300 {
            w.step(1.0 / 60.0, &input, &ground);
        }
        assert!(w.pos.y < 5.0 && w.pos.y > 4.5, "stopped at y = {}", w.pos.y);
        assert!((w.pos.z - 0.3).abs() < 1e-4, "stood on the step at z = {}", w.pos.z);
    }

    #[test]
    fn a_jump_gets_over_a_low_wall() {
        let ground = |_x: f32, y: f32| if y >= 5.0 { 1.2 } else { 0.0 };
        let mut w = Walker::new(Vec3::new(0.0, 3.0, 0.0));
        settle(&mut w, &ground, 0.1);
        let mut over = false;
        for t in 0..240 {
            let input = WalkInput { forward: 1.0, jump: w.grounded && w.pos.y > 4.2, ..Default::default() };
            w.step(1.0 / 60.0, &input, &ground);
            over |= w.pos.y > 6.0;
            let _ = t;
        }
        assert!(over, "never got over, y = {}", w.pos.y);
    }

    #[test]
    fn slopes_can_be_walked_up_until_they_are_too_steep() {
        let climb = |slope: f32| {
            let ground = move |_x: f32, y: f32| slope * y.max(0.0);
            let mut w = Walker::new(Vec3::ZERO);
            settle(&mut w, &ground, 0.1);
            let input = WalkInput { forward: 1.0, ..Default::default() };
            for _ in 0..180 {
                w.step(1.0 / 60.0, &input, &ground);
            }
            w.pos
        };
        let gentle = climb(0.5);
        assert!(gentle.y > 10.0 && (gentle.z - 0.5 * gentle.y).abs() < 0.01, "{gentle:?}");
        let cliff = climb(3.0);
        assert!(cliff.y < 1.0, "walked up a 3:1 slope to y = {}", cliff.y);
    }

    #[test]
    fn walking_downhill_keeps_the_feet_on_the_ground() {
        let ground = |_x: f32, y: f32| 0.5 * (20.0 - y).max(0.0);
        let mut w = Walker::new(Vec3::new(0.0, 0.0, 10.0));
        settle(&mut w, &ground, 0.5);
        let input = WalkInput { forward: 1.0, run: true, ..Default::default() };
        for _ in 0..60 {
            w.step(1.0 / 60.0, &input, &ground);
            assert!(w.grounded, "left the ground walking down at y = {}", w.pos.y);
        }
    }

    #[test]
    fn flying_ignores_gravity_but_not_the_ground() {
        let mut w = Walker::new(Vec3::new(0.0, 0.0, 30.0));
        w.flying = true;
        settle(&mut w, &flat, 1.0);
        assert!((w.pos.z - 30.0).abs() < 1e-3, "drifted to {}", w.pos.z);
        let down = WalkInput { up: -1.0, ..Default::default() };
        for _ in 0..240 {
            w.step(1.0 / 60.0, &down, &flat);
        }
        assert_eq!(w.pos.z, 0.0, "flew into the ground");
    }

    #[test]
    fn long_frames_do_not_tunnel_through_the_ground() {
        let mut w = Walker::new(Vec3::new(0.0, 0.0, 3.0));
        w.vel.z = -60.0;
        w.step(0.1, &WalkInput::default(), &flat);
        assert!(w.pos.z >= 0.0 && w.grounded);
    }

    #[test]
    fn the_player_stays_on_the_drawn_surface_of_the_real_world() {
        // Walk and jump around the actual endless terrain with the same ground the app uses.
        let (_, h) = window_points([0, 0]);
        let ground = |x: f32, y: f32| surface_height(&h, x, y).unwrap_or(f32::INFINITY);
        let g0 = ground(0.0, 0.0);
        let mut w = Walker::new(Vec3::new(0.0, 0.0, g0 + 6.0));
        for t in 0..1200 {
            let input = WalkInput { forward: 1.0, right: ((t / 200) % 2) as f32, jump: t % 90 == 0, yaw: t as f32 * 0.004, run: t > 600, ..Default::default() };
            w.step(1.0 / 60.0, &input, &ground);
            let g = ground(w.pos.x, w.pos.y);
            assert!(g.is_finite() && w.pos.z >= g - 1e-3, "under the ground at step {t}: {} < {g}", w.pos.z);
            if w.pos.truncate().abs().max_element() > 8.0 * WORLD_CELL {
                break; // the app re-centres the window here
            }
        }
    }
}
