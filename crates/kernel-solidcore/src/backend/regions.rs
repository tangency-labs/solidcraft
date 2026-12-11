//! solidcore's planar region operations ([`Regions`]): the region boolean of
//! [`crate::planar_regions_boolean`], the loop offset of [`crate::offset_loop`] and the point
//! classification of [`crate::region_place`].

use solidcore_ops::prism;
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
use solidcraft_kernel_api::{BoolOp, PlanarFaceOn, PlaneDirection, RegionPlace, Regions};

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

    fn plane_section_regions(&self, body: &Body, plane: &Plane, tolerance: f64) -> Result<Vec<Region2>> {
        crate::plane_section_regions(body, plane, tolerance)
    }

    fn cylinder_wall(&self, body: &Body, face: usize) -> Result<solidcore_record::cell_grid_wall::CylinderWall> {
        crate::cylinder_wall(body, face)
    }

    fn wall_closing_steps(&self, v1: [f64; 2], v2: [f64; 2], circumference: f64) -> Result<Option<[i64; 2]>> {
        crate::wall_closing_steps(v1, v2, circumference)
    }

    fn unroll_wall_point(&self, wall: &solidcore_record::cell_grid_wall::CylinderWall, p: [f64; 3]) -> Result<[f64; 2]> {
        crate::unroll_wall_point(wall, p)
    }

    fn wall_takes_depth(
        &self,
        wall: &solidcore_record::cell_grid_wall::CylinderWall,
        depth: solidcore_record::cell_grid_wall::WallDepth,
    ) -> Result<()> {
        crate::wall_takes_depth(wall, depth)
    }

    fn wall_sectors(
        &self,
        wall: &solidcore_record::cell_grid_wall::CylinderWall,
        depth: solidcore_record::cell_grid_wall::WallDepth,
        size: f64,
        cells: &[solidcore_record::cell_grid_wall::WallCell],
    ) -> Result<solidcore_record::cell_grid_wall::WallCellPlan> {
        crate::wall_sectors(wall, depth, size, cells)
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

    /// A rod of radius 5, 10 long: one face is its whole-turn outside wall with no facing wall,
    /// the caps are refused in words, and a face past the faces is refused. A quarter turn round
    /// the wall, 3 up, unrolls to (5 pi / 2, 3). A whole 2 mm cell cut 1 deep is one sector of
    /// one master: section radii 5 - 1 and 5 + 1 (the overlap is 0.2 * 5), sweep 2 / 5; cut
    /// through, the rod has no bore to reach.
    #[test]
    fn a_rods_wall_is_read_unrolled_and_cut_into_sectors() {
        use solidcore_record::cell_grid_wall::{WallCell, WallDepth};
        use solidcraft_kernel_api::KernelError;
        let k = Solidcore;
        let rod = crate::build::cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 5.0, 10.0).unwrap();
        let faces = rod.record().faces.len();
        let mut walls = Vec::new();
        for face in 0..faces {
            match k.cylinder_wall(&rod, face) {
                Ok(w) => walls.push(w),
                Err(KernelError::Invalid(words)) => assert!(!words.is_empty()),
                Err(e) => panic!("face {face}: {e:?}"),
            }
        }
        let [wall] = walls.as_slice() else { panic!("{} walls", walls.len()) };
        assert!((wall.radius - 5.0).abs() < 1e-9 && wall.convex);
        assert!(((wall.z_hi - wall.z_lo).abs() - 10.0).abs() < 1e-9);
        assert_eq!(wall.facing_radius, None);
        assert!(k.cylinder_wall(&rod, faces).is_err());

        let p = [0, 1, 2].map(|n| wall.axis_point[n] + 5.0 * wall.tangent[n] + 3.0 * wall.axis[n]);
        let [x, y] = k.unroll_wall_point(wall, p).unwrap();
        assert!((x - 2.5 * std::f64::consts::PI).abs() < 1e-9 && (y - 3.0).abs() < 1e-9, "{x} {y}");
        assert_eq!(k.unroll_wall_point(wall, wall.axis_point), Err(KernelError::Invalid("the point is on the wall's axis".into())));

        // 18 steps of 6.2 go round a wall 111.6 round; parallel steps are refused in words
        assert_eq!(k.wall_closing_steps([6.2, 0.0], [0.0, 6.2], 18.0 * 6.2), Ok(Some([18, 0])));
        assert_eq!(k.wall_closing_steps([6.2, 0.0], [0.0, 6.2], 100.0), Ok(None));
        assert_eq!(k.wall_closing_steps([1.0, 2.0], [2.0, 4.0], 10.0), Err(KernelError::Invalid("the lattice's steps are parallel".into())));

        let (x0, z0, s) = (1.0, (wall.z_lo + wall.z_hi) / 2.0 - 1.0, 2.0);
        let c = [[x0, z0], [x0 + s, z0], [x0 + s, z0 + s], [x0, z0 + s]];
        let cell = WallCell {
            i: 0,
            j: 0,
            whole: true,
            center: [x0 + s / 2.0, z0 + s / 2.0],
            lines: (0..4).map(|n| [c[n], c[(n + 1) % 4]]).collect(),
            area: s * s,
        };
        let plan = k.wall_sectors(wall, WallDepth::Blind(1.0), s, std::slice::from_ref(&cell)).unwrap();
        assert_eq!((plan.masters.len(), plan.sectors.len()), (1, 1));
        let m = &plan.masters[0];
        assert!((m.section_lo[0] - 4.0).abs() < 1e-12 && (m.section_hi[0] - 6.0).abs() < 1e-12);
        assert_eq!((m.section_hi[1] - m.section_lo[1], m.sweep), (2.0, 2.0 / 5.0));
        assert_eq!(
            k.wall_sectors(wall, WallDepth::Through, s, &[cell]),
            Err(KernelError::Invalid("the body has no bore under this wall; give a `depth`".into()))
        );
    }
}
