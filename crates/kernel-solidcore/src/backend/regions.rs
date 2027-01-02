//! solidcore's planar region operations ([`Regions`]): the region boolean of
//! [`crate::planar_regions_boolean`], the loop offset of [`crate::offset_loop`] and the point
//! classification of [`crate::region_place`].

use solidcore_ops::prism;
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel_api::{BoolOp, PlanarFaceOn, PlaneDirection, RegionPlace, Regions, SectionRegion};

use super::Solidcore;
use crate::{Body, Result};

impl Regions for Solidcore {
    fn region_boolean(&self, a: &[Region2], b: &[Region2], op: BoolOp, tolerance: f64) -> Result<Vec<Region2>> {
        crate::planar_regions_boolean(a, b, op, tolerance)
    }

    fn offset_loop(&self, lp: &Loop2, distance: f64) -> Result<Vec<Option<Seg2>>> {
        crate::offset_loop(lp, distance)
    }

    fn region_place(&self, region: &Region2, p: Vec2) -> Result<RegionPlace> {
        crate::region_place(region, p)
    }

    fn region_reach_lower(&self, region: &Region2, from: Vec2, along: PlaneDirection) -> Option<f64> {
        match along {
            PlaneDirection::Plane(d) => prism::region_reach_lower(region, from, d),
            PlaneDirection::Projected { x, y, onto } => prism::region_reach_lower_projected(region, from, x, y, onto),
        }
    }

    fn planar_faces_on(&self, body: &Body, plane: &Plane, tolerance: f64) -> Result<Vec<PlanarFaceOn>> {
        let faces = crate::planar_faces_on(body, plane, tolerance)?;
        Ok(faces.into_iter().map(|f| PlanarFaceOn { face: f.face, outward: f.outward, regions: f.regions }).collect())
    }

    fn planar_face_outline(&self, body: &Body, face: usize) -> Result<solidcraft_kernel_api::PlanarFaceOutline> {
        crate::planar_face_outline(body, face)
    }

    fn parallel_faces(&self, body: &Body, plane: &Plane) -> Result<solidcraft_kernel_api::ParallelFaces> {
        crate::parallel_faces(body, plane)
    }

    fn plane_section_regions(&self, body: &Body, plane: &Plane, tolerance: f64) -> Result<Vec<Region2>> {
        crate::plane_section_regions(body, plane, tolerance)
    }

    fn plane_section_regions_within(&self, body: &Body, plane: &Plane, half_spaces: &[(Vec3, Vec3)], tolerance: f64) -> Result<Vec<Region2>> {
        crate::plane_section_regions_within(body, plane, half_spaces, tolerance)
    }

    fn section_measure(&self, body: &Body, plane: &Plane, tolerance: f64) -> Result<Vec<SectionRegion>> {
        crate::section_measure(body, plane, tolerance)
    }

    fn regions_overlap(&self, a: &Region2, b: &Region2, eps: f64) -> Option<bool> {
        crate::regions_overlap(a, b, eps)
    }
}

#[cfg(test)]
mod tests {
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
    use solidcraft_kernel_api::{BoolOp, PlaneDirection, RegionPlace, Regions};

    use crate::backend::Solidcore;

    /// A square's reach from a point is its nearest corner's along the direction; an arc counts
    /// its whole supporting circle; a projected direction is the in-plane one; a value that is no
    /// number is refused.
    #[test]
    fn a_regions_reach_is_its_support_along_the_direction() {
        let k = Solidcore;
        let sq = square(1.0, 2.0, 4.0);
        let at = Vec2::new(0.0, 0.0);
        // outward rounding: each bound is at most the exact reach and within rounding of it
        let below = |r: Option<f64>, exact: f64| r.is_some_and(|r| r <= exact && r > exact - 1e-12);
        assert!(below(k.region_reach_lower(&sq, at, PlaneDirection::Plane(Vec2::new(1.0, 0.0))), 1.0));
        assert!(below(k.region_reach_lower(&sq, at, PlaneDirection::Plane(Vec2::new(0.0, -1.0))), -6.0));
        let along_y = PlaneDirection::Projected { x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0], onto: [0.0, 1.0, 5.0] };
        assert!(below(k.region_reach_lower(&sq, at, along_y), 2.0));
        let disc = Region2 {
            outer: Loop2 { segs: vec![Seg2::Arc { center: Vec2::new(3.0, 0.0), radius: 1.0, start: 0.0, sweep: 0.5 }] },
            holes: Vec::new(),
        };
        assert!(below(k.region_reach_lower(&disc, at, PlaneDirection::Plane(Vec2::new(1.0, 0.0))), 2.0));
        let bad = Region2 { outer: Loop2::polygon(&[Vec2::new(f64::NAN, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)]), holes: Vec::new() };
        assert_eq!(k.region_reach_lower(&bad, at, PlaneDirection::Plane(Vec2::new(1.0, 0.0))), None);
        assert_eq!(k.region_reach_lower(&Region2::default(), at, PlaneDirection::Plane(Vec2::new(1.0, 0.0))), None);
    }

    fn square(x: f64, y: f64, side: f64) -> Region2 {
        Region2 {
            outer: Loop2::polygon(&[Vec2::new(x, y), Vec2::new(x + side, y), Vec2::new(x + side, y + side), Vec2::new(x, y + side)]),
            holes: Vec::new(),
        }
    }

    fn area(r: &Region2) -> f64 {
        let shoelace = |l: &Loop2| {
            l.segs
                .iter()
                .map(|s| match *s {
                    Seg2::Line { a, b } => a.x * b.y - b.x * a.y,
                    _ => f64::NAN,
                })
                .sum::<f64>()
                / 2.0
        };
        shoelace(&r.outer).abs() - r.holes.iter().map(|h| shoelace(h).abs()).sum::<f64>()
    }

    /// Two overlapping squares: their union, cut and common part have the areas the overlap
    /// gives, and squares apart cut nothing from each other.
    #[test]
    fn square_booleans_have_the_areas_of_their_overlap() {
        let k = Solidcore;
        let (a, b) = ([square(0.0, 0.0, 4.0)], [square(2.0, 2.0, 4.0)]);
        let total = |rs: &[Region2]| rs.iter().map(area).sum::<f64>();
        let union = k.region_boolean(&a, &b, BoolOp::Union, 1e-6).unwrap();
        let cut = k.region_boolean(&a, &b, BoolOp::Cut, 1e-6).unwrap();
        let common = k.region_boolean(&a, &b, BoolOp::Intersect, 1e-6).unwrap();
        assert!((total(&union) - 28.0).abs() < 1e-9, "{union:?}");
        assert!((total(&cut) - 12.0).abs() < 1e-9, "{cut:?}");
        assert!((total(&common) - 4.0).abs() < 1e-9, "{common:?}");
        let apart = k.region_boolean(&a, &[square(10.0, 0.0, 1.0)], BoolOp::Cut, 1e-6).unwrap();
        assert!((total(&apart) - 16.0).abs() < 1e-9);
        assert!(k.region_boolean(&a, &b, BoolOp::Union, f64::NAN).is_err(), "a tolerance that is not a number is refused");
    }

    /// A square's loop offset outward by 1 is the square one bigger each way, side by side.
    #[test]
    fn a_square_loop_offsets_outward_by_its_distance() {
        let k = Solidcore;
        let moved = k.offset_loop(&square(0.0, 0.0, 4.0).outer, 1.0).unwrap();
        assert_eq!(moved.len(), 4);
        let lines: Vec<(Vec2, Vec2)> = moved
            .iter()
            .filter_map(|s| match s {
                Some(Seg2::Line { a, b }) => Some((*a, *b)),
                _ => None,
            })
            .collect();
        assert_eq!(lines.len(), 4, "each side offsets to a line: {moved:?}");
        for (a, b) in &lines {
            let on_edge = |v: f64| (v + 1.0).abs() < 1e-9 || (v - 5.0).abs() < 1e-9;
            assert!((on_edge(a.x) && on_edge(b.x) && a.x == b.x) || (on_edge(a.y) && on_edge(b.y) && a.y == b.y), "{lines:?}");
        }
        assert_eq!(k.offset_loop(&square(0.0, 0.0, 4.0).outer, 0.0).unwrap().len(), 4);
    }

    /// A point in a square's material is inside, past it outside, on its side on the boundary.
    #[test]
    fn a_square_places_points_inside_outside_and_on_it() {
        let k = Solidcore;
        let r = square(0.0, 0.0, 4.0);
        assert_eq!(k.region_place(&r, Vec2::new(1.0, 1.0)).unwrap(), RegionPlace::Inside);
        assert_eq!(k.region_place(&r, Vec2::new(5.0, 1.0)).unwrap(), RegionPlace::Outside);
        assert_eq!(k.region_place(&r, Vec2::new(4.0, 2.0)).unwrap(), RegionPlace::Boundary);
        assert!(k.region_place(&r, Vec2::new(f64::INFINITY, 0.0)).is_err());
    }

    /// A box 20 x 10 x 5 seen along Z: its top (level 5, up) and bottom (level 0, down), each
    /// 20 x 10 = 200 in area, and four walls; seen along a plane lifted to its top, the top is at 0.
    #[test]
    fn parallel_faces_reads_a_boxs_top_and_bottom_and_counts_its_walls() {
        let k = Solidcore;
        let body = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(20.0, 10.0, 5.0)).unwrap();
        let read = k.parallel_faces(&body, &Plane::XY).unwrap();
        assert_eq!((read.faces.len(), read.walls, read.other), (2, 4, 0));
        assert!(read.tolerance > 0.0);
        let top = read.faces.iter().find(|f| f.up).unwrap();
        let bottom = read.faces.iter().find(|f| !f.up).unwrap();
        assert!((top.level - 5.0).abs() < 1e-12 && bottom.level.abs() < 1e-12);
        assert!((top.regions.iter().map(area).sum::<f64>() - 200.0).abs() < 1e-9);
        assert!((bottom.regions.iter().map(area).sum::<f64>() - 200.0).abs() < 1e-9);
        let lifted = k.parallel_faces(&body, &Plane { origin: Vec3::new(0.0, 0.0, 5.0), ..Plane::XY }).unwrap();
        assert!(lifted.faces.iter().find(|f| f.up).unwrap().level.abs() < 1e-12);
    }

    /// The top face of a box, found on the plane through its top, is the index `Body`'s own face
    /// query gives for a point on it.
    #[test]
    fn planar_faces_on_gives_the_bodys_own_face_index() {
        let k = Solidcore;
        let body = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(20.0, 10.0, 5.0)).unwrap();
        let plane = Plane { origin: Vec3::new(0.0, 0.0, 5.0), ..Plane::XY };
        let faces = k.planar_faces_on(&body, &plane, 1e-6).unwrap();
        assert_eq!(faces.len(), 1);
        assert_eq!(body.face_at_point(Vec3::new(10.0, 5.0, 5.0)).unwrap(), Some(faces[0].face));
        assert!((faces[0].outward.z - 1.0).abs() < 1e-12);
        let section = k.plane_section_regions(&body, &Plane { origin: Vec3::new(0.0, 0.0, 2.0), ..Plane::XY }, 1e-6).unwrap();
        assert!((section.iter().map(area).sum::<f64>() - 200.0).abs() < 1e-9);
        assert_eq!(k.regions_overlap(&square(0.0, 0.0, 4.0), &square(2.0, 2.0, 4.0), 1e-9), Some(true));
    }
}
