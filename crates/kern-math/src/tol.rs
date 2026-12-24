//! Tolerance model. Lengths are millimetres, angles radians.
//!
//! Two points closer than [`LINEAR`] are the same point. Geometry that cannot
//! meet that (intersection curves, imported data) carries a larger tolerance on
//! its own edge or vertex; the global value is never loosened.

/// Linear resolution in mm.
pub const LINEAR: f64 = 1e-7;
/// Directions closer than this are parallel.
pub const ANGULAR: f64 = 1e-11;
/// Models must fit in a cube of this half-size (mm), so that `f64` spacing
/// (about 1.2e-10 at this size) stays far below [`LINEAR`].
pub const MAX_COORD: f64 = 1e6;
