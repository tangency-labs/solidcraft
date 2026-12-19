//! Form Revolve: one profile of sketch curves or CAD edges, open or closed, turned about an
//! axis in its plane into an editable cage. The cage is cad-geom's (`cad_geom::cage_profile`);
//! here are the settings a design saves and the words of a refusal.
use super::pipe_network::{Chain, PathEdge};
use super::profile_cage::{self, MAX_CAGE_FACES};
use super::{Cage, Result, bad};
use cad_geom::cage_profile::{self, Piece, Refused, Turn};
use cad_values::Vec3;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// How a profile is turned about its axis.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RevolveSettings {
    /// The angle in degrees, 0.001 to 360 either way. A positive angle turns right-handed about
    /// the axis; 360 closes on itself.
    pub angle: f64,
    /// Half of the angle to each side of the profile.
    pub symmetric: bool,
    /// Segments along the profile, 1 to 256, and at least 3 for a closed profile and for one that
    /// meets the axis at both ends. Closed ends raise an odd number by one.
    pub segments: usize,
    /// Segments around the axis, 1 to 256, and at least 3 for a full turn. A profile that meets
    /// the axis takes the next multiple of 8 for a full turn, and of two for each quarter of a
    /// partial one. The cage has at most [`MAX_CAGE_FACES`] faces.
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
        }
    }

    /// Whether the turn goes once round and closes on itself.
    pub fn full(&self) -> bool {
        self.turn(Vec3::ZERO, Vec3::Z).full()
    }

    pub fn validate(&self) -> Result<()> {
        if !self.turn(Vec3::ZERO, Vec3::Z).in_range() {
            return Err(refusal(Refused::Settings));
        }
        let sides = self.segments.saturating_mul(self.around);
        if sides > MAX_CAGE_FACES { Err(too_many("the turn of this profile has", sides)) } else { Ok(()) }
    }

    /// The cage of the profile that `chains` join from `edges`, a prepared source's edges and
    /// its chains, turned about the axis through `origin` along `direction`. A chain that lies
    /// on the axis is the axis drawn beside the profile and is left out; one chain is left.
    /// `pieces` has the smooth pieces of an edge under its key; an edge without any is a
    /// polyline. The points of the edges lie on the profile's curves, and the chords between
    /// them at most `tolerance` from those.
    pub fn build(
        &self,
        edges: &[PathEdge],
        chains: &[Chain],
        pieces: &BTreeMap<String, Vec<Piece>>,
        tolerance: f64,
        origin: Vec3,
        direction: Vec3,
    ) -> Result<Cage> {
        self.validate()?;
        let on_axis = |chain: &&Chain| {
            let lies = |&(edge, _): &(usize, bool)| edges.get(edge).is_some_and(|edge| cage_profile::on_axis(&edge.points, origin, direction));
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
        let built = cage_profile::revolved(&paths, &self.turn(origin, direction)).map_err(refusal)?;
        if built.cage.faces.len() > MAX_CAGE_FACES {
            return Err(too_many("this turn has", built.cage.faces.len()));
        }
        profile_cage::cage(built.cage)
    }
}

fn too_many(what: &str, faces: usize) -> super::SubdivisionError {
    bad(&format!(
        "{what} {faces} cage faces and a Form Revolve takes at most {MAX_CAGE_FACES}: use fewer segments along the profile or around the axis"
    ))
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
        Refused::TwoPoles => bad("a profile that meets the axis at both ends needs at least 3 segments"),
        Refused::PoleCaps => bad("closed ends need a profile that stays off the axis: turn Close ends off, or make a full turn"),
        Refused::Settle => bad("the controls near the axis did not settle: change the segment counts"),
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
            let (sin, cos) = cad_geom::det::sin_cos(std::f64::consts::PI * f64::from(step) / 512.0);
            [10.0 * sin, 10.0 - 10.0 * cos]
        };
        edge("arc", &(0..=512).map(point).collect::<Vec<_>>())
    }

    fn about_z(settings: &RevolveSettings, edges: &[PathEdge], chains: &[Chain]) -> Result<Cage> {
        settings.build(edges, chains, &polylines(), 0.0, Vec3::ZERO, Vec3::Z)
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
        let other = settings.build(&edges, &[arc.clone(), line.clone()], &polylines(), 0.0, Vec3::new(0.0, 0.0, 7.0), Vec3::Z * 2.0).unwrap();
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
        let no_axis = message(settings.build(&line, std::slice::from_ref(&whole), &polylines(), 0.0, Vec3::ZERO, Vec3::ZERO));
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
        let bent = [edge("bent", &[[10.0, 0.0], [20.0, 0.0], [20.0, 10.0]])];
        let one = RevolveSettings { segments: 1, ..Default::default() };
        let said = refused(&one, &bent);
        assert!(said.contains("divide it into 2 parts") && said.contains("at least 2 segments"), "{said}");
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
        assert!(sleeve(15, 125).validate().is_ok());
        assert_eq!(about_z(&sleeve(15, 125), &line, std::slice::from_ref(&whole)).unwrap().faces.len(), 1875);
        let refused = message(sleeve(15, 126).validate().map(|()| Cage::default()));
        assert!(refused.contains("the turn of this profile has 1890 cage faces"), "{refused}");
        assert!(
            refused.contains("a Form Revolve takes at most 1875") && refused.contains("fewer segments along the profile or around the axis"),
            "{refused}"
        );
        assert_eq!(message(about_z(&sleeve(15, 126), &line, std::slice::from_ref(&whole))), refused);
        // A cone of 14 by 125: the profile meets the axis, so 125 around is raised to 128, and the
        // pointed tip takes more stations: more faces than the 1750 asked for.
        let cone = [edge("cone", &[[0.0, 0.0], [10.0, 0.0], [0.0, 20.0]])];
        assert!(sleeve(14, 125).validate().is_ok());
        let refused = message(about_z(&sleeve(14, 125), &cone, &[whole]));
        assert!(refused.contains("this turn has") && refused.contains("at most 1875"), "{refused}");
    }

    #[test]
    fn settings_save_every_value_and_read_missing_ones_as_the_defaults() {
        let settings = RevolveSettings { angle: -90.0, symmetric: true, segments: 8, around: 12, corner_angle: 45.0, caps: false };
        let saved = serde_json::to_value(&settings).unwrap();
        assert_eq!(saved, serde_json::json!({"angle": -90.0, "symmetric": true, "segments": 8, "around": 12, "corner_angle": 45.0, "caps": false}));
        assert_eq!(serde_json::from_value::<RevolveSettings>(saved).unwrap(), settings);
        let defaults: RevolveSettings = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(defaults, RevolveSettings { angle: 360.0, symmetric: false, segments: 16, around: 16, corner_angle: 30.0, caps: true });
        assert!(defaults.full() && !settings.full());
        assert!(serde_json::from_value::<RevolveSettings>(serde_json::json!({"circular": true})).is_err());
    }
}
