//! Form Extrude: one closed, flat profile of sketch curves or CAD edges extruded into an
//! editable cage. The cage is cad-geom's (`solidcraft_kernel::cage_profile`); here are the settings a
//! design saves and the words of a refusal.
use super::pipe_network::{Chain, PathEdge};
use super::{Cage, EdgeCrease, Result, bad};
use serde::{Deserialize, Serialize};
use solidcraft_kernel::cage_profile::{self, Extrusion, Path, Piece, Refused};
use solidcraft_values::Vec3;
use std::collections::BTreeMap;

/// The sharpness that keeps an edge sharp at every level. A pipe's flat ends take it too.
pub(crate) const SHARP: f64 = 10.0;
/// The most faces of an extrusion's cage: a new Form is shown at level 2, 16 quads to a face of
/// its cage, within the mesh budget.
pub const MAX_CAGE_FACES: usize = crate::MAX_FACES / 16;

/// How a profile is extruded.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ExtrudeSettings {
    /// The distance along the normal of the profile's plane in mm, 0.001 to 10000 either way.
    pub distance: f64,
    /// Half of the distance to each side of the profile.
    pub symmetric: bool,
    /// Segments around the profile, 3 to 256. Closed ends raise an odd number by one.
    pub segments: usize,
    /// Segments along the distance, 1 to 64. The cage has at most [`MAX_CAGE_FACES`] faces,
    /// those of closed ends among them.
    pub layers: usize,
    /// The change of direction in degrees, 1 to 180, above which the profile has a sharp corner.
    pub corner_angle: f64,
    /// Close both ends.
    pub caps: bool,
}

impl Default for ExtrudeSettings {
    fn default() -> Self {
        Self { distance: 20.0, symmetric: false, segments: 16, layers: 2, corner_angle: 30.0, caps: true }
    }
}

impl ExtrudeSettings {
    fn extrusion(&self) -> Extrusion {
        Extrusion {
            distance: self.distance,
            symmetric: self.symmetric,
            segments: self.segments,
            layers: self.layers,
            corner_angle: self.corner_angle,
            caps: self.caps,
        }
    }

    pub fn validate(&self) -> Result<()> {
        if !self.extrusion().in_range() {
            return Err(refusal(Refused::Settings));
        }
        let sides = self.segments.saturating_mul(self.layers);
        if sides > MAX_CAGE_FACES { Err(too_many("the sides of this extrusion have", sides)) } else { Ok(()) }
    }

    /// The cage of the profile that `chains` join from `edges`: a prepared source's edges and
    /// its chains. `pieces` has the smooth pieces of an edge under its key; an edge without any
    /// is a polyline. The points of the edges lie on the profile's curves, and the chords between
    /// them at most `tolerance` from those. The profile goes along the normal of its plane, the
    /// one of the two that points along `toward` when that is given (a sketch plane's normal).
    pub fn build(
        &self,
        edges: &[PathEdge],
        chains: &[Chain],
        pieces: &BTreeMap<String, Vec<Piece>>,
        tolerance: f64,
        toward: Option<Vec3>,
    ) -> Result<Cage> {
        let [chain] = chains else {
            return Err(bad(&format!("a Form Extrude profile is one closed loop, and these curves make {} separate runs", chains.len())));
        };
        let paths = chain
            .edges
            .iter()
            .map(|&(edge, forward)| {
                let edge = edges.get(edge)?;
                Some(Path { points: &edge.points, pieces: pieces.get(&edge.key).map_or(&[], Vec::as_slice), tolerance, forward })
            })
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| bad("the profile lost a source curve"))?;
        let built = cage_profile::extruded(&paths, toward, &self.extrusion()).map_err(refusal)?;
        if built.faces.len() > MAX_CAGE_FACES {
            return Err(too_many("this extrusion has", built.faces.len()));
        }
        let edge_creases = built.creases.into_iter().map(|edge| EdgeCrease { edge, sharpness: SHARP }).collect();
        let cage = Cage { points: built.points, faces: built.faces, edge_creases, vertex_creases: Vec::new() };
        cage.validate()?;
        Ok(cage)
    }
}

fn too_many(what: &str, faces: usize) -> super::SubdivisionError {
    bad(&format!(
        "{what} {faces} cage faces and a Form Extrude takes at most {MAX_CAGE_FACES}: use fewer segments around the profile or along the distance"
    ))
}

fn refusal(refused: Refused) -> super::SubdivisionError {
    match refused {
        Refused::Settings => bad("Form Extrude takes a distance of 0.001 to 10000 mm either way, 3 to 256 segments around the profile, \
             1 to 64 along the distance and a corner angle of 1 to 180 degrees"),
        Refused::Source => bad("the profile has too many points for Form Extrude, or a point that is not finite or lies beyond 100000 mm"),
        Refused::MeetsItself => bad("the profile crosses or touches itself, and a Form Extrude profile is one loop that does not: \
             redraw it as one outline, or trim the curves where they cross"),
        Refused::Tangled => bad("the profile has too many sides beside one another to see whether it crosses itself: use fewer or simpler curves"),
        Refused::Open => bad("a Form Extrude profile is one closed loop: these curves leave it open"),
        Refused::NotFlat => bad("a Form Extrude profile lies in one plane and encloses an area"),
        Refused::Corners(corners) => bad(&format!(
            "the profile has {corners} sharp corners and each takes a segment: use at least {corners} segments, or a larger corner angle"
        )),
        Refused::Crowded => bad("two neighbouring points of the extruded profile fall together: use fewer segments"),
        Refused::Collapsed => bad("the points of the extruded profile fall in one line at this number of segments: use more segments"),
        Refused::InwardCorner => {
            bad("closed ends need a profile without a sharp corner that turns inward: turn Close ends off and close the Form with Fill Hole")
        }
        Refused::Cap => bad("the ends of this profile cannot be closed with one grid of quads without folding: \
             try another number of segments, or turn Close ends off and close them with Fill Hole"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(key: &str, points: &[[f64; 2]]) -> PathEdge {
        PathEdge { key: key.into(), points: points.iter().map(|&[x, y]| Vec3::new(x, y, 0.0)).collect() }
    }

    /// No edge has pieces: each is a polyline.
    fn polylines() -> BTreeMap<String, Vec<Piece>> {
        BTreeMap::new()
    }

    fn chain(edges: &[(usize, bool)], closed: bool) -> Chain {
        Chain { key: "profile".into(), edges: edges.to_vec(), nodes: [0, 0], closed }
    }

    /// A 40 by 30 rectangle: its bottom and right sides forward, its top and left sides stored
    /// against the way the chain runs.
    fn rectangle() -> (Vec<PathEdge>, Chain) {
        let edges = vec![
            edge("a", &[[0.0, 0.0], [40.0, 0.0]]),
            edge("b", &[[40.0, 0.0], [40.0, 30.0]]),
            edge("c", &[[0.0, 30.0], [40.0, 30.0]]),
            edge("d", &[[0.0, 0.0], [0.0, 30.0]]),
        ];
        (edges, chain(&[(0, true), (1, true), (2, false), (3, false)], true))
    }

    #[test]
    fn a_rectangle_becomes_a_valid_cage_with_sharp_corners_and_rims() {
        let (edges, chain) = rectangle();
        let settings = ExtrudeSettings { distance: 10.0, segments: 14, ..Default::default() };
        let cage = settings.build(&edges, &[chain], &polylines(), 0.0, Some(Vec3::Z)).unwrap();
        // Three rings of 14 and two caps of 4 by 3 quads with 3 by 2 controls inside; four
        // corner columns over two layers and two rims of 14 edges, all fully sharp.
        assert_eq!((cage.points.len(), cage.faces.len()), (3 * 14 + 2 * 6, 2 * 14 + 2 * 12));
        assert_eq!(cage.edge_creases.len(), 4 * 2 + 2 * 14);
        assert!(cage.edge_creases.iter().all(|crease| crease.sharpness == 10.0));
        assert!(cage.vertex_creases.is_empty());
        // The third side is read backwards: the ring goes on from (40, 30) to (30, 30).
        assert_eq!(cage.points[7], Vec3::new(40.0, 30.0, 0.0));
        assert_eq!(cage.points[8], Vec3::new(30.0, 30.0, 0.0));
        assert!(cage.points.iter().all(|point| (0.0..=10.0).contains(&point.z)));
    }

    #[test]
    fn refusals_name_what_the_profile_or_the_settings_lack() {
        let (edges, closed) = rectangle();
        let settings = ExtrudeSettings::default();
        let message = |result: Result<Cage>| result.unwrap_err().to_string();
        let open = chain(&[(0, true), (1, true), (2, false)], false);
        assert!(message(settings.build(&edges, std::slice::from_ref(&open), &polylines(), 0.0, None)).contains("leave it open"));
        assert!(message(settings.build(&edges, &[open, closed.clone()], &polylines(), 0.0, None)).contains("2 separate runs"));
        assert!(message(settings.build(&edges, &[], &polylines(), 0.0, None)).contains("0 separate runs"));
        let lost = chain(&[(0, true), (9, true)], true);
        assert!(message(settings.build(&edges, &[lost], &polylines(), 0.0, None)).contains("lost a source curve"));
        let few = ExtrudeSettings { segments: 3, caps: false, ..Default::default() };
        assert!(message(few.build(&edges, std::slice::from_ref(&closed), &polylines(), 0.0, None)).contains("at least 4 segments"));
        for wrong in [
            ExtrudeSettings { distance: 0.0, ..Default::default() },
            ExtrudeSettings { segments: 257, ..Default::default() },
            ExtrudeSettings { layers: 0, ..Default::default() },
            ExtrudeSettings { corner_angle: 181.0, ..Default::default() },
        ] {
            assert!(message(wrong.validate().map(|()| Cage::default())).contains("0.001 to 10000 mm"));
            assert!(message(wrong.build(&edges, std::slice::from_ref(&closed), &polylines(), 0.0, None)).contains("0.001 to 10000 mm"));
        }
        // An L has a sharp corner that turns inward. An arrowhead read without sharp corners is a
        // ring of four controls, of which one lies inside the other three: its one quad folds.
        let l_shape = edge("l", &[[0.0, 0.0], [40.0, 0.0], [40.0, 10.0], [10.0, 10.0], [10.0, 30.0], [0.0, 30.0], [0.0, 0.0]]);
        let whole = chain(&[(0, true)], true);
        assert!(message(settings.build(&[l_shape], std::slice::from_ref(&whole), &polylines(), 0.0, None)).contains("corner that turns inward"));
        let dart = edge("dart", &[[0.0, 0.0], [10.0, 5.0], [0.0, 10.0], [3.0, 5.0], [0.0, 0.0]]);
        let smooth = ExtrudeSettings { segments: 4, corner_angle: 180.0, ..Default::default() };
        assert!(message(smooth.build(&[dart], &[whole], &polylines(), 0.0, None)).contains("without folding"));
        // A W closed over (2, 1), read without corners: its three stations are (0, 0), (2, 0) and (4, 0).
        let w = edge("w", &[[0.0, 0.0], [1.0, -2.0], [2.0, 0.0], [3.0, -2.0], [4.0, 0.0], [2.0, 1.0], [0.0, 0.0]]);
        let whole = chain(&[(0, true)], true);
        let three = ExtrudeSettings { segments: 3, corner_angle: 180.0, caps: false, ..Default::default() };
        let refused = message(three.build(&[w], &[whole], &polylines(), 0.0, None));
        assert!(refused.contains("fall in one line") && refused.contains("use more segments"), "{refused}");
        assert!(settings.validate().is_ok());
        // A bow tie: its second and fourth sides cross.
        let bow_tie = edge("bow", &[[0.0, 0.0], [40.0, 0.0], [0.0, 20.0], [30.0, 20.0], [0.0, 0.0]]);
        let whole = chain(&[(0, true)], true);
        for caps in [false, true] {
            let settings = ExtrudeSettings { caps, ..Default::default() };
            let refused = message(settings.build(std::slice::from_ref(&bow_tie), std::slice::from_ref(&whole), &polylines(), 0.0, None));
            assert!(refused.contains("crosses or touches itself") && refused.contains("trim the curves"), "{refused}");
        }
    }

    #[test]
    fn an_edge_has_corners_only_between_its_pieces() {
        // A circle of radius 10 as eight chords from (10, 0), where it heads up, as one piece.
        let corner = |step: f64| {
            let (sin, cos) = solidcraft_math::det::sin_cos(step * std::f64::consts::FRAC_PI_4);
            [10.0 * cos, 10.0 * sin]
        };
        let octagon = edge("o", &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 0.0].map(corner));
        let whole = chain(&[(0, true)], true);
        let settings = ExtrudeSettings { segments: 8, caps: false, ..Default::default() };
        let one_piece = BTreeMap::from([("o".to_owned(), vec![Piece { last: 8, tangents: [Vec3::Y, Vec3::Y] }])]);
        let cage = settings.build(std::slice::from_ref(&octagon), std::slice::from_ref(&whole), &one_piece, 0.0, None).unwrap();
        assert!(cage.edge_creases.is_empty());
        // As a polyline it turns by 45 degrees at each of eight corners: eight sharp columns over two layers.
        let cage = settings.build(&[octagon], &[whole], &polylines(), 0.0, None).unwrap();
        assert_eq!(cage.edge_creases.len(), 8 * 2);
    }

    #[test]
    fn an_extrusion_takes_a_cage_of_at_most_1875_faces() {
        let (edges, closed) = rectangle();
        let message = |result: Result<Cage>| result.unwrap_err().to_string();
        // 30000 quads at 16 to a cage face.
        assert_eq!(MAX_CAGE_FACES, 1875);
        // Open ends: 125 by 15 is 1875 faces, 126 by 15 is 1890. Both stay inside 256 by 64.
        let open = |segments, layers| ExtrudeSettings { segments, layers, caps: false, ..Default::default() };
        assert!(open(125, 15).validate().is_ok());
        assert_eq!(open(125, 15).build(&edges, std::slice::from_ref(&closed), &polylines(), 0.0, None).unwrap().faces.len(), 1875);
        let refused = message(open(126, 15).validate().map(|()| Cage::default()));
        assert!(refused.contains("the sides of this extrusion have 1890 cage faces"), "{refused}");
        assert!(refused.contains("at most 1875") && refused.contains("fewer segments"), "{refused}");
        assert!(message(open(256, 64).validate().map(|()| Cage::default())).contains("have 16384 cage faces"));
        // A square with closed ends and one layer: 116 segments are 29 a side, 116 faces round
        // it and 29 by 29 at each end, 1798. 120 segments are 30 a side: 120 + 2 * 900 = 1920.
        let square = edge("q", &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [0.0, 0.0]]);
        let whole = chain(&[(0, true)], true);
        let capped = |segments| ExtrudeSettings { segments, layers: 1, ..Default::default() };
        let build = |segments| capped(segments).build(std::slice::from_ref(&square), std::slice::from_ref(&whole), &polylines(), 0.0, None);
        assert!(capped(120).validate().is_ok());
        assert_eq!(build(116).unwrap().faces.len(), 1798);
        let refused = message(build(120));
        assert!(refused.contains("this extrusion has 1920 cage faces") && refused.contains("at most 1875"), "{refused}");
    }

    #[test]
    fn settings_save_every_value_and_read_missing_ones_as_the_defaults() {
        let settings = ExtrudeSettings { distance: -5.0, symmetric: true, segments: 8, layers: 1, corner_angle: 45.0, caps: false };
        let saved = serde_json::to_value(&settings).unwrap();
        assert_eq!(saved, serde_json::json!({"distance": -5.0, "symmetric": true, "segments": 8, "layers": 1, "corner_angle": 45.0, "caps": false}));
        assert_eq!(serde_json::from_value::<ExtrudeSettings>(saved).unwrap(), settings);
        let defaults: ExtrudeSettings = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(defaults, ExtrudeSettings { distance: 20.0, symmetric: false, segments: 16, layers: 2, corner_angle: 30.0, caps: true });
        assert!(serde_json::from_value::<ExtrudeSettings>(serde_json::json!({"spacing": "uniform"})).is_err());
    }
}
