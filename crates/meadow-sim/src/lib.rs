//! Meadow Sculpt physics: XPBD cloth draping and hair strand dynamics.
//!
//! Ported from the NumPy solvers in Justin Venable's Tessera Projection Blender add-on
//! (Radical Deepscale), which follow Macklin, Müller and Chentanez, "XPBD: Position-Based
//! Simulation of Compliant Constrained Dynamics" (MIG 2016). No GPU and no `unsafe`, so it
//! builds and tests headless like the other core crates.

// Solvers walk several parallel per-point arrays at once; index loops read clearest.
#![allow(clippy::needless_range_loop)]

pub mod bvh;
pub mod cloth;
pub mod collider;
pub mod contact;
pub mod env;
pub mod hair;
pub mod proxy;

pub use cloth::{Cloth, Fabric, Held, Preset, Quality};
pub use collider::{Collider, Contact};
pub use env::{Environment, Wind, WindZone};
pub use hair::{Hair, HairParams};
pub use proxy::{Embedding, nearest_points};
