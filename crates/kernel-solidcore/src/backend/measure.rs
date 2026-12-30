//! solidcore's measurements ([`Measures`]): the calls of this crate's measure module, unchanged.

use solidcore_record::{Plane, Vec3};
use solidcraft_kernel_api::measure::{BodyMeasure, MassMeasure, Measures};
use solidcraft_kernel_api::pull_side::{FaceFacts, Pull};

use super::Solidcore;
use crate::Result;
use crate::body::Body;

impl Measures for Solidcore {
    fn measure(&self, body: &Body) -> Result<BodyMeasure> {
        crate::measure::measure(body)
    }

    fn measure_mass(&self, body: &Body) -> Result<MassMeasure> {
        crate::measure::measure_mass(body)
    }

    fn measure_inertia(&self, body: &Body) -> Result<Option<[[f64; 3]; 3]>> {
        crate::measure::measure_inertia(body)
    }

    fn levels_along(&self, body: &Body, plane: &Plane) -> Result<[f64; 2]> {
        crate::measure::levels_along(body, plane)
    }

    fn levels_along_direction(&self, body: &Body, at: Vec3, dir: Vec3) -> Result<[f64; 2]> {
        crate::measure::levels_along_direction(body, at, dir)
    }

    fn box_levels(&self, body: &Body, plane: &Plane) -> Result<[f64; 2]> {
        crate::measure::box_levels(body, plane)
    }

    fn reaches_past_plane(&self, body: &Body, plane: &Plane, tol: f64) -> Result<bool> {
        crate::measure::reaches_past_plane(body, plane, tol)
    }

    fn reach_past(&self, body: &Body, end: Vec3, toward: Vec3) -> Result<f64> {
        crate::measure::reach_past(body, end, toward)
    }

    fn pull_side_facts(&self, body: &Body, pull: &Pull) -> Result<Vec<FaceFacts>> {
        crate::pull_side::pull_side_facts(body, pull)
    }

    fn faces_on_pull_plane(&self, body: &Body, pull: &Pull) -> Result<solidcraft_kernel_api::pull_side::PlaneFaces> {
        crate::pull_side::faces_on_pull_plane(body, pull)
    }

    fn normals_past(&self, body: &Body, faces: &[usize], pull: &Pull, angle: f64) -> Result<Vec<solidcraft_kernel_api::pull_side::NormalsPast>> {
        crate::pull_side::normals_past(body, faces, pull, angle)
    }

    fn face_leans_back(&self, body: &Body, face: usize, direction: Vec3, slack: f64) -> Result<Option<bool>> {
        crate::pull_side::face_leans_back(body, face, direction, slack)
    }
}
