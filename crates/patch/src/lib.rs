//! GPU-driven patch rendering for Forge (ported from the `infinimesh` engine).
//!
//! The model is a coarse quad **cage**; every frame the GPU decides which pieces of which
//! patch are worth drawing (frustum, normal-cone and Hi-Z culling, per-edge adaptive LOD,
//! crack-free) and generates their vertices procedurally, so cost follows screen pixels, not
//! polygon count.
//!
//! * [`renderer`]: the wgpu 30 pipeline (cull, indirect draws, Hi-Z) that renders a cage offscreen.
//!
//! The parts that need no GPU to be tested:
//! * [`displacement`]: the sparse height-tile store for multires sculpting (`DispStore`);
//! * [`brush`]: dabs that continue into neighbouring patches (`PatchGraph`, `stamp_across`);
//! * [`pick`]: a ray against the limit patches, giving patch id and uv (`pick_ray`);
//! * [`cage`]: building the quad cage from a [`forge_geometry::Mesh`] (Catmull-Clark), and the
//!   exact buffer layout the shaders read;
//! * [`shaders`]: the WGSL sources, assembled the way the pipeline will compile them.

pub mod brush;
pub mod cage;
pub mod displacement;
pub mod limit;
pub mod multires;
pub mod pick;
pub mod renderer;
pub mod shaders;
pub mod stats;

pub use brush::{patch_scale, stamp_across, stamp_across_with, Link, PatchGraph, PatchPick};
pub use cage::{Cage, CageError};
pub use displacement::{DispStore, TileDelta, TileError};
pub use pick::{pick_ray, PatchHit};
pub use limit::{build as exact_fit, limit_positions, PatchCtrl};
pub use stats::short_count;
pub use renderer::{auto_subdiv_level, FrameStats, GpuCage, PatchParams, PatchProjection, PatchRenderer, PatchView, RenderError};
