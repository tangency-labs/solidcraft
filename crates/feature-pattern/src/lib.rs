//! SolidCraft Pattern on Face: where copies stand on a face ([`face_pattern`]: grids, spaced rows,
//! spirals, even fills and geodesics, the margins and the attractors) and the same on a body's
//! faces ([`body`]: the checks and refusals a feature's evaluation calls). It reaches the kernel
//! only through the kernel adapter (`solidcraft-kernel`, over `kernel-api`): the face queries
//! and the surface evaluation its stations are computed from.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod body;
pub mod face_pattern;
mod kernel;
#[cfg(test)]
mod test_record;

pub use body::{
    FaceEdgeFrame, FaceLayout, FaceStation, Falloff, MAX_EDGE_POINTS, MAX_FACES, MAX_GEODESIC_FREQUENCY, MAX_STATION_COUNT, Noise, attraction,
    face_edge_frames_across, face_edge_points, face_edge_points_across, face_layout_stations, face_placement, face_random_stations, face_stations,
    ramp,
};
