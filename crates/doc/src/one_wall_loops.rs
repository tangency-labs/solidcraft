//! Which sketches of a design saved before keep a loop that one piece of a spline closes at a corner in one
//! wall ([`solidcraft_sketch::Sketch::one_wall_loops`], #45052).
//!
//! Such a loop is two walls that meet at the corner. 0.78.0 made one of it, `F2:side:s1`, and so did 0.77.0
//! and older of a whole spline drawn counterclockwise. Two walls are `F2:side:s1#1` and `F2:side:s1#2`: what
//! was on the one is lost, or on a half of it, and features that keep only a point take a half in silence.
//! Of a loop drawn clockwise 0.77.0 and older made some 300 flat strips, with numbers of their own.
//!
//! Every curve of an SVG or of a traced picture is a spline of one piece, thousands in a sketch, and hardly
//! one of them closes. So a sketch where none can is left out first, and what the others' splines are named
//! as is read once for all of them.

use std::collections::{BTreeSet, HashMap};

use solidcraft_sketch::CurveKind;

use crate::{Document, Feature, FeatureKind};

/// The names of the splines of `f`, a sketch, of which one piece may make a loop alone. Left out is a spline
/// that stays as it was drawn and of which no piece closes or crosses itself.
fn may_loop(f: &Feature) -> Vec<&str> {
    let FeatureKind::Sketch { sketch, .. } = &f.kind else { return Vec::new() };
    let stays = sketch.stays_as_drawn();
    let splines = sketch.curves.iter().enumerate().filter(|(_, c)| !c.construction && matches!(c.kind, CurveKind::Spline { .. }));
    splines.filter(|(i, _)| !stays || sketch.may_loop_alone(*i)).map(|(_, c)| c.id.as_str()).collect()
}

/// How a part of a design names the wall of a curve.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Naming {
    /// The feature that does; `None` for what the design holds besides its features.
    by: Option<u64>,
    /// The feature whose side it is, where that can be read.
    of: Option<u64>,
    /// By the number of a strip (`F2:side:s1#7`), not as one wall (`F2:side:s1`, alone or in the name of
    /// what was made on it).
    strip: bool,
}

/// How a design names the walls of some of its curves, read in one go over its text.
struct Named<'a> {
    of_curve: HashMap<&'a str, BTreeSet<Naming>>,
    /// The lengths of the curves' names: what may follow `:side:` is looked up at each.
    lengths: BTreeSet<usize>,
    /// The parts that can't be written, so can't be looked through.
    unwritten: BTreeSet<Option<u64>>,
}

impl<'a> Named<'a> {
    fn new(curves: impl IntoIterator<Item = &'a str>) -> Self {
        let of_curve: HashMap<_, _> = curves.into_iter().map(|curve| (curve, BTreeSet::new())).collect();
        let lengths = of_curve.keys().map(|curve| curve.len()).collect();
        Named { of_curve, lengths, unwritten: BTreeSet::new() }
    }

    /// Note each of the curves that `text`, a part of the design, names the side of.
    fn read(&mut self, by: Option<u64>, text: &str) {
        // Where the last place each curve was found at ends: the next one starts after it.
        let mut ends: HashMap<&str, usize> = HashMap::new();
        for (at, side) in text.match_indices("side:") {
            let Some(before) = text.get(..at).and_then(|before| before.strip_suffix(':')) else { continue };
            let from = at.saturating_add(side.len());
            for len in &self.lengths {
                let to = from.saturating_add(*len);
                let (Some(name), Some(after)) = (text.get(from..to), text.get(to..)) else { continue };
                let Some((&curve, _)) = self.of_curve.get_key_value(name) else { continue };
                if ends.get(curve).is_some_and(|end| before.len() < *end) {
                    continue;
                }
                ends.insert(curve, to);
                let mut next = after.chars();
                let strip = match (next.next(), next.next()) {
                    // Another curve (`s1` in `s12`).
                    (Some(c), _) if c.is_alphanumeric() || c == '_' => continue,
                    (Some('#'), Some(c)) => c.is_ascii_digit(),
                    _ => false,
                };
                let maker = before.trim_end_matches(|c: char| c.is_ascii_digit());
                let of = before.get(maker.len()..).filter(|_| maker.ends_with('F')).and_then(|id| id.parse().ok());
                if let Some(namings) = self.of_curve.get_mut(curve) {
                    namings.insert(Naming { by, of, strip });
                }
            }
        }
    }
}

/// How `doc` names the walls of the splines of `sketches`. Each part that can name one is written out as text
/// and read once.
fn named<'a>(doc: &Document, sketches: &[(u64, Vec<&'a str>)]) -> Named<'a> {
    let mut named = Named::new(sketches.iter().flat_map(|(_, curves)| curves.iter().copied()));
    // (an import names no wall, and its records are large; a sketch isn't asked how it names its own)
    let asked =
        |f: &&Feature| !matches!(f.kind, FeatureKind::Import { .. } | FeatureKind::MeshImport { .. }) && sketches.iter().any(|(id, _)| *id != f.id);
    let mut read = |by: Option<u64>, text: serde_json::Result<String>| match text {
        Ok(text) => named.read(by, &text),
        Err(_) => {
            named.unwritten.insert(by);
        }
    };
    for f in doc.features.iter().filter(asked) {
        read(Some(f.id), serde_json::to_string(f));
    }
    let mut rest = doc.clone();
    rest.features = Default::default();
    read(None, serde_json::to_string(&rest));
    named
}

/// Mark the sketches of `doc`, just read from a design from before, that keep such loops in one wall: each
/// where one piece of a spline may make one, but for one whose wall the design knows only by the numbers of
/// its strips.
pub(crate) fn mark(doc: &mut Document) {
    for id in keep_one_wall(doc) {
        if let Some(FeatureKind::Sketch { sketch, .. }) = doc.feature_mut(id).map(|f| &mut f.kind) {
            sketch.one_wall_loops = true;
        }
    }
}

/// The sketches [`mark`] marks.
fn keep_one_wall(doc: &Document) -> Vec<u64> {
    let sketches: Vec<(u64, Vec<&str>)> = doc.features.iter().map(|f| (f.id, may_loop(f))).filter(|(_, curves)| !curves.is_empty()).collect();
    if sketches.is_empty() {
        return Vec::new();
    }
    let named = named(doc, &sketches);
    // The sketches each feature that a wall is named after is made of.
    let makers: BTreeSet<u64> = named.of_curve.values().flatten().filter_map(|naming| naming.of).collect();
    let mut made_of: HashMap<u64, Vec<u64>> = HashMap::new();
    for f in doc.features.iter().filter(|f| makers.contains(&f.id)) {
        made_of.entry(f.id).or_insert_with(|| f.kind.input_sketches());
    }
    sketches.iter().filter(|(id, curves)| !was_strips(*id, curves, &named, &made_of)).map(|(id, _)| *id).collect()
}

/// Whether the design names walls of the splines `curves` of `sketch` by the numbers of strips, and none as
/// one wall. What can't be read counts as one wall.
fn was_strips(sketch: u64, curves: &[&str], named: &Named, made_of: &HashMap<u64, Vec<u64>>) -> bool {
    if named.unwritten.iter().any(|by| *by != Some(sketch)) {
        return false;
    }
    let mut strips = false;
    for naming in curves.iter().filter_map(|curve| named.of_curve.get(curve)).flatten().filter(|naming| naming.by != Some(sketch)) {
        let maker = naming.of.and_then(|id| made_of.get(&id));
        match maker.map(|sketches| sketches.contains(&sketch)) {
            Some(true) if naming.strip => strips = true,
            Some(true) => return false,
            None if !naming.strip => return false,
            _ => {}
        }
    }
    strips
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use solidcraft_sketch::Sketch;

    /// The search [`Named::read`] took the place of, which went through all of the text for each curve: the
    /// features whose side `curve` is named as one wall, and by the number of a strip.
    fn searched(text: &str, curve: &str) -> BTreeSet<(Option<u64>, bool)> {
        let mut out = BTreeSet::new();
        let side = format!(":side:{curve}");
        for (at, _) in text.match_indices(&side) {
            let after = text.get(at.saturating_add(side.len())..).unwrap_or_default();
            let before = text.get(..at).unwrap_or_default();
            let maker = before.trim_end_matches(|c: char| c.is_ascii_digit());
            let id = before.get(maker.len()..).filter(|_| maker.ends_with('F')).and_then(|id| id.parse().ok());
            let mut next = after.chars();
            match (next.next(), next.next()) {
                (Some(c), _) if c.is_alphanumeric() || c == '_' => {}
                (Some('#'), Some(c)) if c.is_ascii_digit() => {
                    out.insert((id, true));
                }
                _ => {
                    out.insert((id, false));
                }
            }
        }
        out
    }

    /// What [`keep_one_wall`] answered with that search, for the sketches it asks about.
    fn searched_sketches(doc: &Document) -> Vec<u64> {
        let was_strips = |sketch: u64, curves: &[&str]| {
            let imported = |f: &Feature| matches!(f.kind, FeatureKind::Import { .. } | FeatureKind::MeshImport { .. });
            let beside = doc.features.iter().filter(|f| f.id != sketch && !imported(f));
            let mut texts: Vec<String> = beside.map(|f| serde_json::to_string(f).unwrap()).collect();
            let mut rest = doc.clone();
            rest.features = Default::default();
            texts.push(serde_json::to_string(&rest).unwrap());
            let made_of_it = |id: u64| doc.feature(id).is_some_and(|f| f.kind.input_sketches().contains(&sketch));
            let mut strips = false;
            for (id, strip) in curves.iter().flat_map(|curve| texts.iter().flat_map(|text| searched(text, curve))) {
                if !strip && id.is_none_or(|id| doc.feature(id).is_none() || made_of_it(id)) {
                    return false;
                }
                strips |= strip && id.is_some_and(made_of_it);
            }
            strips
        };
        let asked = doc.features.iter().map(|f| (f.id, may_loop(f))).filter(|(_, curves)| !curves.is_empty());
        asked.filter(|(id, curves)| !was_strips(*id, curves)).map(|(id, _)| id).collect()
    }

    /// What `text` names each of `curves` as, by [`Named::read`].
    fn read<'a>(text: &str, curves: &[&'a str]) -> HashMap<&'a str, BTreeSet<(Option<u64>, bool)>> {
        let mut named = Named::new(curves.iter().copied());
        named.read(None, text);
        named.of_curve.into_iter().map(|(curve, namings)| (curve, namings.into_iter().map(|n| (n.of, n.strip)).collect())).collect()
    }

    /// Numbers below the one asked for, the same in every run.
    fn numbers() -> impl FnMut(usize) -> usize {
        let mut seed = 45301_u64;
        move |below| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            usize::try_from(seed >> 33).unwrap() % below
        }
    }

    /// Curves' names: as a sketch gives them, and as a design from elsewhere may have them. Some hold others,
    /// some what follows a name, some what is written with a `\`, some `:side:` itself.
    const CURVES: [&str; 28] = [
        "s1", "s2", "s12", "s1_a", "s", "1", "", "s1#1", "s1#", "s1~2", "s1|F2", "s 1", "s-1", "s1.2", "s1\"", "\"s1", "s\\1", "s1\\", "s1\n", "é",
        "sé", "曲線1", "曲", "a:", "side:s1", "side:", "a:side:a", ":side:s1",
    ];

    /// `parts` pieces of text put together: names of sides, what stands before and after them, and parts of these.
    fn text(random: &mut impl FnMut(usize) -> usize, parts: usize) -> String {
        const PARTS: [&str; 34] = [
            "F2:side:",
            "F2:side:",
            "F3:side:",
            "F4:side:",
            "F5:side:",
            "F12:side:",
            "F99:side:",
            "F:side:",
            "x:side:",
            ":side:",
            "side:",
            ":side",
            ":",
            "F",
            "2",
            "#1",
            "#7",
            "#",
            "#[F3:+x]",
            "@F10.1",
            "~2",
            "|",
            "|F2:top",
            "_",
            "é",
            "線",
            "\"",
            "\\",
            "\\\"",
            "\n",
            " ",
            "(",
            ")",
            "F99999999999999999999:side:",
        ];
        let mut out = String::new();
        for _ in 0..parts {
            out.push_str(PARTS[random(PARTS.len())]);
            if random(3) > 0 {
                out.push_str(CURVES[random(CURVES.len())]);
            }
        }
        out
    }

    #[test]
    fn a_name_is_of_the_one_wall_or_of_a_strip() {
        let (one, strip) = ((Some(2), false), (Some(2), true));
        for (text, want) in [
            ("F2:side:s1", vec![one]),
            ("F2:side:s1|F2:top", vec![one]),
            ("F5:blend(F2:side:s1|F2:top)", vec![one]),
            ("F2:side:s1@F10.1", vec![one]),
            ("F2:side:s1#[F3:+x]", vec![one]),
            ("F2:side:s1~2", vec![one]),
            ("F2:side:s1#1|F2:side:s1#296", vec![strip]),
            ("F12:side:s1#3", vec![(Some(12), true)]),
            ("x:side:s1", vec![(None, false)]),
            ("F2:side:s1#1 F2:side:s1", vec![one, strip]),
            ("F2:side:s12", vec![]),
            ("F2:side:s1_a", vec![]),
            ("F2:top", vec![]),
            ("", vec![]),
        ] {
            assert_eq!(read(text, &["s1", "s2"])["s1"], BTreeSet::from_iter(want), "{text}");
        }
        // Each curve of one that holds the other's name.
        let both = read("F2:side:s12#3|F2:side:s1", &["s1", "s12"]);
        assert_eq!((&both["s1"], &both["s12"]), (&BTreeSet::from([one]), &BTreeSet::from([strip])));
    }

    /// One go over a text finds of every curve what a search for that curve finds, for any names.
    #[test]
    fn one_reading_finds_what_a_search_for_each_curve_finds() {
        let mut random = numbers();
        let (mut as_one, mut strips) = (0, 0);
        for _ in 0..20_000 {
            let parts = 1 + random(8);
            let text = text(&mut random, parts);
            for (curve, found) in read(&text, &CURVES) {
                assert_eq!(found, searched(&text, curve), "{curve:?} in {text:?}");
                strips += found.iter().filter(|(_, strip)| *strip).count();
                as_one += found.iter().filter(|(_, strip)| !strip).count();
            }
        }
        assert!(as_one > 10_000 && strips > 1_000, "{as_one} as one wall, {strips} by a strip");
    }

    /// A sketch with a spline of `points` for each of `curves`, named so.
    fn sketch_of(curves: &[&str], points: &[(f64, f64)]) -> Sketch {
        let mut sketch = Sketch::new();
        for name in curves {
            let pts: Vec<usize> = points.iter().map(|&(x, y)| sketch.add_point(cad_values::Vec2::new(x, y), None).unwrap()).collect();
            let degree = u8::try_from(pts.len() - 1).unwrap();
            let kind = CurveKind::Spline { pts, control: true, degree, periodic: false, nurbs: None, handles: Vec::new() };
            let at = sketch.add_curve(kind, None).unwrap();
            sketch.curves[at].id = (*name).to_string();
        }
        sketch
    }

    const DROP: [(f64, f64); 4] = [(100.0, 0.0), (160.0, 50.0), (160.0, 0.0), (100.0, 0.0)];
    const OPEN: [(f64, f64); 4] = [(100.0, 0.0), (160.0, 50.0), (160.0, 0.0), (120.0, 0.0)];
    const CROSSING: [(f64, f64); 4] = [(0.0, 0.0), (80.0, 40.0), (-50.0, 40.0), (30.0, 0.0)];

    fn sketch(id: u64, sketch: &Sketch) -> Value {
        json!({"id": id, "name": format!("S{id}"), "type": "sketch", "plane": {"type": "origin", "name": "XY"}, "sketch": sketch})
    }

    fn extrude(id: u64, of: u64, faces: &[String]) -> Value {
        let extent = json!({"distance": "10", "convention": "total_distance", "direction": "positive"});
        json!({"id": id, "name": format!("E{id}"), "type": "extrude", "sketch": of, "profiles": {"type": "all"}, "extent": extent,
            "operation": "new_body", "face_names": faces})
    }

    fn design(name: &str, features: &[Value]) -> Document {
        let mut doc = Document::new(name);
        doc.features = features.iter().map(|f| serde_json::from_value::<Feature>(f.clone()).unwrap()).collect();
        doc
    }

    /// The same sketches are marked as with that search, in designs with any names in their features and
    /// beside them.
    #[test]
    fn the_same_sketches_keep_one_wall_as_with_a_search_for_each_curve() {
        let mut random = numbers();
        let (mut kept, mut cut) = (0, 0);
        for _ in 0..2_000 {
            let mut features = Vec::new();
            for id in 1..=3 {
                let count = 1 + random(4);
                let curves: BTreeSet<&str> = (0..count).map(|_| CURVES[random(CURVES.len())]).collect();
                features.push(sketch(id, &sketch_of(&Vec::from_iter(curves), &DROP)));
            }
            for id in 4..=6 {
                let mut faces = Vec::new();
                for _ in 0..random(4) {
                    // Mostly a strip of a sketch's own spline, so that some design has nothing else.
                    let strip = format!("F{}:side:{}#{}", 4 + random(3), CURVES[random(3)], 1 + random(9));
                    faces.push(if random(8) > 0 { strip } else { text(&mut random, 2) });
                }
                features.push(extrude(id, 1 + u64::try_from(random(3)).unwrap(), &faces));
            }
            let beside = if random(6) == 0 { text(&mut random, 2) } else { "Design".to_string() };
            let doc = design(&beside, &features);
            let marked = keep_one_wall(&doc);
            assert_eq!(marked, searched_sketches(&doc), "{features:?} {beside:?}");
            kept += marked.len();
            cut += 3 - marked.len();
        }
        assert!(kept > 500 && cut > 100, "{kept} keep one wall, {cut} don't");
    }

    /// A sketch that names a side of its own curve says nothing of it, in a design with another sketch or
    /// without, and another sketch that does counts.
    #[test]
    fn a_sketch_is_not_asked_about_its_own_curves() {
        let strip = [String::from("F4:side:s1#1")];
        let mut own = sketch(1, &sketch_of(&["s1"], &DROP));
        own["face_names"] = json!(["F4:side:s1"]);
        assert_eq!(keep_one_wall(&design("D", &[own.clone(), extrude(4, 1, &strip)])), [0_u64; 0]);
        let mut other = sketch(2, &sketch_of(&["s7"], &DROP));
        assert_eq!(keep_one_wall(&design("D", &[own.clone(), other.clone(), extrude(4, 1, &strip)])), [2]);
        other["face_names"] = json!(["F4:side:s1"]);
        assert_eq!(keep_one_wall(&design("D", &[own, other, extrude(4, 1, &strip)])), [1, 2]);
    }

    /// A loop one span of a longer spline makes is kept too. What the design has on the wall of another spline,
    /// which makes none, doesn't count.
    #[test]
    fn a_loop_within_a_spline_of_two_spans_keeps_its_wall() {
        let two_spans = |first: [(f64, f64); 4]| {
            // The first span is `first` where the spline of these five points is cut in its middle.
            let [a, b, c, d] = first;
            let third = (2.0 * c.0 - b.0, 2.0 * c.1 - b.1);
            let fourth = (4.0 * d.0 - b.0 - 2.0 * third.0, 4.0 * d.1 - b.1 - 2.0 * third.1);
            let mut sketch = sketch_of(&["s1"], &[a, b, third, fourth, (500.0, -300.0)]);
            if let CurveKind::Spline { degree, .. } = &mut sketch.curves[0].kind {
                *degree = 3;
            }
            sketch
        };
        let kept = |sk: &Sketch, on: &str| keep_one_wall(&design("D", &[sketch(1, sk), extrude(4, 1, &[on.into()])]));
        assert_eq!(kept(&two_spans(CROSSING), "F4:side:s1"), [1]);
        assert_eq!(kept(&two_spans(CROSSING), "F4:side:s1#1"), [0_u64; 0]);
        assert_eq!(kept(&two_spans([(0.0, 0.0), (10.0, 20.0), (20.0, 20.0), (30.0, 0.0)]), "F4:side:s1"), [0_u64; 0]);
        let mut beside_open = sketch_of(&["s1"], &DROP);
        let from = beside_open.points.len();
        for p in OPEN {
            beside_open.add_point(cad_values::Vec2::new(p.0, p.1), None).unwrap();
        }
        let kind = CurveKind::Spline { pts: (from..from + 4).collect(), control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() };
        beside_open.add_curve(kind, Some("s2")).unwrap();
        assert_eq!(kept(&beside_open, "F4:side:s1#1|F4:side:s2"), [0_u64; 0]);
        assert_eq!(kept(&beside_open, "F4:side:s1|F4:side:s2"), [1]);
    }

    /// A sketch whose splines are all open and don't cross themselves has no loop to keep in one wall, and is
    /// left out. Not where one closes or crosses itself, or could once the sketch is solved.
    #[test]
    fn a_sketch_of_open_splines_is_left_out() {
        let marked = |sk: &Sketch| {
            let mut doc = design("D", &[sketch(1, sk), extrude(4, 1, &[String::from("F4:side:s1")])]);
            mark(&mut doc);
            matches!(&doc.features[0].kind, FeatureKind::Sketch { sketch, .. } if sketch.one_wall_loops)
        };
        let open = sketch_of(&["s1", "s2"], &OPEN);
        assert!(!marked(&open));
        assert!(marked(&sketch_of(&["s1"], &DROP)) && marked(&sketch_of(&["s1"], &CROSSING)));
        let mut one_of_many = open.clone();
        one_of_many.curves.push(sketch_of(&["s3"], &OPEN).curves[0].clone());
        let ends = [1, 2, 3, 1];
        if let CurveKind::Spline { pts, .. } = &mut one_of_many.curves.last_mut().unwrap().kind {
            pts.copy_from_slice(&ends);
        }
        assert!(marked(&one_of_many));
        let mut held = open.clone();
        held.add_constraint(solidcraft_sketch::ConstraintKind::Coincident { p: 1, q: 0 }, None).unwrap();
        assert!(marked(&held), "a constraint can move it");
        let mut placed = open;
        placed.points[1].exprs = Some(Box::new(solidcraft_sketch::PointExprs { x: Some("w".into()), y: None }));
        assert!(marked(&placed), "a parameter can move it");
    }
}
