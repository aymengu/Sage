//! GPU-driven patch rendering for Forge (ported from the `infinimesh` engine).
//!
//! The model is a coarse quad **cage**; every frame the GPU decides which pieces of which
//! patch are worth drawing (frustum, normal-cone and Hi-Z culling, per-edge adaptive LOD,
//! crack-free) and generates their vertices procedurally, so cost follows screen pixels, not
//! polygon count.
//!
//! This crate currently holds the two parts that need no GPU to be tested:
//! * [`cage`]: building the quad cage from a [`forge_geometry::Mesh`] (Catmull-Clark), and the
//!   exact buffer layout the shaders read;
//! * [`shaders`]: the WGSL sources, assembled the way the pipeline will compile them.

pub mod cage;
pub mod shaders;

pub use cage::{Cage, CageError};
