//! Form Revolve: one profile of sketch curves or CAD edges, open or closed, turned about an
//! axis in its plane into an editable cage. The cage is cad-geom's (`solidcraft_kernel::cage_profile`);
//! here are the settings a design saves and the words of a refusal.
use super::pipe_network::{Chain, PathEdge};
use super::profile_cage::{self, MAX_CAGE_FACES};
use super::{Cage, Result, bad};
use serde::{Deserialize, Serialize};
use solidcraft_kernel::cage_profile::{self, Piece, Refused, TipCells, Turn};
use solidcraft_values::Vec3;
use std::collections::BTreeMap;

/// How the cells beside a pointed tip are laid out for a Form, which is finished to 0.01 mm
/// and whose body is checked to 0.000005 mm. Lengths in mm.
///
/// `lean`: half of the 0.01 mm to which a Form is finished.
///
/// `coarse_depth`: the cells of 32 segments around a full turn.
///
/// `fine_cell`: finishing a deeper grid with longer cells left its CAD faces 0.00001 to 0.0001
/// off their edges, and the check of the body refuses more than 0.000005; shorter cells leave
/// less. Measured on nine cones of 3 to 63 degrees half angle, a double cone and an ogive, each
/// two ways round and with 8, 16 and 32 segments along, finished at 0.01 mm: with the cells of
/// `lean` none of 330 was refused with 8 to 40 segments around the axis, 17 of 64 with 48 and
/// 15 of 42 with 64; with 0.01, 11 of 56 with 48; with 0.005, 2 of 44 with 48; with 0.0025,
/// none of 138 with 48 to 72, which with those 330 are 468.
///
/// `growth`: doubling keeps the quads beside the grid near enough to square for the CAD fit:
/// with rings that tripled, 12 of 54 of the same tips were refused with 32 segments around the
/// axis, and the cone of 3 degrees in 8 of 12 cases with 8 and 16.
const TIP_CELLS: TipCells = TipCells { lean: 0.005, coarse_depth: 4, fine_cell: 0.0025, growth: 2.0 };

/// How a profile is turned about its axis.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RevolveSettings {
    /// The angle in degrees, 0.001 to 360 either way. A positive angle turns the profile to the
    /// side of its sketch plane that the plane's normal points to, whichever way the axis
    /// points, as a solid Revolve does; a profile of CAD edges turns right-handed about the
    /// axis ([`TurnAxis`]). 360 closes on itself.
    pub angle: f64,
    /// Half of the angle to each side of the profile.
    pub symmetric: bool,
    /// Segments along the profile, 1 to 256, and at least 3 for a closed profile and for one that
    /// meets the axis at both ends. Closed ends raise an odd number by one.
    pub segments: usize,
    /// Segments around the axis, 1 to 256, and at least 3 for a full turn. A profile that meets
    /// the axis takes the next multiple of 8 for a full turn, and of two for each started quarter
    /// of a partial one. Each segment spans less than a half turn, so a profile off the axis
    /// takes at least 2 from a half turn up. The cage has at most [`MAX_CAGE_FACES`] faces.
    pub around: usize,
    /// The change of direction in degrees, 1 to 180, above which the profile has a sharp corner,
    /// and above which a profile that leaves the axis makes a pointed tip.
    pub corner_angle: f64,
    /// Close both ends of a partial turn of a closed profile.
    pub caps: bool,
}

impl Default for RevolveSettings {
    fn default() -> Self {
        Self { angle: 360.0, symmetric: false, segments: 16, around: 16, corner_angle: 30.0, caps: true }
    }
}

/// The axis a profile turns about, where the profile lies.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TurnAxis {
    /// A point of the axis.
    pub origin: Vec3,
    /// Its direction, of any length.
    pub direction: Vec3,
    /// The normal of the sketch plane the profile is drawn in, which a positive angle turns the
    /// profile toward. `None` for a profile of CAD edges, which a positive angle turns
    /// right-handed about `direction`.
    pub toward: Option<Vec3>,
}

impl RevolveSettings {
    fn turn(&self, origin: Vec3, direction: Vec3) -> Turn {
        Turn {
            origin,
            direction,
            angle: self.angle,
            symmetric: self.symmetric,
            segments: self.segments,
            around: self.around,
            corner_angle: self.corner_angle,
            caps: self.caps,
            faces: MAX_CAGE_FACES,
            tips: TIP_CELLS,
        }
    }

    /// Whether each setting is in its range. How many faces the cage has depends on the profile:
    /// the grids at a pole take fewer than the rings they replace, and a pointed tip and closed
    /// ends take more, so the cage's faces are counted when it is built. Whether each segment
    /// around the axis spans less than a half turn is seen then too: a profile on the axis raises
    /// their number.
    pub fn validate(&self) -> Result<()> {
        if self.turn(Vec3::ZERO, Vec3::Z).in_range() { Ok(()) } else { Err(refusal(Refused::Settings)) }
    }

    /// The cage of the profile that `chains` join from `edges`, a prepared source's edges and
    /// its chains, turned about `axis`. A chain that lies on the axis is the axis drawn beside
    /// the profile and is left out; one chain is left. `pieces` has the smooth pieces of an
    /// edge under its key; an edge without any is a polyline. The points of the edges lie on
    /// the profile's curves, and the chords between them at most `tolerance` from those.
    pub fn build(
        &self,
        edges: &[PathEdge],
        chains: &[Chain],
        pieces: &BTreeMap<String, Vec<Piece>>,
        tolerance: f64,
        axis: &TurnAxis,
    ) -> Result<Cage> {
        self.validate()?;
        let TurnAxis { origin, direction, toward } = *axis;
        // An edge lies on the axis by the profile's widest radius, as the profile's own points
        // do, and not by its own length: how many edges draw a line does not matter.
        let curves = chains.iter().flat_map(|chain| &chain.edges).filter_map(|&(edge, _)| edges.get(edge));
        let reach = curves.map(|edge| cage_profile::reach_from_axis(&edge.points, origin, direction)).fold(0.0, f64::max);
        let on_axis = |chain: &&Chain| {
            let lies = |&(edge, _): &(usize, bool)| edges.get(edge).is_some_and(|edge| cage_profile::on_axis(&edge.points, origin, direction, reach));
            !chain.edges.is_empty() && chain.edges.iter().all(lies)
        };
        let beside: Vec<&Chain> = chains.iter().filter(|chain| !on_axis(chain)).collect();
        let [chain] = beside.as_slice() else {
            return Err(match (chains.len(), beside.len()) {
                (1.., 0) => refusal(Refused::OnAxis),
                (_, runs) => bad(&format!("a Form Revolve profile is one chain of curves, and these curves make {runs} separate runs")),
            });
        };
        let paths = profile_cage::paths(edges, chain, pieces, tolerance)?;
        let built = cage_profile::revolved(&paths, toward, &self.turn(origin, direction)).map_err(refusal)?;
        profile_cage::cage(built)
    }
}

fn refusal(refused: Refused) -> super::SubdivisionError {
    match refused {
        Refused::Settings => bad("Form Revolve takes an angle of 0.001 to 360 degrees either way, 1 to 256 segments along the profile \
             (at least 3 for a closed one), 1 to 256 around the axis (at least 3 for a full turn) and a corner angle of 1 to 180 degrees"),
        Refused::Source => bad("the profile has too many points for Form Revolve, or a point that is not finite or lies beyond 100000 mm"),
        Refused::Gap => bad("the profile's curves do not join end to end"),
        Refused::NotFlat => bad("a closed Form Revolve profile encloses an area"),
        Refused::MeetsItself => bad("the profile crosses or touches itself: redraw it as one outline, or trim the curves where they cross"),
        Refused::Corners(parts) => bad(&format!(
            "the profile's sharp corners divide it into {parts} parts and each takes a segment: use at least {parts} segments, or a larger corner angle"
        )),
        Refused::Crowded => bad("two neighbouring points of the revolved profile fall together: use fewer segments"),
        Refused::Collapsed => bad("the points of the revolved profile fall in one line at this number of segments: use more segments"),
        Refused::Axis => bad("the axis needs a finite point and a direction"),
        Refused::OnAxis => bad("the profile lies on the axis"),
        Refused::OffPlane => bad("the profile must lie in one half-plane beside the axis: keep it on one side of the axis, in a plane through it"),
        Refused::NearAxis => bad("a profile end, or a closed profile, lies just off the axis: put it on the axis or move it clearly away from it"),
        Refused::Touches => bad("the profile may meet the axis only at its ends, or along one whole side of a closed profile"),
        Refused::CurveMeetsAxis => bad("the curve through the profile's points swings onto or across the axis: use more segments along the profile"),
        Refused::TwoPoles => bad("a profile that meets the axis at both ends needs at least 3 segments"),
        Refused::PoleCaps => bad("closed ends need a profile that stays off the axis: turn Close ends off, or make a full turn"),
        Refused::WideStep => bad("each segment around the axis must span less than a half turn: use more segments around the axis"),
        Refused::Settle => bad("the controls near the axis did not settle: change the segment counts"),
        Refused::Faces(faces) => bad(&format!(
            "this turn has {faces} cage faces and a Form Revolve takes at most {MAX_CAGE_FACES}: use fewer segments along the profile or around the axis"
        )),
        other => profile_cage::refusal(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_geom::Vec3Geom;

    /// An edge in the plane of X and Z through the points `[radius, height]`.
    fn edge(key: &str, points: &[[f64; 2]]) -> PathEdge {
        PathEdge { key: key.into(), points: points.iter().map(|&[r, z]| Vec3::new(r, 0.0, z)).collect() }
    }

    /// No edge has pieces: each is a polyline.
    fn polylines() -> BTreeMap<String, Vec<Piece>> {
        BTreeMap::new()
    }

    fn chain(edges: &[(usize, bool)], closed: bool) -> Chain {
        Chain { key: "profile".into(), edges: edges.to_vec(), nodes: [0, 0], closed }
    }

    /// The half circle of radius 10 about (0, 0, 10) from the origin up to (0, 0, 20) as 512 chords.
    fn half_circle() -> PathEdge {
        let point = |step: u32| {
            let (sin, cos) = solidcraft_math::det::sin_cos(std::f64::consts::PI * f64::from(step) / 512.0);
            [10.0 * sin, 10.0 - 10.0 * cos]
        };
        edge("arc", &(0..=512).map(point).collect::<Vec<_>>())
    }

    /// The Z axis through `origin` along `direction`, for a profile of edges.
    fn axis(origin: Vec3, direction: Vec3) -> TurnAxis {
        TurnAxis { origin, direction, toward: None }
    }

    fn about_z(settings: &RevolveSettings, edges: &[PathEdge], chains: &[Chain]) -> Result<Cage> {
        settings.build(edges, chains, &polylines(), 0.0, &axis(Vec3::ZERO, Vec3::Z))
    }

    fn message(result: Result<Cage>) -> String {
        result.unwrap_err().to_string()
    }

    #[test]
    fn a_half_circle_turns_into_a_sphere_and_the_axis_drawn_beside_it_is_left_out() {
        // The arc alone, and the arc with the axis drawn as a line of its own from 5 below to 5
        // above it: a second chain, all of it on the axis.
        let edges = [half_circle(), edge("axis", &[[0.0, -5.0], [0.0, 25.0]])];
        let arc = chain(&[(0, true)], false);
        let line = chain(&[(1, true)], false);
        let settings = RevolveSettings::default();
        let cage = about_z(&settings, &edges, std::slice::from_ref(&arc)).unwrap();
        // Sixteen rings of 13 controls between two grids of nine: 226 controls and 224 quads,
        // nothing sharp and nothing fixed.
        assert_eq!((cage.points.len(), cage.faces.len()), (16 * 13 + 2 * 9, 16 * 12 + 2 * 16));
        assert!(cage.edge_creases.is_empty() && cage.vertex_creases.is_empty());
        // The first control of the first ring has its point of the surface on the second
        // station, 22.5 degrees up the arc at (3.826834, 0, 0.761205); the control lies outside
        // the sphere, by less than a ring of 16 around the axis and one of 32 along the profile
        // add to a radius: 1.026034 x 1.006449 = 1.0327.
        let from_centre = cage.points[0].dist(Vec3::new(0.0, 0.0, 10.0));
        assert!((10.0..10.327).contains(&from_centre), "{from_centre}");
        assert!(cage.points[0].y.abs() < 1e-9 && (3.8..4.0).contains(&cage.points[0].x));
        // Both poles are controls of the cage, after the rings.
        assert!(cage.points[208].dist(Vec3::ZERO) < 0.3 && cage.points[217].dist(Vec3::new(0.0, 0.0, 20.0)) < 0.3);
        assert_eq!(about_z(&settings, &edges, &[line.clone(), arc.clone()]).unwrap(), cage);
        // The axis may run either way and start anywhere on its line.
        let other = settings.build(&edges, &[arc.clone(), line.clone()], &polylines(), 0.0, &axis(Vec3::new(0.0, 0.0, 7.0), Vec3::Z * 2.0)).unwrap();
        assert_eq!(other.faces, cage.faces);
        assert!(other.points.iter().zip(&cage.points).all(|(a, b)| a.dist(*b) < 1e-8));
        // The axis alone is no profile, and neither is nothing.
        assert!(message(about_z(&settings, &edges, std::slice::from_ref(&line))).contains("the profile lies on the axis"));
        assert!(message(about_z(&settings, &edges, &[])).contains("these curves make 0 separate runs"));
        // Two chains beside the axis are two profiles.
        let far = edge("far", &[[30.0, 0.0], [30.0, 5.0]]);
        let edges = [half_circle(), edge("axis", &[[0.0, -5.0], [0.0, 25.0]]), far];
        let second = chain(&[(2, true)], false);
        let refused = message(about_z(&settings, &edges, &[arc.clone(), line, second]));
        assert!(refused.contains("one chain of curves") && refused.contains("2 separate runs"), "{refused}");
        let lost = chain(&[(0, true), (9, true)], false);
        assert!(message(about_z(&settings, &edges, &[lost])).contains("lost a source curve"));
    }

    #[test]
    fn fixed_poles_and_the_corners_of_a_sheet_are_fully_sharp_controls() {
        // A cone: from the foot (0, 0) along the base to (10, 0) and up the slant to the tip
        // (0, 20). Its tip is pointed and stays where it is; its base is a sharp circle.
        let cone = [edge("cone", &[[0.0, 0.0], [10.0, 0.0], [0.0, 20.0]])];
        let whole = chain(&[(0, true)], false);
        let cage = about_z(&RevolveSettings::default(), &cone, std::slice::from_ref(&whole)).unwrap();
        // 23 stations with the six added beside the tip, 19 of them between the rims: 16 rings
        // of 19 and two grids of nine, the tip the first control of the second grid.
        assert_eq!(cage.points.len(), 16 * 19 + 2 * 9);
        assert_eq!(cage.vertex_creases, [crate::VertexCrease { vertex: 16 * 19 + 9, sharpness: 10.0 }]);
        assert!(cage.points[16 * 19 + 9].dist(Vec3::new(0.0, 0.0, 20.0)) < 1e-9);
        assert_eq!(cage.edge_creases.len(), 16);
        assert!(cage.edge_creases.iter().all(|crease| crease.sharpness == 10.0));
        // A line at radius 10 turned half way round in four steps: five rings of three, and the
        // four corners of the sheet are fixed.
        let line = [edge("line", &[[10.0, 0.0], [10.0, 20.0]])];
        let half = RevolveSettings { angle: 180.0, segments: 2, around: 4, ..Default::default() };
        let cage = about_z(&half, &line, &[whole]).unwrap();
        assert_eq!((cage.points.len(), cage.faces.len()), (15, 8));
        let mut fixed: Vec<usize> = cage.vertex_creases.iter().map(|crease| crease.vertex).collect();
        fixed.sort_unstable();
        assert_eq!(fixed, [0, 2, 12, 14]);
        assert!(cage.vertex_creases.iter().all(|crease| crease.sharpness == 10.0));
        assert!(cage.edge_creases.is_empty());
    }

    #[test]
    fn a_part_of_a_turn_starts_at_the_profile_or_half_before_it_and_closes_its_ends_on_request() {
        // A line at radius 10 turned half way round, right-handed about Z: from where it lies,
        // at (10, 0), to (-10, 0). Symmetric, it starts a quarter before the profile, at
        // (0, -10), and ends a quarter after it, at (0, 10). The corners of the sheet are its
        // first controls of the first and the last of the five rings of three.
        let line = [edge("line", &[[10.0, 0.0], [10.0, 20.0]])];
        let whole = chain(&[(0, true)], false);
        let half = RevolveSettings { angle: 180.0, segments: 2, around: 4, ..Default::default() };
        let cage = about_z(&half, &line, std::slice::from_ref(&whole)).unwrap();
        assert!(cage.points[0].dist(Vec3::new(10.0, 0.0, 0.0)) < 1e-9 && cage.points[12].dist(Vec3::new(-10.0, 0.0, 0.0)) < 1e-9);
        let cage = about_z(&RevolveSettings { symmetric: true, ..half }, &line, &[whole]).unwrap();
        assert!(cage.points[0].dist(Vec3::new(0.0, -10.0, 0.0)) < 1e-9 && cage.points[12].dist(Vec3::new(0.0, 10.0, 0.0)) < 1e-9);
        // A rectangle of 10 by 20 beside the axis in twelve segments, 2 and 4 to its sides, a
        // quarter of the way round in four steps: five rings of twelve. Each closed end is a
        // grid of 2 by 4 quads with three controls inside; without them the turn is a sheet.
        let ring = [edge("ring", &[[10.0, 0.0], [20.0, 0.0], [20.0, 20.0], [10.0, 20.0], [10.0, 0.0]])];
        let around = chain(&[(0, true)], true);
        let quarter = RevolveSettings { angle: 90.0, segments: 12, around: 4, ..Default::default() };
        let closed = about_z(&quarter, &ring, std::slice::from_ref(&around)).unwrap();
        assert_eq!((closed.points.len(), closed.faces.len()), (5 * 12 + 2 * 3, 4 * 12 + 2 * 8));
        let open = about_z(&RevolveSettings { caps: false, ..quarter }, &ring, &[around]).unwrap();
        assert_eq!((open.points.len(), open.faces.len()), (5 * 12, 4 * 12));
    }

    #[test]
    fn a_sketch_profile_turns_toward_the_normal_of_its_plane_whichever_way_the_axis_points() {
        // The line at radius 10 on +X, a quarter of the way round in four steps: where the last
        // of the five rings of three lies, seen along the axis. Its sketch plane is that of X
        // and Z, with +Y or -Y for its normal.
        let line = [edge("line", &[[10.0, 0.0], [10.0, 20.0]])];
        let whole = chain(&[(0, true)], false);
        let quarter = |angle: f64| RevolveSettings { angle, segments: 2, around: 4, ..Default::default() };
        let ends_at = |direction: Vec3, toward: Option<Vec3>, angle: f64| {
            let axis = TurnAxis { origin: Vec3::ZERO, direction, toward };
            let cage = quarter(angle).build(&line, std::slice::from_ref(&whole), &polylines(), 0.0, &axis).unwrap();
            Vec3::new(cage.points[12].x, cage.points[12].y, 0.0)
        };
        let (left, right) = (Vec3::new(0.0, 10.0, 0.0), Vec3::new(0.0, -10.0, 0.0));
        for direction in [Vec3::Z, -Vec3::Z] {
            assert!(ends_at(direction, Some(Vec3::Y), 90.0).dist(left) < 1e-9);
            assert!(ends_at(direction, Some(-Vec3::Y), 90.0).dist(right) < 1e-9);
            assert!(ends_at(direction, Some(Vec3::Y), -90.0).dist(right) < 1e-9);
        }
        // Edges have no such normal: they turn right-handed about the axis as it points.
        assert!(ends_at(Vec3::Z, None, 90.0).dist(left) < 1e-9);
        assert!(ends_at(-Vec3::Z, None, 90.0).dist(right) < 1e-9);
    }

    /// The point at radius `r` and height `z`, `degrees` round the Z axis from +X toward +Y.
    fn at(r: f64, z: f64, degrees: f64) -> Vec3 {
        let (sin, cos) = solidcraft_math::det::sin_cos(degrees.to_radians());
        Vec3::new(r * cos, r * sin, z)
    }

    /// Asserts that the Form's surface has its point of vertex `index` at `expected`.
    fn passes(limit: &[Vec3], index: usize, expected: Vec3, within: f64) {
        assert!(limit[index].dist(expected) < within, "vertex {index}: {:?}, expected {expected:?}", limit[index]);
    }

    #[test]
    fn the_surface_a_form_evaluates_passes_through_the_stations_of_a_revolved_profile() {
        // The cage is solved in cad-geom with its own rule for how each vertex is weighed. The
        // points here are the Form's (`Cage::limit_vertices`): they lie on the stations, which
        // are worked out by hand below.
        let whole = chain(&[(0, true)], false);
        // How far out of a pole's grid of 2 by 2 its inner node lies: sqrt(1/4 + 1/4 - 1/16).
        let inner = 0.4375_f64.sqrt();

        // The ball: sixteen rings of the stations 2 to 14 of the half circle, 11.25 degrees
        // apart, then at each pole the pole, and every 45 degrees a node on a spoke, half way
        // to the rim, or one inside a quarter.
        let ball = about_z(&RevolveSettings::default(), &[half_circle()], std::slice::from_ref(&whole)).unwrap();
        let limit = ball.limit_vertices().unwrap();
        assert_eq!(limit.len(), 16 * 13 + 2 * 9);
        let on_arc = |degrees: f64, turned: f64| {
            let (sin, cos) = solidcraft_math::det::sin_cos(degrees.to_radians());
            at(10.0 * sin, 10.0 - 10.0 * cos, turned)
        };
        for ring in 0..16 {
            for column in 0..13 {
                passes(&limit, ring * 13 + column, on_arc(11.25 * (column + 2) as f64, 22.5 * ring as f64), 1e-9);
            }
        }
        for (pole, from_pole) in [(208, 1.0), (217, -1.0)] {
            let up = |degrees: f64| if from_pole > 0.0 { degrees } else { 180.0 - degrees };
            passes(&limit, pole, on_arc(up(0.0), 0.0), 1e-9);
            for step in 0..8 {
                // A spoke's node is a point of the 512 chords; one inside lies on a chord, up
                // to 10 (1 - cos(180 / 1024 degrees)) = 0.00005 inside the circle.
                let (out, within) = if step % 2 == 0 { (11.25, 1e-9) } else { (22.5 * inner, 1e-4) };
                passes(&limit, pole + 1 + step, on_arc(up(out), 45.0 * step as f64), within);
            }
        }

        // The cone of the test above: 5 segments of 2 along its base and 11 up its slant of
        // sqrt 500, each g = 2.032789 long. Beside the tip come the stations at 1, 2, 4, 8, 16
        // and 32 times c = g / 64 = 0.031762 from it. The rings run from the base at radius 4
        // to the station 2 c from the tip: the base at 4, 6, 8 and its corner at 10, ten
        // stations up the slant, and those at 32 c down to 2 c.
        let cone = [edge("cone", &[[0.0, 0.0], [10.0, 0.0], [0.0, 20.0]])];
        let limit = about_z(&RevolveSettings::default(), &cone, std::slice::from_ref(&whole)).unwrap().limit_vertices().unwrap();
        assert_eq!(limit.len(), 16 * 19 + 2 * 9);
        let slant = 500.0_f64.sqrt();
        let (g, root) = (slant / 11.0, 5.0_f64.sqrt());
        let c = g / 64.0;
        // The point of the slant `d` from the tip: (1, -2) / sqrt 5 leads down it.
        let from_tip = |d: f64, turned: f64| at(d / root, 20.0 - 2.0 * d / root, turned);
        let station = |column: usize, turned: f64| match column {
            0..=3 => at(4.0 + 2.0 * column as f64, 0.0, turned),
            4..=13 => from_tip(slant - g * (column - 3) as f64, turned),
            _ => from_tip(c * f64::from(1 << (19 - column)), turned),
        };
        for ring in 0..16 {
            for column in 0..19 {
                passes(&limit, ring * 19 + column, station(column, 22.5 * ring as f64), 1e-9);
            }
        }
        // The foot on the axis and the nodes round it at radius 2 and 4 sqrt(7/16); the tip
        // and the nodes round it c and 2 c sqrt(7/16) down the slant.
        passes(&limit, 304, Vec3::ZERO, 1e-9);
        passes(&limit, 313, Vec3::new(0.0, 0.0, 20.0), 1e-9);
        for step in 0..8 {
            let out = if step % 2 == 0 { 0.5 } else { inner };
            passes(&limit, 305 + step, at(4.0 * out, 0.0, 45.0 * step as f64), 1e-9);
            passes(&limit, 314 + step, from_tip(2.0 * c * out, 45.0 * step as f64), 1e-9);
        }

        // A quarter turn of the slant alone, from (10, 0) up to the tip, in 4 segments of
        // g = sqrt 500 / 4 and 4 steps: a sheet whose pole stays. Beside the tip come the
        // stations at 1, 2, 4 ... 64 times c = g / 128; five rings of the four stations of
        // the slant and those at 64 c down to 2 c, then the tip, a node c down each end of the
        // sheet and one inside.
        let side = [edge("side", &[[10.0, 0.0], [0.0, 20.0]])];
        let quarter = RevolveSettings { angle: 90.0, segments: 4, around: 4, ..Default::default() };
        let limit = about_z(&quarter, &side, &[whole]).unwrap().limit_vertices().unwrap();
        assert_eq!(limit.len(), 5 * 10 + 4);
        let g = slant / 4.0;
        let c = g / 128.0;
        let station = |column: usize, turned: f64| match column {
            0..=3 => from_tip(slant - g * column as f64, turned),
            _ => from_tip(c * f64::from(1 << (10 - column)), turned),
        };
        for ring in 0..5 {
            for column in 0..10 {
                passes(&limit, ring * 10 + column, station(column, 22.5 * ring as f64), 1e-9);
            }
        }
        passes(&limit, 50, Vec3::new(0.0, 0.0, 20.0), 1e-9);
        passes(&limit, 51, from_tip(c, 0.0), 1e-9);
        passes(&limit, 52, from_tip(2.0 * c * inner, 45.0), 1e-9);
        passes(&limit, 53, from_tip(c, 90.0), 1e-9);
    }

    #[test]
    fn refusals_name_what_the_profile_the_axis_or_the_settings_lack() {
        let line = [edge("line", &[[10.0, 0.0], [10.0, 20.0]])];
        let whole = chain(&[(0, true)], false);
        let settings = RevolveSettings::default();
        let refused = |settings: &RevolveSettings, edges: &[PathEdge]| message(about_z(settings, edges, std::slice::from_ref(&whole)));
        assert!(settings.validate().is_ok());
        for wrong in [
            RevolveSettings { angle: 0.0, ..Default::default() },
            RevolveSettings { angle: 361.0, ..Default::default() },
            RevolveSettings { segments: 0, ..Default::default() },
            RevolveSettings { around: 257, ..Default::default() },
            RevolveSettings { around: 2, ..Default::default() },
            RevolveSettings { corner_angle: 181.0, ..Default::default() },
        ] {
            let said = message(wrong.validate().map(|()| Cage::default()));
            assert!(said.contains("0.001 to 360 degrees either way") && said.contains("1 to 256 segments along the profile"), "{said}");
            assert!(said.contains("1 to 256 around the axis (at least 3 for a full turn)") && said.contains("1 to 180 degrees"), "{said}");
            assert_eq!(refused(&wrong, &line), said);
        }
        assert!(RevolveSettings { angle: -360.0, ..Default::default() }.validate().is_ok());
        assert!(RevolveSettings { angle: 180.0, around: 1, segments: 1, ..Default::default() }.validate().is_ok());
        // The axis: no direction.
        let no_axis = message(settings.build(&line, std::slice::from_ref(&whole), &polylines(), 0.0, &axis(Vec3::ZERO, Vec3::ZERO)));
        assert!(no_axis.contains("the axis needs a finite point and a direction"), "{no_axis}");
        // The profile: across the axis, just off it, touching it between its ends.
        let across = [edge("across", &[[-5.0, 0.0], [10.0, 20.0]])];
        assert!(refused(&settings, &across).contains("one half-plane beside the axis"));
        let hair = [edge("hair", &[[0.005, 5.0], [10.0, 0.0]])];
        assert!(refused(&settings, &hair).contains("lies just off the axis"));
        let dips = [edge("dips", &[[10.0, 0.0], [0.0, 5.0], [10.0, 10.0]])];
        assert!(refused(&settings, &dips).contains("only at its ends, or along one whole side"));
        // Two poles and two segments; a corner and one segment.
        let arc = [half_circle()];
        let two = RevolveSettings { segments: 2, ..Default::default() };
        assert!(refused(&two, &arc).contains("meets the axis at both ends needs at least 3 segments"));
        // One segment around the axis for a half turn: the line's two rings would lie across the
        // axis from each other. The half circle meets the axis and takes four segments by itself.
        let wide = RevolveSettings { angle: 180.0, around: 1, ..Default::default() };
        assert!(wide.validate().is_ok());
        let said = refused(&wide, &line);
        assert!(
            said.contains("each segment around the axis must span less than a half turn") && said.contains("use more segments around the axis"),
            "{said}"
        );
        // Five rings of the 15 stations between the rims, a cell from each pole, and a quad to each of two quarters at each pole.
        assert_eq!(about_z(&wide, &arc, std::slice::from_ref(&whole)).unwrap().faces.len(), 4 * 14 + 2 * 2);
        let bent = [edge("bent", &[[10.0, 0.0], [20.0, 0.0], [20.0, 10.0]])];
        let one = RevolveSettings { segments: 1, ..Default::default() };
        let said = refused(&one, &bent);
        assert!(said.contains("divide it into 2 parts") && said.contains("at least 2 segments"), "{said}");
        // An open profile that crosses itself, at (15, 5), and rings that fall together: a
        // thousandth of a degree in 256 steps at radius 1 is 0.00000007 from ring to ring.
        let crossed = [edge("crossed", &[[10.0, 0.0], [20.0, 10.0], [10.0, 10.0], [20.0, 0.0]])];
        assert!(refused(&settings, &crossed).contains("crosses or touches itself"));
        let sliver = RevolveSettings { angle: 0.001, around: 256, segments: 4, ..Default::default() };
        let near = [edge("near", &[[1.0, 0.0], [1.0, 5.0]])];
        assert!(refused(&sliver, &near).contains("of the revolved profile fall together"));
        // A closed profile: out and back along one line, crossing itself, with a side on the axis
        // and closed ends on a partial turn, with a sharp corner that turns inward.
        let closed = chain(&[(0, true)], true);
        let close = |settings: &RevolveSettings, edges: &[PathEdge]| message(about_z(settings, edges, std::slice::from_ref(&closed)));
        let flat = [edge("flat", &[[10.0, 0.0], [10.0, 20.0], [10.0, 0.0]])];
        assert!(close(&settings, &flat).contains("a closed Form Revolve profile encloses an area"));
        let bow = [edge("bow", &[[10.0, 0.0], [20.0, 0.0], [10.0, 10.0], [20.0, 10.0], [10.0, 0.0]])];
        assert!(close(&settings, &bow).contains("crosses or touches itself"));
        let quarter = RevolveSettings { angle: 90.0, ..Default::default() };
        let disc = [edge("disc", &[[0.0, 0.0], [10.0, 0.0], [10.0, 20.0], [0.0, 20.0], [0.0, 0.0]])];
        assert!(close(&quarter, &disc).contains("closed ends need a profile that stays off the axis"));
        let l_shape = [edge("l", &[[10.0, 0.0], [50.0, 0.0], [50.0, 10.0], [20.0, 10.0], [20.0, 30.0], [10.0, 30.0], [10.0, 0.0]])];
        assert!(close(&quarter, &l_shape).contains("corner that turns inward"));
        // Stations closer together than two points may be; a point beyond reach.
        let short = [edge("short", &[[10.0, 0.0], [10.0, 1e-6]])];
        assert!(refused(&settings, &short).contains("of the revolved profile fall together"));
        let far = [edge("far", &[[10.0, 0.0], [1e6, 0.0]])];
        assert!(refused(&settings, &far).contains("too many points for Form Revolve"));
    }

    #[test]
    fn a_turn_takes_a_cage_of_at_most_1875_faces() {
        assert_eq!(MAX_CAGE_FACES, 1875);
        let line = [edge("line", &[[10.0, 0.0], [10.0, 20.0]])];
        let whole = chain(&[(0, true)], false);
        // A sleeve of 15 by 125 is 1875 faces, and of 15 by 126 is 1890.
        let sleeve = |segments, around| RevolveSettings { segments, around, ..Default::default() };
        assert_eq!(about_z(&sleeve(15, 125), &line, std::slice::from_ref(&whole)).unwrap().faces.len(), 1875);
        let refused = message(about_z(&sleeve(15, 126), &line, std::slice::from_ref(&whole)));
        assert!(refused.contains("this turn has 1890 cage faces"), "{refused}");
        assert!(
            refused.contains("a Form Revolve takes at most 1875") && refused.contains("fewer segments along the profile or around the axis"),
            "{refused}"
        );
        // A cone of 14 by 125: the profile meets the axis, so 125 around is raised to 128, and the
        // pointed tip takes more stations: more faces than the 1750 asked for.
        let cone = [edge("cone", &[[0.0, 0.0], [10.0, 0.0], [0.0, 20.0]])];
        let refused = message(about_z(&sleeve(14, 125), &cone, std::slice::from_ref(&whole)));
        assert!(refused.contains("this turn has") && refused.contains("at most 1875"), "{refused}");
        // A ball of 32 by 64 has fewer faces than the 2048 asked for: the rings stop 8 stations
        // short of each pole, 16 segments of 64 rings make 1024 quads, and each pole takes a
        // grid of four quarters of 8 by 8, 256 quads: 1536 in all.
        assert_eq!(about_z(&sleeve(32, 64), &[half_circle()], &[whole]).unwrap().faces.len(), 1536);
    }

    #[test]
    fn a_profile_close_beside_the_axis_is_kept_however_many_edges_draw_it() {
        // A line at radius 0.005 from height 0 to 10000, as one edge and as four in a row, with
        // the axis drawn beside it from 5 below to 5 above: the line is the profile both ways,
        // and the axis is left out. A curve lies on the axis within a millionth of the profile's
        // widest radius, or 0.0000001 when that is less, as here; the line lies 50000 times as
        // far from it.
        let settings = RevolveSettings::default();
        let line = |from: f64, to: f64| edge("line", &[[0.005, from], [0.005, to]]);
        let drawn = edge("axis", &[[0.0, -5.0], [0.0, 10005.0]]);
        let whole = [line(0.0, 10000.0), drawn.clone()];
        let split = [line(0.0, 2500.0), line(2500.0, 5000.0), line(5000.0, 7500.0), line(7500.0, 10000.0), drawn];
        let axis_line = chain(&[(1, true)], false);
        let one = about_z(&settings, &whole, &[chain(&[(0, true)], false), axis_line]).unwrap();
        let four = about_z(&settings, &split, &[chain(&[(0, true), (1, true), (2, true), (3, true)], false), chain(&[(4, true)], false)]).unwrap();
        // Sixteen rings of the 17 stations of a sheet that goes once round.
        assert_eq!((one.points.len(), one.faces.len()), (16 * 17, 16 * 16));
        assert_eq!(four.faces, one.faces);
        assert!(four.points.iter().zip(&one.points).all(|(a, b)| a.dist(*b) < 1e-9));
        // Beside the half circle of radius 10 the axis may be drawn up to 0.00001 off: at
        // 0.000005 it is left out, and at 0.00002 it is a second run beside the axis.
        let beside = |off: f64| [half_circle(), edge("axis", &[[off, -5.0], [off, 25.0]])];
        let arc_and_axis = [chain(&[(0, true)], false), chain(&[(1, true)], false)];
        assert!(about_z(&settings, &beside(5e-6), &arc_and_axis).is_ok());
        assert!(message(about_z(&settings, &beside(2e-5), &arc_and_axis)).contains("2 separate runs"));
    }

    #[test]
    fn settings_save_every_value_and_read_missing_ones_as_the_defaults() {
        let settings = RevolveSettings { angle: -90.0, symmetric: true, segments: 8, around: 12, corner_angle: 45.0, caps: false };
        let saved = serde_json::to_value(&settings).unwrap();
        assert_eq!(saved, serde_json::json!({"angle": -90.0, "symmetric": true, "segments": 8, "around": 12, "corner_angle": 45.0, "caps": false}));
        assert_eq!(serde_json::from_value::<RevolveSettings>(saved).unwrap(), settings);
        let defaults: RevolveSettings = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(defaults, RevolveSettings { angle: 360.0, symmetric: false, segments: 16, around: 16, corner_angle: 30.0, caps: true });
        assert!(serde_json::from_value::<RevolveSettings>(serde_json::json!({"circular": true})).is_err());
    }
}
