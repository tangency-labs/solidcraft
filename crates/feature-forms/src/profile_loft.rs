//! Form Loft: two to 32 closed, flat sections of sketch curves or CAD edges, one after another,
//! lofted into an editable cage that passes through every section. The cage is cad-geom's
//! (`cad_geom::cage_profile::lofted_along`); here are the settings a design saves and the words
//! of a refusal.
use super::pipe_network::{Chain, PathEdge};
use super::profile_cage::{self, MAX_CAGE_FACES};
use super::{Cage, Result, SubdivisionError, bad};
use cad_geom::cage_profile::{self, Loft, LoftRefused, MAX_RAIL_CROSSINGS, MAX_RAILS, MAX_SECTIONS, Piece, RAIL_REACH, Refused};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// How sections are lofted.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LoftSettings {
    /// Segments around every section, 3 to 256. Closed ends raise an odd number by one.
    pub segments: usize,
    /// Segments along the loft, 1 to 64 and at least one between two sections, with rails two,
    /// shared out by how far apart the sections lie. The cage has at most [`MAX_CAGE_FACES`]
    /// faces, those of closed ends among them.
    pub layers: usize,
    /// The change of direction in degrees, 1 to 180, above which a section has a sharp corner.
    /// Every section has as many.
    pub corner_angle: f64,
    /// Close the first and the last section.
    pub caps: bool,
}

impl Default for LoftSettings {
    fn default() -> Self {
        Self { segments: 16, layers: 16, corner_angle: 30.0, caps: true }
    }
}

/// One section of a loft as a prepared source has it: its edges and the chains they join into,
/// the smooth pieces of an edge under its key (an edge without any is a polyline), and how far
/// the chords between the points of the edges lie from their curves at the most.
#[derive(Clone, Copy)]
pub struct Section<'a> {
    pub edges: &'a [PathEdge],
    pub chains: &'a [Chain],
    pub pieces: &'a BTreeMap<String, Vec<Piece>>,
    pub tolerance: f64,
}

impl LoftSettings {
    fn loft(&self) -> Loft {
        Loft { segments: self.segments, layers: self.layers, corner_angle: self.corner_angle, caps: self.caps }
    }

    pub fn validate(&self) -> Result<()> {
        if !self.loft().in_range() {
            return Err(self.refusal(LoftRefused::Settings));
        }
        let sides = self.segments.saturating_mul(self.layers);
        if sides > MAX_CAGE_FACES { Err(too_many("the sides of this loft have", sides)) } else { Ok(()) }
    }

    /// The cage of the loft through `sections` in their order. Each is one closed loop in a
    /// plane of its own; the loft runs from the middle of one to the middle of the next.
    pub fn build(&self, sections: &[Section<'_>]) -> Result<Cage> {
        self.build_along(sections, &[])
    }

    /// [`Self::build`], with the rings of the cage between the sections shaped by `rails`: each
    /// one open curve that touches every section, read as a section is. Up to [`MAX_RAILS`].
    pub fn build_along(&self, sections: &[Section<'_>], rails: &[Section<'_>]) -> Result<Cage> {
        self.validate()?;
        check_rails(rails.len())?;
        let mut paths = Vec::new();
        for (index, section) in sections.iter().enumerate() {
            let number = index + 1;
            let [chain] = section.chains else {
                let runs = section.chains.len();
                return Err(bad(&format!("section {number} of a Form Loft is one closed loop, and these curves make {runs} separate runs")));
            };
            let read = profile_cage::paths(section.edges, chain, section.pieces, section.tolerance)
                .map_err(|_| bad(&format!("section {number} of the loft lost a source curve")))?;
            paths.push(read);
        }
        let mut along = Vec::new();
        for (index, rail) in rails.iter().enumerate() {
            let number = index + 1;
            let [chain] = rail.chains else {
                let runs = rail.chains.len();
                return Err(bad(&format!("rail {number} of a Form Loft is one open curve, and these curves make {runs} separate runs")));
            };
            let read = profile_cage::paths(rail.edges, chain, rail.pieces, rail.tolerance)
                .map_err(|_| bad(&format!("rail {number} of the loft lost a source curve")))?;
            along.push(read);
        }
        let built = cage_profile::lofted_along(&paths, &along, &self.loft()).map_err(|refused| {
            let words = self.refusal(refused);
            // What the sections alone are refused for, a rail can bring about as well.
            let shaped = matches!(refused, LoftRefused::Touching(_) | LoftRefused::Folded(_) | LoftRefused::Uneven);
            if shaped && !rails.is_empty() {
                bad(&format!("{}. A rail that pulls the loft across itself does this too: check where the rails run", words.0))
            } else {
                words
            }
        })?;
        if built.faces.len() > MAX_CAGE_FACES {
            return Err(too_many("this loft has", built.faces.len()));
        }
        profile_cage::cage(built)
    }

    /// The words of `refused`. Sections and rails are numbered from 1, as a list shows them.
    fn refusal(&self, refused: LoftRefused) -> SubdivisionError {
        match refused {
            LoftRefused::Rails(count) => too_many_rails(count),
            LoftRefused::RailLayers(least) => bad(&format!(
                "rails need at least two segments along the loft between each two sections: use at least {least} segments along the loft"
            )),
            LoftRefused::RailsTurn(section) => bad(&format!(
                "between sections {} and {} the loft turns right round and faces back the way it came, and rails cannot be followed through that: \
                 add a section between the two",
                section + 1,
                section + 2
            )),
            LoftRefused::Rail(index, Refused::Source) => {
                bad(&format!("rail {} has too many points for Form Loft, or a point that is not finite or lies beyond 100000 mm", index + 1))
            }
            LoftRefused::Rail(index, _) => bad(&format!("the curves of rail {} do not join into one open curve", index + 1)),
            LoftRefused::RailClosed(index) => {
                bad(&format!("rail {} closes on itself, and a rail is an open curve that runs from the first section to the last", index + 1))
            }
            LoftRefused::RailShort { rail, section } => bad(&format!(
                "rail {} does not reach section {}, or crosses its plane more than {MAX_RAIL_CROSSINGS} times: \
                 a rail touches every section, from the first to the last",
                rail + 1,
                section + 1
            )),
            LoftRefused::RailMisses { rail, section, thousandths } => bad(&format!(
                "rail {} passes section {} at {}.{:03} mm from its outline: a rail touches every section, within {RAIL_REACH} mm. \
                 Draw the rail through a point of each section's outline",
                rail + 1,
                section + 1,
                thousandths / 1000,
                thousandths % 1000
            )),
            LoftRefused::RailOrder { rail, section } => bad(&format!(
                "rail {} does not touch section {} after section {}: a rail passes the sections one after another, in the order of the loft",
                rail + 1,
                section + 1,
                section
            )),
            LoftRefused::RailTurnsBack { rail, section } => bad(&format!(
                "rail {} runs back along the loft between sections {} and {}: a rail passes each ring of the cage once on its way from one section to the next",
                rail + 1,
                section + 1,
                section + 2
            )),
            LoftRefused::RailAlongRing { rail, section } => bad(&format!(
                "rail {} runs across the loft between sections {} and {}, along a ring of the cage: a rail passes each ring at one point. \
                 Draw the rail so that it keeps going from one section towards the next there",
                rail + 1,
                section + 1,
                section + 2
            )),
            LoftRefused::RailsClose(first, second) => bad(&format!(
                "rails {} and {} lie less than one segment apart around the loft, on a section or where they pass between two: \
                 use more segments around the sections, or one rail there",
                first + 1,
                second + 1
            )),
            LoftRefused::RailsUnmet { rail, section, thousandths } => bad(&format!(
                "the rails cannot all be followed between sections {} and {}: \
                 the loft would pass rail {} at {}.{:03} mm from it, and it follows its rails within {RAIL_REACH} mm. \
                 Draw that rail closer to the loft there or, where other rails lie near it, further from them",
                section + 1,
                section + 2,
                rail + 1,
                thousandths / 1000,
                thousandths % 1000
            )),
            LoftRefused::Settings => {
                bad("Form Loft takes 3 to 256 segments around the sections, 1 to 64 along the loft and a corner angle of 1 to 180 degrees")
            }
            LoftRefused::Sections(count) => too_few_or_many(count),
            LoftRefused::Layers(count) => {
                bad(&format!("{count} sections need at least {} segments along the loft, one for each gap", count.saturating_sub(1)))
            }
            LoftRefused::Section(index, refused) => section_refusal(index + 1, refused),
            LoftRefused::CornerCounts { first, section, corners } => bad(&format!(
                "section 1 has {first} sharp corners and section {} has {corners}: Form Loft pairs corners only between sections with the same number. \
                 Draw the corners in every section, or raise the corner angle above the sharpest turn to read them all as smooth",
                section + 1
            )),
            LoftRefused::Coincident(a, b) if b == a + 1 => {
                bad(&format!("sections {} and {} lie at the same place: Form Loft needs them one after another along the loft", a + 1, b + 1))
            }
            LoftRefused::Coincident(a, b) => bad(&format!(
                "sections {} and {} lie at the same place, and the loft would turn back at section {}: Form Loft needs the sections one after another along it",
                a + 1,
                b + 1,
                a + 2
            )),
            LoftRefused::Edgewise(index) => bad(&format!(
                "section {} lies along the loft rather than across it: its plane is within 5 degrees of the way to its neighbours",
                index + 1
            )),
            LoftRefused::Backward(index) => bad(&format!(
                "the loft would turn back at section {} and pass through it backwards: Form Loft needs the sections in the order in which the loft passes them, each turned across the way the loft runs",
                index + 1
            )),
            LoftRefused::Touching(gap) => bad(&format!(
                "sections {} and {} meet, or the loft between them narrows to a point: move them apart along the loft",
                gap + 1,
                gap + 2
            )),
            LoftRefused::Folded(gap) => bad(&format!(
                "the loft would fold through itself between sections {} and {}: the curve through the sections swings past them there and turns inside out. \
                 Add a section between them, make the sections beside them less different, or turn them square to the way the loft runs",
                gap + 1,
                gap + 2
            )),
            LoftRefused::Uneven => bad(&format!(
                "the sections lie too unevenly for {} segments along the loft, and the Form would run back on itself: \
                 use more segments along the loft, or add a section between the far ones",
                self.layers
            )),
        }
    }
}

/// Refuses `count` sections unless they are 2 to [`MAX_SECTIONS`], before any is read.
pub fn check_sections(count: usize) -> Result<()> {
    if (2..=MAX_SECTIONS).contains(&count) { Ok(()) } else { Err(too_few_or_many(count)) }
}

fn too_few_or_many(count: usize) -> SubdivisionError {
    bad(&format!("Form Loft joins 2 to {MAX_SECTIONS} sections, and {count} were given"))
}

/// Refuses `count` rails when they are more than [`MAX_RAILS`], before any is read.
pub fn check_rails(count: usize) -> Result<()> {
    if count <= MAX_RAILS { Ok(()) } else { Err(too_many_rails(count)) }
}

fn too_many_rails(count: usize) -> SubdivisionError {
    bad(&format!("Form Loft follows at most {MAX_RAILS} rails, and {count} were given"))
}

/// The words of a section that an extrusion would refuse too: section `number`, from 1.
fn section_refusal(number: usize, refused: Refused) -> SubdivisionError {
    let message = match refused {
        Refused::Source => format!("section {number} has too many points for Form Loft, or a point that is not finite or lies beyond 100000 mm"),
        Refused::Open => format!("section {number} of a Form Loft is one closed loop: these curves leave it open"),
        Refused::NotFlat => format!("section {number} of a Form Loft lies in one plane and encloses an area"),
        Refused::MeetsItself => format!(
            "section {number} crosses or touches itself, and a Form Loft section is one loop that does not: redraw it as one outline, or trim the curves where they cross"
        ),
        Refused::Tangled => {
            format!(
                "section {number} has too many sides beside one another, counted with the sections before it, to see whether it crosses itself: use fewer or simpler curves"
            )
        }
        Refused::Corners(corners) => {
            format!(
                "section {number} has {corners} sharp corners and each takes a segment: use at least {corners} segments, or a larger corner angle"
            )
        }
        Refused::Crowded => format!("two neighbouring points of section {number} fall together: use fewer segments"),
        Refused::Collapsed => format!("the points of section {number} fall in one line at this number of segments: use more segments"),
        Refused::InwardCorner => format!(
            "closed ends need end sections without a sharp corner that turns inward (section {number}): turn Close ends off and close the Form with Fill Hole"
        ),
        Refused::Cap => format!(
            "section {number} cannot be closed with one grid of quads without folding: try another number of segments, or turn Close ends off and close it with Fill Hole"
        ),
        _ => format!("section {number} makes no section for a Form Loft"),
    };
    bad(&message)
}

fn too_many(what: &str, faces: usize) -> SubdivisionError {
    bad(&format!(
        "{what} {faces} cage faces and a Form Loft takes at most {MAX_CAGE_FACES}: use fewer segments around the sections or along the loft"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_values::Vec3;

    /// An edge at height `z` through the points `[x, y]`.
    fn edge(key: &str, z: f64, points: &[[f64; 2]]) -> PathEdge {
        PathEdge { key: key.into(), points: points.iter().map(|&[x, y]| Vec3::new(x, y, z)).collect() }
    }

    fn chain(edges: &[(usize, bool)], closed: bool) -> Chain {
        Chain { key: "section".into(), edges: edges.to_vec(), nodes: [0, 0], closed }
    }

    /// The sides of a `width` by `depth` rectangle about the Z axis at height `z`: its bottom and
    /// right sides forward, its top and left sides stored against the way the chain runs.
    fn rectangle(width: f64, depth: f64, z: f64) -> (Vec<PathEdge>, Vec<Chain>) {
        let (x, y) = (0.5 * width, 0.5 * depth);
        let edges = vec![
            edge("a", z, &[[-x, -y], [x, -y]]),
            edge("b", z, &[[x, -y], [x, y]]),
            edge("c", z, &[[-x, y], [x, y]]),
            edge("d", z, &[[-x, -y], [-x, y]]),
        ];
        (edges, vec![chain(&[(0, true), (1, true), (2, false), (3, false)], true)])
    }

    /// No edge has pieces: each is a polyline.
    const POLYLINES: &BTreeMap<String, Vec<Piece>> = &BTreeMap::new();

    fn section<'a>((edges, chains): &'a (Vec<PathEdge>, Vec<Chain>)) -> Section<'a> {
        Section { edges, chains, pieces: POLYLINES, tolerance: 0.0 }
    }

    fn message(result: Result<Cage>) -> String {
        result.unwrap_err().to_string()
    }

    #[test]
    fn two_rectangles_become_a_valid_cage_with_fully_sharp_corners_and_rims() {
        let (low, high) = (rectangle(40.0, 30.0, 0.0), rectangle(20.0, 10.0, 30.0));
        let settings = LoftSettings { segments: 14, layers: 3, ..Default::default() };
        let cage = settings.build(&[section(&low), section(&high)]).unwrap();
        // Four rings of 14 and two caps of 4 by 3 quads with 3 by 2 controls inside; four
        // corner columns over three layers and two rims of 14 edges, all fully sharp.
        assert_eq!((cage.points.len(), cage.faces.len()), (4 * 14 + 2 * 6, 3 * 14 + 2 * 12));
        assert_eq!(cage.edge_creases.len(), 4 * 3 + 2 * 14);
        assert!(cage.edge_creases.iter().all(|crease| crease.sharpness == 10.0));
        assert!(cage.vertex_creases.is_empty());
        // The first ring is the first section's outline, the last ring the last one's.
        assert_eq!(cage.points[0], Vec3::new(-20.0, -15.0, 0.0));
        let last = cage.points[42];
        assert!((last.x + 10.0).abs() < 1e-12 && (last.y + 5.0).abs() < 1e-12 && (last.z - 30.0).abs() < 1e-12, "{last:?}");
    }

    #[test]
    fn refusals_name_the_section_and_what_it_lacks() {
        let (low, high) = (rectangle(40.0, 30.0, 0.0), rectangle(20.0, 10.0, 30.0));
        let settings = LoftSettings::default();
        let refused = message(settings.build(&[section(&low)]));
        assert!(refused.contains("joins 2 to 32 sections, and 1 were given"), "{refused}");
        // A section of no chain, and one of two.
        let none = (low.0.clone(), Vec::new());
        assert!(
            message(settings.build(&[section(&low), section(&none)]))
                .contains("section 2 of a Form Loft is one closed loop, and these curves make 0 separate runs")
        );
        let twice = (low.0.clone(), vec![low.1[0].clone(), low.1[0].clone()]);
        assert!(
            message(settings.build(&[section(&twice), section(&high)]))
                .contains("section 1 of a Form Loft is one closed loop, and these curves make 2 separate runs")
        );
        let lost = (low.0.clone(), vec![chain(&[(0, true), (9, true)], true)]);
        assert!(message(settings.build(&[section(&high), section(&lost)])).contains("section 2 of the loft lost a source curve"));
        let open = (low.0.clone(), vec![chain(&[(0, true), (1, true), (2, false)], false)]);
        assert!(
            message(settings.build(&[section(&high), section(&open)]))
                .contains("section 2 of a Form Loft is one closed loop: these curves leave it open")
        );
        // A circle of eight chords read as one smooth piece has no corner, a rectangle four.
        let corner = |step: f64| {
            let (sin, cos) = cad_geom::det::sin_cos(step * std::f64::consts::FRAC_PI_4);
            [10.0 * cos, 10.0 * sin]
        };
        let octagon = (vec![edge("o", 30.0, &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 0.0].map(corner))], vec![chain(&[(0, true)], true)]);
        let smooth = BTreeMap::from([("o".to_owned(), vec![Piece { last: 8, tangents: [Vec3::Y, Vec3::Y] }])]);
        let circle = Section { pieces: &smooth, ..section(&octagon) };
        let refused = message(settings.build(&[section(&low), circle]));
        assert!(refused.contains("section 1 has 4 sharp corners and section 2 has 0") && refused.contains("raise the corner angle"), "{refused}");
        // As a polyline the octagon has eight.
        let refused = message(settings.build(&[section(&low), section(&octagon)]));
        assert!(refused.contains("section 2 has 8"), "{refused}");
        let few = LoftSettings { segments: 3, caps: false, ..Default::default() };
        assert!(
            message(few.build(&[section(&low), section(&high)]))
                .contains("section 1 has 4 sharp corners and each takes a segment: use at least 4 segments")
        );
        // Three sections at 0, 1 and 100 mm with two segments along the loft run back.
        let (near, far) = (rectangle(40.0, 30.0, 1.0), rectangle(40.0, 30.0, 100.0));
        let two = LoftSettings { layers: 2, caps: false, ..Default::default() };
        let refused = message(two.build(&[section(&low), section(&near), section(&far)]));
        assert!(refused.contains("too unevenly for 2 segments along the loft"), "{refused}");
        let one = LoftSettings { layers: 1, ..Default::default() };
        assert!(message(one.build(&[section(&low), section(&near), section(&far)])).contains("3 sections need at least 2 segments along the loft"));
        // Sections at 0, 100 and 50 mm: the loft would come back down through the second.
        let between = rectangle(40.0, 30.0, 50.0);
        let refused = message(settings.build(&[section(&low), section(&far), section(&between)]));
        assert!(refused.contains("the loft would turn back at section 2 and pass through it backwards"), "{refused}");
        assert!(settings.build(&[section(&low), section(&between), section(&far)]).is_ok());
        // Rectangles 40 by 30, 4 by 3, 4 by 3 and 40 by 30, 10 mm apart: between the small ones
        // the spline through 1, 0.1, 0.1 and 1 comes to 1.15 x 0.1 - 0.15 = -0.035 of the first.
        let small = |z: f64| rectangle(4.0, 3.0, z);
        let (second, third, fourth) = (small(10.0), small(20.0), rectangle(40.0, 30.0, 30.0));
        let refused = message(settings.build(&[section(&low), section(&second), section(&third), section(&fourth)]));
        assert!(refused.contains("the loft would fold through itself between sections 2 and 3"), "{refused}");
        let flat = rectangle(20.0, 10.0, 0.0);
        assert!(message(settings.build(&[section(&low), section(&flat)])).contains("sections 1 and 2 lie at the same place"));
        for wrong in [
            LoftSettings { segments: 2, ..Default::default() },
            LoftSettings { segments: 257, ..Default::default() },
            LoftSettings { layers: 0, ..Default::default() },
            LoftSettings { corner_angle: 0.5, ..Default::default() },
        ] {
            assert!(message(wrong.validate().map(|()| Cage::default())).contains("3 to 256 segments around the sections"));
            assert!(message(wrong.build(&[section(&low), section(&high)])).contains("3 to 256 segments around the sections"));
        }
        assert!(settings.validate().is_ok());
    }

    #[test]
    fn every_refusal_reads_in_the_words_of_the_loft() {
        let settings = LoftSettings { layers: 5, ..Default::default() };
        let message = |refused| settings.refusal(refused).to_string();
        let section = |refused| message(LoftRefused::Section(2, refused));
        for (refused, words) in [
            (Refused::Source, "section 3 has too many points for Form Loft"),
            (Refused::NotFlat, "section 3 of a Form Loft lies in one plane and encloses an area"),
            (Refused::MeetsItself, "section 3 crosses or touches itself"),
            (Refused::Tangled, "section 3 has too many sides beside one another"),
            (Refused::Crowded, "two neighbouring points of section 3 fall together: use fewer segments"),
            (Refused::Collapsed, "the points of section 3 fall in one line"),
            (Refused::InwardCorner, "end sections without a sharp corner that turns inward (section 3)"),
            (Refused::Cap, "section 3 cannot be closed with one grid of quads without folding"),
            (Refused::Settle, "section 3 makes no section for a Form Loft"),
        ] {
            assert!(section(refused).contains(words), "{refused:?}: {}", section(refused));
        }
        assert!(message(LoftRefused::Sections(33)).contains("joins 2 to 32 sections, and 33 were given"));
        assert!(message(LoftRefused::Coincident(1, 3)).contains("sections 2 and 4 lie at the same place, and the loft would turn back at section 3"));
        assert!(message(LoftRefused::Edgewise(0)).contains("section 1 lies along the loft rather than across it"));
        assert!(message(LoftRefused::Backward(1)).contains("the loft would turn back at section 2 and pass through it backwards"));
        assert!(message(LoftRefused::Touching(1)).contains("sections 2 and 3 meet"));
        assert!(message(LoftRefused::Uneven).contains("too unevenly for 5 segments along the loft"));
        assert!(message(LoftRefused::Folded(2)).contains("the loft would fold through itself between sections 3 and 4"));
    }

    /// A rail as a prepared source has it: one edge through `points`, and the open chain of it.
    fn rail(points: &[[f64; 3]]) -> (Vec<PathEdge>, Vec<Chain>) {
        let points = points.iter().map(|&[x, y, z]| Vec3::new(x, y, z)).collect();
        (vec![PathEdge { key: "rail".into(), points }], vec![chain(&[(0, true)], false)])
    }

    #[test]
    fn a_rail_carries_the_ring_between_two_rectangles_onto_itself() {
        // Rectangles 40 by 30 at heights 0 and 30 with eight segments around, two a side: the
        // corners and the middles of the sides, from the corner at (-20, -15). Two segments along
        // put one ring between them, at height 15.
        let (low, high) = (rectangle(40.0, 30.0, 0.0), rectangle(40.0, 30.0, 30.0));
        let settings = LoftSettings { segments: 8, layers: 2, caps: false, ..Default::default() };
        let plain = settings.build(&[section(&low), section(&high)]).unwrap();
        assert_eq!(settings.build_along(&[section(&low), section(&high)], &[]).unwrap(), plain);
        // The rail leaves the middle of the first side at (0, -15, 0), lies 3 further out at
        // height 15 and comes back onto the second rectangle.
        let bulged = rail(&[[0.0, -15.0, 0.0], [0.0, -18.0, 15.0], [0.0, -15.0, 30.0]]);
        let cage = settings.build_along(&[section(&low), section(&high)], &[section(&bulged)]).unwrap();
        assert_eq!((&cage.faces, &cage.edge_creases), (&plain.faces, &plain.edge_creases));
        assert_eq!(cage.points.len(), 3 * 8);
        // The rings on the sections stay.
        for index in (0..8).chain(16..24) {
            assert_eq!(cage.points[index], plain.points[index], "{index}");
        }
        let near = |a: Vec3, b: Vec3| (a.x - b.x).abs().max((a.y - b.y).abs()).max((a.z - b.z).abs()) < 1e-9;
        // Where the rail is, between two sharp columns, the surface is 16 of the control, 4 of
        // each of the four beside it and 1 of each of the four across its faces, over 36: it
        // passed (0, -15, 15) and now passes the rail's point.
        let on = |cage: &Cage| {
            let at = |ring: usize, station: usize| cage.points[ring * 8 + station];
            let beside = at(1, 0) + at(1, 2) + at(0, 1) + at(2, 1);
            let across = at(0, 0) + at(0, 2) + at(2, 0) + at(2, 2);
            (at(1, 1) * 16.0 + beside * 4.0 + across) * (1.0 / 36.0)
        };
        assert!(near(on(&plain), Vec3::new(0.0, -15.0, 15.0)), "{:?}", on(&plain));
        assert!(near(on(&cage), Vec3::new(0.0, -18.0, 15.0)), "{:?}", on(&cage));
        // Along a sharp column the surface is 4 of the control and 1 of each of the two beside
        // it along the column, over 6. One rail's pull eases out to nothing half-way round, four
        // stations off: the corners one station from it take 1 - (3 / 16 - 2 / 64) = 0.84375 of
        // the 3, 2.53125, and the far corners 0.15625 of it, 0.46875.
        let corner = |station: usize| (cage.points[station] + cage.points[8 + station] * 4.0 + cage.points[16 + station]) * (1.0 / 6.0);
        for (station, x, y) in [(0, -20.0, -17.531_25), (2, 20.0, -17.531_25), (4, 20.0, 14.531_25), (6, -20.0, 14.531_25)] {
            assert!(near(corner(station), Vec3::new(x, y, 15.0)), "corner {station}: {:?}", corner(station));
        }
    }

    #[test]
    fn refusals_name_the_rail_and_what_it_lacks() {
        let (low, high) = (rectangle(40.0, 30.0, 0.0), rectangle(40.0, 30.0, 30.0));
        let settings = LoftSettings { segments: 8, layers: 2, caps: false, ..Default::default() };
        let sections = [section(&low), section(&high)];
        let straight = rail(&[[0.0, -15.0, 0.0], [0.0, -15.0, 30.0]]);
        assert!(settings.build_along(&sections, &[section(&straight)]).is_ok());
        // A rail of no chain and of two, one whose chain names an edge it does not have, and nine.
        let none = (straight.0.clone(), Vec::new());
        let refused = message(settings.build_along(&sections, &[section(&straight), section(&none)]));
        assert!(refused.contains("rail 2 of a Form Loft is one open curve, and these curves make 0 separate runs"), "{refused}");
        let twice = (straight.0.clone(), vec![straight.1[0].clone(), straight.1[0].clone()]);
        let refused = message(settings.build_along(&sections, &[section(&twice)]));
        assert!(refused.contains("rail 1 of a Form Loft is one open curve, and these curves make 2 separate runs"), "{refused}");
        let lost = (straight.0.clone(), vec![chain(&[(0, true), (9, true)], false)]);
        assert!(message(settings.build_along(&sections, &[section(&lost)])).contains("rail 1 of the loft lost a source curve"));
        let nine = vec![section(&straight); 9];
        assert!(message(settings.build_along(&sections, &nine)).contains("Form Loft follows at most 8 rails, and 9 were given"));
        assert!(check_rails(8).is_ok());
        assert!(check_rails(9).unwrap_err().to_string().contains("at most 8 rails, and 9 were given"));
        // Half a millimetre outside the first rectangle, and stopping at height 20.
        let outside = rail(&[[0.0, -15.5, 0.0], [0.0, -15.0, 30.0]]);
        let refused = message(settings.build_along(&sections, &[section(&outside)]));
        assert!(refused.contains("rail 1 passes section 1 at 0.500 mm from its outline: a rail touches every section, within 0.01 mm"), "{refused}");
        let short = rail(&[[0.0, -15.0, 0.0], [0.0, -15.0, 20.0]]);
        let refused = message(settings.build_along(&sections, &[section(&straight), section(&short)]));
        let words =
            "rail 2 does not reach section 2, or crosses its plane more than 8 times: a rail touches every section, from the first to the last";
        assert!(refused.contains(words), "{refused}");
        // One segment along the loft leaves no ring between the two sections for a rail to
        // shape: two sections have one gap, which takes two. Without rails one is enough.
        let one = LoftSettings { layers: 1, ..settings.clone() };
        let refused = message(one.build_along(&sections, &[section(&straight)]));
        let words = "rails need at least two segments along the loft between each two sections: use at least 2 segments along the loft";
        assert!(refused.contains(words), "{refused}");
        assert!(one.build_along(&sections, &[]).is_ok());
        // Four segments around are the corners, and the ring between the sections runs straight
        // from corner to corner. Rails up the middles of the four sides each ask for a side:
        // straight, they ask for the loft as it is. With the one at y = -15 alone 2.01 outside
        // its side at height 15, that side comes out to y = -17.01 and the others stay. Along a
        // sharp column the surface is 4 of the control and 1 of each of the two beside it
        // along the column, over 6.
        let corners = LoftSettings { segments: 4, ..settings.clone() };
        let side = |x: f64, y: f64, out: f64| rail(&[[x, y, 0.0], [x, y - out, 15.0], [x, y, 30.0]]);
        let sides = [side(0.0, -15.0, 0.0), side(20.0, 0.0, 0.0), side(0.0, 15.0, 0.0), side(-20.0, 0.0, 0.0)];
        let four: Vec<Section> = sides.iter().map(section).collect();
        assert!(corners.build_along(&sections, &four).is_ok());
        let pulled = side(0.0, -15.0, 2.01);
        let four = [section(&pulled), section(&sides[1]), section(&sides[2]), section(&sides[3])];
        let cage = corners.build_along(&sections, &four).unwrap();
        let corner = |station: usize| (cage.points[station] + cage.points[4 + station] * 4.0 + cage.points[8 + station]) * (1.0 / 6.0);
        for (station, x, y) in [(0, -20.0, -17.01), (1, 20.0, -17.01), (2, 20.0, 15.0), (3, -20.0, 15.0)] {
            let off = corner(station) - Vec3::new(x, y, 15.0);
            assert!(off.x.abs().max(off.y.abs()).max(off.z.abs()) < 1e-9, "corner {station}: {:?}", corner(station));
        }
        // Two rails that both lie beyond the corner at (-20, -15) half-way up, one from the
        // side at y = -15 at (-22, -17) and one from the side at x = -20 at (-23, -18): on
        // the sections they touch two sides, but between them both have the corner for their
        // place, and one corner cannot go to both.
        let below = rail(&[[-10.0, -15.0, 0.0], [-22.0, -17.0, 15.0], [-10.0, -15.0, 30.0]]);
        let beside = rail(&[[-20.0, -7.5, 0.0], [-23.0, -18.0, 15.0], [-20.0, -7.5, 30.0]]);
        let refused = message(settings.build_along(&sections, &[section(&below), section(&beside)]));
        let words = "rails 1 and 2 lie less than one segment apart around the loft, on a section or where they pass between two: \
                     use more segments around the sections, or one rail there";
        assert!(refused.contains(words), "{refused}");
        // A rail that runs 1 along x in the plane of the ring at height 15.
        let level = rail(&[[0.0, -15.0, 0.0], [0.0, -17.0, 15.0], [1.0, -17.0, 15.0], [0.0, -15.0, 30.0]]);
        let refused = message(settings.build_along(&sections, &[section(&level)]));
        assert!(refused.contains("rail 1 runs across the loft between sections 1 and 2, along a ring of the cage"), "{refused}");
        // A rail that crosses the loft to 25 beyond its far side half-way up pulls the middle of
        // the near side 55 along y. The corner beside it takes 0.84375 of that, 46.4, and the
        // middle of the next side a half, 27.5: the corner, which lay 15 before that middle,
        // comes to lie 3.9 past it. The loft's own check refuses the fold, and the words point
        // at the rails; without rails they do not.
        let across = rail(&[[0.0, -15.0, 0.0], [0.0, 40.0, 15.0], [0.0, -15.0, 30.0]]);
        let refused = message(settings.build_along(&sections, &[section(&across)]));
        assert!(refused.contains("the loft would fold through itself between sections 1 and 2"), "{refused}");
        assert!(refused.contains("A rail that pulls the loft across itself does this too: check where the rails run"), "{refused}");
        let own = settings.refusal(LoftRefused::Folded(0)).to_string();
        assert!(own.contains("the loft would fold through itself between sections 1 and 2") && !own.contains("rail"), "{own}");
    }

    #[test]
    fn every_rail_refusal_reads_in_the_words_of_the_loft() {
        let settings = LoftSettings { layers: 5, ..Default::default() };
        let message = |refused| settings.refusal(refused).to_string();
        let layers = "rails need at least two segments along the loft between each two sections: use at least 14 segments along the loft";
        let turn = "between sections 2 and 3 the loft turns right round and faces back the way it came, and rails cannot be followed";
        let unmet = "the rails cannot all be followed between sections 2 and 3: \
                     the loft would pass rail 3 at 0.023 mm from it, and it follows its rails within 0.01 mm. \
                     Draw that rail closer to the loft there or, where other rails lie near it, further from them";
        for (refused, words) in [
            (LoftRefused::Rails(9), "Form Loft follows at most 8 rails, and 9 were given"),
            (LoftRefused::RailLayers(14), layers),
            (LoftRefused::RailsTurn(1), turn),
            (LoftRefused::Rail(1, Refused::Source), "rail 2 has too many points for Form Loft"),
            (LoftRefused::Rail(1, Refused::MeetsItself), "the curves of rail 2 do not join into one open curve"),
            (LoftRefused::RailClosed(0), "rail 1 closes on itself, and a rail is an open curve"),
            (LoftRefused::RailShort { rail: 0, section: 2 }, "rail 1 does not reach section 3"),
            (LoftRefused::RailMisses { rail: 2, section: 1, thousandths: 12_034 }, "rail 3 passes section 2 at 12.034 mm from its outline"),
            (LoftRefused::RailMisses { rail: 0, section: 0, thousandths: 11 }, "rail 1 passes section 1 at 0.011 mm from its outline"),
            (LoftRefused::RailOrder { rail: 0, section: 2 }, "rail 1 does not touch section 3 after section 2"),
            (LoftRefused::RailTurnsBack { rail: 1, section: 0 }, "rail 2 runs back along the loft between sections 1 and 2"),
            (LoftRefused::RailAlongRing { rail: 1, section: 0 }, "rail 2 runs across the loft between sections 1 and 2, along a ring of the cage"),
            (LoftRefused::RailsClose(0, 2), "rails 1 and 3 lie less than one segment apart around the loft"),
            (LoftRefused::RailsUnmet { rail: 2, section: 1, thousandths: 23 }, unmet),
            (LoftRefused::RailsUnmet { rail: 0, section: 0, thousandths: 1_500 }, "the loft would pass rail 1 at 1.500 mm from it"),
        ] {
            assert!(message(refused).contains(words), "{refused:?}: {}", message(refused));
        }
    }

    #[test]
    fn a_loft_takes_a_cage_of_at_most_1875_faces() {
        let (low, high) = (rectangle(40.0, 30.0, 0.0), rectangle(20.0, 10.0, 30.0));
        // Open ends: 125 by 15 is 1875 faces, 126 by 15 is 1890.
        let open = |segments, layers| LoftSettings { segments, layers, caps: false, ..Default::default() };
        assert_eq!(open(125, 15).build(&[section(&low), section(&high)]).unwrap().faces.len(), 1875);
        let refused = message(open(126, 15).validate().map(|()| Cage::default()));
        assert!(refused.contains("the sides of this loft have 1890 cage faces") && refused.contains("at most 1875"), "{refused}");
        assert!(message(open(126, 15).build(&[section(&low), section(&high)])).contains("1890 cage faces"));
        // Squares with closed ends and one layer: 116 segments are 29 a side, 116 faces round
        // and 29 by 29 at each end, 1798. 120 segments are 30 a side: 120 + 2 x 900 = 1920.
        let (small, large) = (rectangle(10.0, 10.0, 0.0), rectangle(20.0, 20.0, 10.0));
        let capped = |segments| LoftSettings { segments, layers: 1, ..Default::default() };
        assert_eq!(capped(116).build(&[section(&small), section(&large)]).unwrap().faces.len(), 1798);
        assert!(capped(120).validate().is_ok());
        let refused = message(capped(120).build(&[section(&small), section(&large)]));
        assert!(refused.contains("this loft has 1920 cage faces") && refused.contains("at most 1875"), "{refused}");
    }

    #[test]
    fn settings_save_every_value_and_read_missing_ones_as_the_defaults() {
        let settings = LoftSettings { segments: 8, layers: 4, corner_angle: 45.0, caps: false };
        let saved = serde_json::to_value(&settings).unwrap();
        assert_eq!(saved, serde_json::json!({"segments": 8, "layers": 4, "corner_angle": 45.0, "caps": false}));
        assert_eq!(serde_json::from_value::<LoftSettings>(saved).unwrap(), settings);
        let defaults: LoftSettings = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(defaults, LoftSettings { segments: 16, layers: 16, corner_angle: 30.0, caps: true });
        assert!(serde_json::from_value::<LoftSettings>(serde_json::json!({"distance": 5.0})).is_err());
    }
}
