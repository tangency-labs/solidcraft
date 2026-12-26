//! Form Sweep: one profile of sketch curves or CAD edges, open or closed, carried along a path of
//! sketch curves or CAD edges into an editable cage. The cage is cad-geom's
//! (`cad_geom::cage_profile`); here are the settings a design saves and the words of a refusal.
use super::pipe_network::{Chain, PathEdge};
use super::profile_cage::{self, MAX_CAGE_FACES};
use super::{Cage, Result, bad};
use cad_geom::cage_profile::{self, MAX_ALONG, MAX_SCALE, MAX_SEGMENTS, MAX_TWIST, MIN_SCALE, Piece, Refused, Sweep};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// How a profile is carried along its path.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SweepSettings {
    /// Segments around the profile, 1 to 256, and at least 3 for a closed profile. Closed ends
    /// raise an odd number by one.
    pub segments: usize,
    /// Segments along the path, 1 to 256, and at least 3 for a closed path. The cage has at most
    /// [`MAX_CAGE_FACES`] faces, those of closed ends among them.
    pub along: usize,
    /// The change of direction in degrees, 1 to 180, above which the profile or the path has a
    /// sharp corner.
    pub corner_angle: f64,
    /// How far the profile turns about the path from its start to its end, in degrees, at most
    /// 1440 either way: right-handed about the direction of travel when positive. A closed path
    /// takes whole turns. From one ring to the next the profile turns by less than a half turn,
    /// so a larger twist takes more segments along the path. A path out of one plane turns its
    /// rings without a twist too, which counts with it.
    pub twist: f64,
    /// The size of the profile at the end of the path relative to its start, across the path,
    /// 0.01 to 100. A closed path takes 1.
    pub scale: f64,
    /// Close both ends of a closed profile on an open path.
    pub caps: bool,
}

impl Default for SweepSettings {
    fn default() -> Self {
        Self { segments: 16, along: 16, corner_angle: 30.0, twist: 0.0, scale: 1.0, caps: true }
    }
}

/// Curves prepared for a sweep: a source's edges and the chains they join into, the smooth
/// pieces of an edge under its key (an edge without any is a polyline), and how far the chords
/// between the points of an edge lie from its curve at the most.
#[derive(Clone, Copy)]
pub struct Prepared<'a> {
    pub edges: &'a [PathEdge],
    pub chains: &'a [Chain],
    pub pieces: &'a BTreeMap<String, Vec<Piece>>,
    pub tolerance: f64,
}

impl SweepSettings {
    fn sweep(&self) -> Sweep {
        Sweep {
            segments: self.segments,
            along: self.along,
            corner_angle: self.corner_angle,
            twist: self.twist,
            scale: self.scale,
            caps: self.caps,
            faces: MAX_CAGE_FACES,
        }
    }

    pub fn validate(&self) -> Result<()> {
        if !self.sweep().in_range() {
            return Err(refusal(Refused::Settings));
        }
        let sides = self.segments.saturating_mul(self.along);
        if sides > MAX_CAGE_FACES { Err(too_many("the sides of this sweep have", sides)) } else { Ok(()) }
    }

    /// The cage of the one profile that `profile` joins into, carried along the one path that
    /// `path` joins into.
    pub fn build(&self, profile: &Prepared<'_>, path: &Prepared<'_>) -> Result<Cage> {
        self.validate()?;
        let [chain] = profile.chains else {
            return Err(bad(&format!("a Form Sweep profile is one chain of curves, and these curves make {} separate runs", profile.chains.len())));
        };
        let [rail] = path.chains else {
            return Err(bad(&format!(
                "a Form Sweep path is one chain of curves without branches, and these curves make {} separate runs",
                path.chains.len()
            )));
        };
        let profile = profile_cage::paths(profile.edges, chain, profile.pieces, profile.tolerance)?;
        let path = profile_cage::paths(path.edges, rail, path.pieces, path.tolerance)?;
        let built = cage_profile::swept(&profile, &path, &self.sweep()).map_err(refusal)?;
        profile_cage::cage(built)
    }
}

fn too_many(what: &str, faces: usize) -> super::SubdivisionError {
    bad(&format!(
        "{what} {faces} cage faces and a Form Sweep takes at most {MAX_CAGE_FACES}: use fewer segments around the profile or along the path"
    ))
}

fn refusal(refused: Refused) -> super::SubdivisionError {
    match refused {
        Refused::Settings => bad(&format!(
            "Form Sweep takes 1 to {MAX_SEGMENTS} segments around the profile (at least 3 for a closed one), 1 to {MAX_ALONG} along the path \
             (at least 3 for a closed one), a corner angle of 1 to 180 degrees, a twist of at most {MAX_TWIST} degrees either way \
             and an end scale of {MIN_SCALE} to {MAX_SCALE}"
        )),
        Refused::WideStep => {
            bad("each segment along the path must twist the profile by less than a half turn, counted with the turn a path out of one plane \
             gives it one way or the other: use more segments along the path")
        }
        Refused::Source => bad("the profile has too many points for Form Sweep, or a point that is not finite or lies beyond 100000 mm"),
        Refused::Gap => bad("the profile's curves do not join end to end"),
        Refused::NotFlat => bad("a closed Form Sweep profile lies in one plane and encloses an area"),
        Refused::MeetsItself => bad("the profile crosses or touches itself: redraw it as one outline, or trim the curves where they cross"),
        Refused::Corners(parts) => bad(&format!(
            "the profile's sharp corners divide it into {parts} parts and each takes a segment: use at least {parts} segments around the profile, \
             or a larger corner angle"
        )),
        Refused::Crowded => bad("two neighbouring points of the swept profile fall together: use fewer segments around the profile"),
        Refused::Collapsed => {
            bad("the points of the swept profile fall in one line at this number of segments: use more segments around the profile")
        }
        Refused::PathSource => bad("the path has too many points for Form Sweep, or a point that is not finite or lies beyond 100000 mm"),
        Refused::PathGap => bad("the path's curves do not join end to end"),
        Refused::PathCorners(parts) => bad(&format!(
            "the path's sharp corners, and on a closed path the point it starts at, divide it into {parts} parts and each takes a segment: use at least {parts} segments along the path, \
             or a larger corner angle"
        )),
        Refused::PathCrowded => bad("two neighbouring rings along the path fall together: use fewer segments along the path"),
        Refused::Reverses => bad("the path turns straight back on itself"),
        Refused::AlongPath => bad("the profile lies along the path where the path starts, or two neighbouring points of the swept profile do: \
             draw it across the path, or, where only a strip of an open profile does, use another number of segments around it"),
        Refused::TooWide { reach, room } if reach.is_finite() && room.is_finite() => bad(&format!(
            "the profile reaches {reach:.3} mm into a corner or bend of the path where the path leaves it {room:.3} mm \
             (the length between its corners and ends, or the radius of the bend): the Form would fold. \
             Draw the profile smaller there, or make the path longer or rounder"
        )),
        Refused::TooWide { .. } => {
            bad("the profile reaches further into a bend or corner of the path than the path is long there: the Form would fold")
        }
        Refused::ClosedTwist => bad("a closed path takes whole turns of twist and an end scale of 1, so that the last ring meets the first"),
        Refused::Faces(faces) => too_many("this sweep has", faces),
        other => profile_cage::refusal(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_values::Vec3;
    use solidcraft_geom::Vec3Geom;

    fn edge(key: &str, points: &[[f64; 3]]) -> PathEdge {
        PathEdge { key: key.into(), points: points.iter().map(|&[x, y, z]| Vec3::new(x, y, z)).collect() }
    }

    fn chain(edges: &[(usize, bool)], closed: bool) -> Chain {
        Chain { key: "chain".into(), edges: edges.to_vec(), nodes: [0, 0], closed }
    }

    /// The square of side 10 centred at the origin in z = 0: its four sides, one stored against
    /// the way the chain runs.
    fn square() -> (Vec<PathEdge>, Vec<Chain>) {
        let edges = vec![
            edge("a", &[[-5.0, -5.0, 0.0], [5.0, -5.0, 0.0]]),
            edge("b", &[[5.0, -5.0, 0.0], [5.0, 5.0, 0.0]]),
            edge("c", &[[-5.0, 5.0, 0.0], [5.0, 5.0, 0.0]]),
            edge("d", &[[-5.0, 5.0, 0.0], [-5.0, -5.0, 0.0]]),
        ];
        (edges, vec![chain(&[(0, true), (1, true), (2, false), (3, true)], true)])
    }

    /// Up the Z axis to 40 and on along X to 30, as two lines.
    fn right_angle() -> (Vec<PathEdge>, Vec<Chain>) {
        let edges = vec![edge("up", &[[0.0, 0.0, 0.0], [0.0, 0.0, 40.0]]), edge("on", &[[0.0, 0.0, 40.0], [30.0, 0.0, 40.0]])];
        (edges, vec![chain(&[(0, true), (1, true)], false)])
    }

    fn built(settings: &SweepSettings, profile: &(Vec<PathEdge>, Vec<Chain>), path: &(Vec<PathEdge>, Vec<Chain>)) -> Result<Cage> {
        let pieces = BTreeMap::new();
        let profile = Prepared { edges: &profile.0, chains: &profile.1, pieces: &pieces, tolerance: 0.0 };
        let path = Prepared { edges: &path.0, chains: &path.1, pieces: &pieces, tolerance: 0.0 };
        settings.build(&profile, &path)
    }

    fn message<T: std::fmt::Debug>(result: Result<T>) -> String {
        result.unwrap_err().to_string()
    }

    #[test]
    fn the_surface_a_form_evaluates_passes_through_the_carried_stations_of_the_profile() {
        // The cage is solved in cad-geom with its own rule for how each vertex is weighed. The
        // points here are the Form's (`Cage::limit_vertices`), worked out by hand below.
        let settings = SweepSettings { segments: 4, along: 7, ..Default::default() };
        let cage = built(&settings, &square(), &right_angle()).unwrap();
        // Eight rings of the four corners and a quad at each end.
        assert_eq!((cage.points.len(), cage.faces.len()), (32, 30));
        // The four columns at the square's corners, the ring at the mitre and both rims are
        // fully sharp; nothing is fixed.
        assert_eq!(cage.edge_creases.len(), 4 * 7 + 4 + 2 * 4);
        assert!(cage.edge_creases.iter().all(|crease| crease.sharpness == 10.0) && cage.vertex_creases.is_empty());
        let limit = cage.limit_vertices().unwrap();
        // A corner (x, y) of the square: up the first leg its ring at 10 ring falls back by
        // ring / 4 of its setback x at the mitre, the mitre lies at 40 - x, and along the second
        // leg the ring at 10 (ring - 4) moves on by what is left of it, 1 - (ring - 4) / 3.
        let carried = |ring: usize, x: f64, y: f64| {
            let ring = ring as f64;
            if ring <= 4.0 {
                Vec3::new(x, y, 10.0 * ring - ring / 4.0 * x)
            } else {
                Vec3::new(10.0 * (ring - 4.0) + (1.0 - (ring - 4.0) / 3.0) * x, y, 40.0 - x)
            }
        };
        for ring in 0..8 {
            for column in 0..4 {
                let drawn = cage.points[column];
                let expected = carried(ring, drawn.x, drawn.y);
                let index = ring * 4 + column;
                assert!(limit[index].dist(expected) < 1e-9, "{ring} {column}: {:?}, expected {expected:?}", limit[index]);
            }
        }
        // A quarter turn of twist along a straight path of 40: half way the corner (5, 5) has
        // turned 45 degrees, onto the Y axis.
        let up = (vec![edge("up", &[[0.0, 0.0, 0.0], [0.0, 0.0, 40.0]])], vec![chain(&[(0, true)], false)]);
        let twisted = SweepSettings { segments: 4, along: 4, twist: 90.0, ..Default::default() };
        let cage = built(&twisted, &square(), &up).unwrap();
        let limit = cage.limit_vertices().unwrap();
        let corner = (0..4).find(|&index| cage.points[index].dist(Vec3::new(5.0, 5.0, 0.0)) < 1e-9).unwrap();
        let half = Vec3::new(0.0, 50.0_f64.sqrt(), 20.0);
        assert!(limit[8 + corner].dist(half) < 1e-9, "{:?}", limit[8 + corner]);
    }

    #[test]
    fn refusals_name_what_the_profile_the_path_or_the_settings_lack() {
        let settings = SweepSettings::default();
        assert!(settings.validate().is_ok());
        for wrong in [
            SweepSettings { segments: 0, ..Default::default() },
            SweepSettings { along: 257, ..Default::default() },
            SweepSettings { corner_angle: 181.0, ..Default::default() },
            SweepSettings { twist: 1441.0, ..Default::default() },
            SweepSettings { scale: 0.001, ..Default::default() },
        ] {
            assert_eq!(
                message(wrong.validate()),
                "subdivision: Form Sweep takes 1 to 256 segments around the profile (at least 3 for a closed one), 1 to 256 along the path \
                 (at least 3 for a closed one), a corner angle of 1 to 180 degrees, a twist of at most 1440 degrees either way \
                 and an end scale of 0.01 to 100",
                "{wrong:?}"
            );
        }
        // More sides than a cage takes, before anything is built: 120 by 16.
        let wide = SweepSettings { segments: 120, ..Default::default() };
        assert!(message(wide.validate()).contains("the sides of this sweep have 1920 cage faces and a Form Sweep takes at most 1875"));
        // One profile and one path, each one chain.
        let (edges, chains) = square();
        let two = (edges, vec![chains[0].clone(), chains[0].clone()]);
        assert!(
            message(built(&settings, &two, &right_angle()))
                .contains("a Form Sweep profile is one chain of curves, and these curves make 2 separate runs")
        );
        let (path_edges, path_chains) = right_angle();
        let branched = (path_edges, vec![path_chains[0].clone(), chain(&[(1, true)], false)]);
        assert!(
            message(built(&settings, &square(), &branched))
                .contains("a Form Sweep path is one chain of curves without branches, and these curves make 2 separate runs")
        );
        // What cad-geom refuses, in the words of this tool.
        let square_on = |settings: &SweepSettings, path: &(Vec<PathEdge>, Vec<Chain>)| message(built(settings, &square(), path));
        let zigzag = (vec![edge("z", &[[0.0, 0.0, 0.0], [0.0, 0.0, 10.0], [10.0, 0.0, 10.0], [10.0, 0.0, 20.0]])], vec![chain(&[(0, true)], false)]);
        let two_along = SweepSettings { along: 2, ..Default::default() };
        assert!(
            square_on(&two_along, &zigzag).contains("the path's sharp corners, and on a closed path the point it starts at, divide it into 3 parts")
        );
        let back = (vec![edge("b", &[[0.0, 0.0, 0.0], [0.0, 0.0, 10.0], [0.0, 0.0, 5.0]])], vec![chain(&[(0, true)], false)]);
        assert!(square_on(&settings, &back).contains("the path turns straight back on itself"));
        let gap = (
            vec![edge("p", &[[0.0, 0.0, 0.0], [0.0, 0.0, 10.0]]), edge("q", &[[0.0, 0.0, 10.001], [0.0, 0.0, 20.0]])],
            vec![chain(&[(0, true), (1, true)], false)],
        );
        assert!(square_on(&settings, &gap).contains("the path's curves do not join end to end"));
        let wide = (
            vec![
                edge("a", &[[-50.0, -5.0, 0.0], [50.0, -5.0, 0.0]]),
                edge("b", &[[50.0, -5.0, 0.0], [50.0, 5.0, 0.0]]),
                edge("c", &[[50.0, 5.0, 0.0], [-50.0, 5.0, 0.0]]),
                edge("d", &[[-50.0, 5.0, 0.0], [-50.0, -5.0, 0.0]]),
            ],
            vec![chain(&[(0, true), (1, true), (2, true), (3, true)], true)],
        );
        let four = SweepSettings { segments: 4, along: 7, ..Default::default() };
        // 100 wide, the inner side sets back 50 from the corner on a first leg 40 long.
        assert!(
            message(built(&four, &wide, &right_angle()))
                .contains("the profile reaches 50.000 mm into a corner or bend of the path where the path leaves it 40.000 mm")
        );
        assert!(refusal(Refused::TooWide { reach: f64::NAN, room: 40.0 }).to_string().contains("than the path is long there: the Form would fold"));
        let round = (
            vec![edge("r", &[[0.0, 0.0, 0.0], [40.0, 0.0, 0.0], [40.0, 40.0, 0.0], [0.0, 40.0, 0.0], [0.0, 0.0, 0.0]])],
            vec![chain(&[(0, true)], true)],
        );
        let across = (
            vec![edge("x", &[[20.0, -2.0, -2.0], [20.0, 2.0, -2.0], [20.0, 2.0, 2.0], [20.0, -2.0, 2.0], [20.0, -2.0, -2.0]])],
            vec![chain(&[(0, true)], true)],
        );
        let quarter = SweepSettings { segments: 4, along: 8, twist: 90.0, ..Default::default() };
        assert!(message(built(&quarter, &across, &round)).contains("a closed path takes whole turns of twist and an end scale of 1"));
        let whole = SweepSettings { twist: 360.0, ..quarter };
        assert!(built(&whole, &across, &round).is_ok());
        let up = (vec![edge("up", &[[0.0, 0.0, 0.0], [0.0, 0.0, 30.0]])], vec![chain(&[(0, true)], false)]);
        let lengthwise = (
            vec![edge("l", &[[0.0, 0.0, 0.0], [0.0, 10.0, 0.0], [0.0, 10.0, 10.0], [0.0, 0.0, 10.0], [0.0, 0.0, 0.0]])],
            vec![chain(&[(0, true)], true)],
        );
        assert!(message(built(&settings, &lengthwise, &up)).contains("draw it across the path"));
        // Half a turn of twist in one segment along the path would cross the square's four columns
        // on the path, and a whole turn in one would lose the twist; a third of a turn is taken.
        let one = |twist: f64| SweepSettings { segments: 4, along: 1, twist, ..Default::default() };
        for twist in [180.0, 360.0] {
            assert!(square_on(&one(twist), &up).contains("must twist the profile by less than a half turn"), "{twist}");
        }
        assert!(built(&one(120.0), &square(), &up).is_ok());
        // An open profile with a leg up the path: the strip between that leg's ends would lie in
        // one line.
        let elbow = (vec![edge("e", &[[0.0, 0.0, 0.0], [0.0, 0.0, 10.0], [10.0, 0.0, 10.0]])], vec![chain(&[(0, true)], false)]);
        let legs = SweepSettings { segments: 2, along: 1, ..Default::default() };
        let strip = message(built(&legs, &elbow, &up));
        assert!(
            strip.contains("the profile lies along the path where the path starts, or two neighbouring points of the swept profile do"),
            "{strip}"
        );
        assert!(
            strip.contains("draw it across the path, or, where only a strip of an open profile does, use another number of segments around it"),
            "{strip}"
        );
    }

    #[test]
    fn a_sweep_takes_a_cage_of_at_most_1875_faces() {
        // 8 x 234 = 1872 sides fit, and with the two ends of the square's grid, 2 x 4 more
        // quads (a ring of 8 controls is filled by 2 by 2), they do not.
        let up = (vec![edge("up", &[[0.0, 0.0, 0.0], [0.0, 0.0, 2340.0]])], vec![chain(&[(0, true)], false)]);
        let open = SweepSettings { segments: 8, along: 234, caps: false, ..Default::default() };
        assert_eq!(built(&open, &square(), &up).unwrap().faces.len(), 1872);
        let closed = SweepSettings { caps: true, ..open };
        assert!(message(built(&closed, &square(), &up)).contains("this sweep has 1880 cage faces and a Form Sweep takes at most 1875"));
    }

    #[test]
    fn settings_save_every_value_and_read_missing_ones_as_the_defaults() {
        let settings = SweepSettings { segments: 12, along: 9, corner_angle: 45.0, twist: -90.0, scale: 0.5, caps: false };
        let saved = serde_json::to_value(&settings).unwrap();
        assert_eq!(saved, serde_json::json!({"segments": 12, "along": 9, "corner_angle": 45.0, "twist": -90.0, "scale": 0.5, "caps": false}));
        assert_eq!(serde_json::from_value::<SweepSettings>(saved).unwrap(), settings);
        let defaults: SweepSettings = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(defaults, SweepSettings { segments: 16, along: 16, corner_angle: 30.0, twist: 0.0, scale: 1.0, caps: true });
        assert!(serde_json::from_value::<SweepSettings>(serde_json::json!({"rails": []})).is_err());
    }
}
