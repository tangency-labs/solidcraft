//! `locate_in` reads the wanted name once per search, not once per face of every body, and compares
//! it with the faces of the bodies it can be on only: parity with the loop that read it for each
//! face of every body, and the counts.

use std::collections::BTreeSet;

use super::*;
use crate::history_names::FaceInfo;
use crate::naming::NameCell;
use crate::persistent_name::{FACE_PARSES, FaceName};

/// `locate_in` as it was: `history_names::matches` reads the wanted name for every face.
fn locate_in_old<'a>(bodies: impl Iterator<Item = (usize, &'a ModelBody)> + Clone, name: &str, pick: Option<Vec3>) -> Result<FaceHit, Miss> {
    if legacy_name(name).is_some() {
        return Err(Miss::Gone);
    }
    let p = pick.unwrap_or(Vec3::ZERO);
    let mut best: Option<(Match, Vec<(usize, &ModelBody, usize)>)> = None;
    let mut stem: Vec<(usize, &ModelBody, usize)> = Vec::new();
    for (bi, b) in bodies.clone() {
        let names = naming::names(b);
        for face in 0..names.faces.len() {
            match crate::history_names::matches(&names, face, name) {
                Some(level) if exactly(level) => keep_best(&mut best, level, (bi, b, face)),
                Some(Match::Stem) if best.is_none() => stem.push((bi, b, face)),
                _ => {}
            }
        }
    }
    let found = |(body, b, face): (usize, &ModelBody, usize)| {
        let (distance, point) = nearest_on_face(b, face, p)?;
        Some(FaceHit { body, face, point, verified: naming::names(b).verified(face), on_point: distance <= (b.body.size() * 1e-3).max(1e-3) })
    };
    let Some((level, faces)) = best else {
        return resuffixed_face(&stem, name, pick, found).map_or_else(|| recover_numbered_sphere_face(bodies, name, pick), Ok);
    };
    if let [one] = faces.as_slice() {
        return found(*one).ok_or(Miss::Gone);
    }
    // The very face on several bodies (a body and its copies, whose faces keep their names): the
    // one the reference's point lies on. Pieces of one face on one body are never told apart by
    // a point: the pieces of one stem can be pieces of several faces (a copy of the source ends
    // on the same stop face), and a pick an edit moved onto another copy's piece would silently
    // choose that piece. Such a stored name asks for a reselection.
    let mut bodies: Vec<usize> = faces.iter().map(|(bi, _, _)| *bi).collect();
    bodies.dedup();
    if level == Match::Piece
        && let [only] = bodies.as_slice()
        && let Some((_, b, _)) = faces.first()
        && let Some(p) = pick
    {
        // Pieces of one face on one body: the piece a design saved before #18481 told apart by
        // neighbours whose qualifier it lost since (#20027).
        let names = naming::names(b);
        let pieces: Vec<usize> = faces.iter().map(|(_, _, f)| *f).collect();
        if let Some((face, point)) = unqualified_piece(b, &names, &pieces, name, p) {
            return Ok(FaceHit { body: *only, face, point, verified: names.verified(face), on_point: true });
        }
        // A numbered piece whose qualifier lost bounds while its number still ranks the tied
        // pieces of its stem is the piece of that number, which is what the stored name saved.
        // The saved point is not consulted here: an edit can move another piece to where this
        // one was picked (a respaced pattern puts another wall at the old place).
        let ranked: Vec<usize> = pieces.iter().copied().filter(|&face| crate::history_names::rank_kept(&names, face, name)).collect();
        if let [face] = ranked.as_slice() {
            let (distance, point) = nearest_on_face(b, *face, p).ok_or(Miss::Gone)?;
            return Ok(FaceHit {
                body: *only,
                face: *face,
                point,
                verified: names.verified(*face),
                on_point: distance <= (b.body.size() * 1e-3).max(1e-3),
            });
        }
        // A name stored when the face was one face now matches a piece of every copy that ended
        // on the same stop face: the pieces of one stem can be pieces of several faces, so a name
        // saved after this asks for a reselection — no stored point can say which face it meant.
        // A name saved before any copy split the face (the plain way) still means the one piece
        // its saved point lies on, the face the build that saved it picked there.
        if PLAIN_FACE_NAMES.with(|c| c.get()) && p.is_finite() {
            let tolerance = saved_point_tolerance(b);
            let mut on = None;
            for face in pieces {
                if let Some(point) = b.body.point_lies_on_face(face, p, tolerance).map_err(|_| Miss::Several)? {
                    if on.is_some() {
                        return Err(Miss::Several);
                    }
                    on = Some((face, point));
                }
            }
            if let Some((face, point)) = on {
                return Ok(FaceHit { body: *only, face, point, verified: names.verified(face), on_point: true });
            }
        }
        return Err(Miss::Several);
    }
    if level != Match::Exact || bodies.len() < faces.len() || pick.is_none() {
        return Err(Miss::Several);
    }
    let mut on = faces.into_iter().filter_map(found).filter(|hit| hit.on_point);
    match (on.next(), on.next()) {
        (Some(hit), None) => Ok(hit),
        _ => Err(Miss::Several),
    }
}

fn parses() -> usize {
    FACE_PARSES.with(|c| c.get())
}

/// A body of a box's six faces carrying `faces` as their names.
fn named_body(label: &str, faces: &[&str]) -> ModelBody {
    let solid = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 6., 4.)).unwrap();
    let mut body = ModelBody::new(label.into(), solid, 1);
    body.names = NameCell::known(Arc::new(faces.iter().map(|f| f.to_string()).collect()));
    body
}

/// How a result reads, to the last bit of the point.
fn shown(r: Result<FaceHit, Miss>) -> String {
    format!("{r:?}")
}

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn below(&mut self, n: usize) -> usize {
        self.next() as usize % n
    }
    fn coord(&mut self) -> f64 {
        [0., 1., 5., -3., 10., 2.5, 1e-9, 1e300, f64::NAN, f64::INFINITY][self.below(10)]
    }
}

const POOL: [&str; 17] = [
    "F1:top",
    "F1:top#[F2:side:l1]",
    "F1:top#[F2:side:l2]",
    "F1:top#2",
    "F2:side:l1",
    "F2:side:l2",
    "F2:side:l3",
    "F2:side:l4",
    "F2:side",
    "F5:blend(F2:side:l1|F2:top)",
    "F5:blend:F2:side:l1|F2:top",
    "F5:inner:F2:side:l1",
    "F5:inner(F2:side:l1)",
    "F3:face:1",
    "F7:side:l1@F9.1",
    "F7:side:l1",
    "F4:bottom",
];

const WANTED: [&str; 24] = [
    "F1:top",
    "F1:top#[F2:side:l1]",
    "F1:top#[F2:side:l9]",
    "F1:top#2",
    "F2:side:l1",
    "F2:side:l4",
    "F2:side",
    "F2:",
    "F5:blend(F2:side:l1|F2:top)",
    "F5:blend:F2:side:l1|F2:top",
    "F5:blend:F2:side:l9|F2:top",
    "F5:inner:F2:side:l1",
    "F5:inner(F2:side:l1)",
    "F5:blend(",
    "F3:face:1",
    "F7:side:l1@F9.1",
    "F7:side:l1",
    "F7:side:l1@F9.2",
    "F4:bottom",
    "",
    "#[",
    ":::((",
    "F99:nothing",
    "\u{e9}\u{fc}",
];

#[test]
fn locate_in_agrees_with_the_loop_that_read_the_name_for_each_face() {
    let mut rng = Lcg(27_895);
    let mut found = 0;
    for _ in 0..400 {
        let count = 1 + rng.below(4);
        let bodies: Vec<ModelBody> = (0..count)
            .map(|i| {
                let faces: Vec<&str> = (0..6).map(|_| POOL[rng.below(POOL.len())]).collect();
                named_body(&format!("B{i}"), &faces)
            })
            .collect();
        let mut names: Vec<String> = WANTED.iter().map(|s| s.to_string()).collect();
        names.push(format!("{LEGACY_MARK}x"));
        for name in &names {
            let pick = match rng.below(3) {
                0 => None,
                _ => Some(Vec3::new(rng.coord(), rng.coord(), rng.coord())),
            };
            let now = shown(locate_in(bodies.iter().enumerate(), name, pick));
            let then = shown(locate_in_old(bodies.iter().enumerate(), name, pick));
            assert_eq!(now, then, "name {name:?}, pick {pick:?}");
            if now.starts_with("Ok") {
                found += 1;
            }
        }
    }
    assert!(found > 100, "the cases must reach hits too: {found}");
}

#[test]
fn matches_is_matches_read_of_the_parsed_name_even_when_it_does_not_parse() {
    let mut rng = Lcg(77);
    for _ in 0..200 {
        let faces: Vec<String> = (0..6).map(|_| POOL[rng.below(POOL.len())].to_string()).collect();
        let info: Vec<FaceInfo> = (0..6)
            .map(|_| FaceInfo {
                aliases: vec![WANTED[rng.below(WANTED.len())].into()],
                synonyms: vec![WANTED[rng.below(WANTED.len())].into()],
                former: Some(WANTED[rng.below(WANTED.len())].into()),
                ..FaceInfo::default()
            })
            .collect();
        let names = Names::new(faces, if rng.below(2) == 0 { info } else { Vec::new() });
        for name in WANTED {
            let wanted = FaceName::parse(name).ok();
            for face in 0..8 {
                let a = crate::history_names::matches(&names, face, name);
                let b = crate::history_names::matches_read(&names, face, name, wanted.as_ref());
                assert_eq!(a, b, "face {face}, name {name:?}");
            }
        }
    }
    assert!(WANTED.iter().any(|n| FaceName::parse(n).is_err()), "some wanted names must not parse");
}

/// A feature's name is compared with the faces of the bodies that feature named a face of, and
/// with no other: in a large design, a name that finds nothing was compared with every face of it.
#[test]
fn a_name_is_compared_with_the_faces_of_its_features_bodies() {
    let compared = || crate::history_names::COMPARED.with(|n| n.get());
    let mut bodies = plain_bodies(50, 6);
    let mut info = vec![FaceInfo::default(); 6];
    info[0].synonyms.push("F90:top".into());
    info[1].aliases.push("F91:top".into());
    info[2].former = Some("F92:top".into());
    let faces = naming::names(&bodies[3]).faces.to_vec();
    bodies[3].names = NameCell::saved(Arc::new(Names::new(faces, info)), None);
    let pick = Some(Vec3::new(1., 1., 1.));
    for (name, faces) in [
        ("F20:side:l2", 6),
        ("F20:side:l2#[F20:side:l1]", 6),
        ("F20:end", 6),
        ("F99:link:1b02716a67587f54", 0),
        ("F90:top", 6),
        ("F91:top", 6),
        ("F92:top", 6),
        ("B3:face:1", 50 * 6),
    ] {
        let before = compared();
        let now = shown(locate_in(bodies.iter().enumerate(), name, pick));
        assert_eq!(compared() - before, faces, "{name}");
        assert_eq!(now, shown(locate_in_old(bodies.iter().enumerate(), name, pick)), "{name}");
    }
}

/// The names faces answer to besides their own, and the pieces, blends and copies of a face, are
/// found as by the loop over every face, whatever feature each name is of.
#[test]
fn the_bodies_left_out_have_no_face_that_matches() {
    let mut rng = Lcg(30_458);
    let mut found = 0;
    for _ in 0..2000 {
        let faces: Vec<String> = (0..4).map(|_| POOL[rng.below(POOL.len())].to_string()).collect();
        let mut some = |n: usize| -> Vec<String> { (0..rng.below(n)).map(|_| WANTED[rng.below(WANTED.len())].into()).collect() };
        let info = (0..4).map(|_| FaceInfo { aliases: some(2), synonyms: some(2), former: some(2).pop(), ..FaceInfo::default() }).collect();
        let names = Names::new(faces, info);
        for name in POOL.iter().chain(&WANTED) {
            let any = (0..4).any(|face| crate::history_names::matches(&names, face, name).is_some());
            found += usize::from(any);
            let maker = crate::persistent_name::made_by(name);
            assert!(!any || maker.is_none_or(|maker| names.answers_to(maker)), "{name:?} in {names:?}");
        }
    }
    assert!(found > 1000, "the cases must reach matches too: {found}");
}

/// Faces of `bodies` bodies, none of them blend or inner, so only the wanted name is read.
fn plain_bodies(bodies: usize, faces: usize) -> Vec<ModelBody> {
    (0..bodies)
        .map(|j| {
            let names: Vec<String> = (0..faces).map(|i| format!("F{}:side:l{}", j + 1, i + 1)).collect();
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            named_body(&format!("B{j}"), &refs)
        })
        .collect()
}

#[test]
fn a_search_reads_the_wanted_name_once() {
    let bodies = plain_bodies(8, 6);
    for pick in [Some(Vec3::new(1., 1., 1.)), None] {
        let before = parses();
        let now = shown(locate_in(bodies.iter().enumerate(), "F3:side:l2", pick));
        assert_eq!(parses() - before, 1);
        let before = parses();
        let then = shown(locate_in_old(bodies.iter().enumerate(), "F3:side:l2", pick));
        assert_eq!(parses() - before, 8 * 6, "the old loop read it for each of the 48 faces");
        assert_eq!(now, then);
    }
    // Names that find nothing, or do not read, find the same (what follows a miss may read names).
    for name in ["F99:side:l1", "F3:side", "#[", ""] {
        let now = shown(locate_in(bodies.iter().enumerate(), name, None));
        assert_eq!(now, shown(locate_in_old(bodies.iter().enumerate(), name, None)), "{name:?}");
    }
}

/// Counts of reads of the wanted name, before and after, for `searches` searches among bodies of
/// `faces` faces. The names are all different, so each search finds the face of one body.
fn counts(bodies: usize, faces: usize, searches: usize) -> (usize, usize) {
    let all = plain_bodies(bodies, faces);
    let (mut old, mut new) = (0, 0);
    for t in 0..searches {
        let name = format!("F{}:side:l{}", (t * 25) % bodies + 1, t % 6 + 1);
        let pick = Some(Vec3::new(1., 1., 1.));
        let before = parses();
        let now = shown(locate_in(all.iter().enumerate(), &name, pick));
        new += parses() - before;
        let before = parses();
        let then = shown(locate_in_old(all.iter().enumerate(), &name, pick));
        old += parses() - before;
        assert_eq!(now, then, "{name}");
        assert!(now.starts_with("Ok"), "{name}: {now}");
    }
    (old, new)
}

/// How an edge's or corner's name reads on `b` with and without the skip, which must be the same;
/// `true` when it finds one.
fn same_either_way(b: &ModelBody, name: &str, near: Vec3, corner: bool) -> bool {
    let ask = |skip: bool| {
        if corner {
            format!("{:?}", locate_vertex_as(b, name, near, skip))
        } else {
            // As an edge, and as the line it lies on.
            format!("{:?}", [false, true].map(|line_only| locate_edge_for(b, name, near, line_only, skip)))
        }
    };
    let (now, then) = (ask(true), ask(false));
    assert_eq!(now, then, "`{name}` at {near:?} on `{}` with {:?}", b.name, naming::names(b));
    now.contains("Ok(")
}

/// Whether the name `name` is left out of `b` without a look at its edges or corners.
fn left_out(b: &ModelBody, name: &str, corner: bool) -> bool {
    let faces = naming::names(b);
    if corner { no_corner_answers_to(&faces, name, &parse_vertex_wanted(name).0) } else { no_edge_answers_to(&faces, strip_edge_number(name)) }
}

/// `name` as builds before wrote it, its blends and inner walls with a colon.
fn in_older_form(name: &str) -> String {
    let mut out = name.to_string();
    for role in ["blend", "inner"] {
        while let Some((before, rest)) = out.split_once(&format!(":{role}(")).map(|(a, b)| (a.to_string(), b.to_string())) {
            out = format!("{before}:{role}:{}", rest.replacen(')', "", 1));
        }
    }
    out
}

/// Bodies left out of an edge's or corner's lookup are bodies it is not on: on rounded, shelled,
/// cut, merged, patterned, mirrored, copied and split bodies, every name any of them had at any
/// step, in today's form and the older one, reads the same as when no body is left out.
#[test]
fn edges_and_corners_are_found_as_when_no_body_is_left_out() {
    let block = |name: &str, corner: [f64; 3], size: [&str; 3], operation: &str| {
        serde_json::json!({"type": "box", "corner": corner, "length": size[0], "width": size[1], "height": size[2],
            "operation": operation, "body_names": [name]})
    };
    let steps = [
        block("Rounded", [0., 0., 0.], ["20", "10", "10"], "new_body"),
        serde_json::json!({"type": "fillet", "edges": [[20., 10., 5.]], "radius": "2", "body": "Rounded"}),
        block("Shelled", [0., 40., 0.], ["20", "20", "10"], "new_body"),
        serde_json::json!({"type": "shell", "faces": [[10., 50., 10.]], "thickness": "2", "body": "Shelled"}),
        block("Cut", [0., 80., 0.], ["30", "10", "10"], "new_body"),
        block("", [10., 78., 5.], ["5", "14", "10"], "cut"),
        block("Merged", [0., 120., 0.], ["20", "10", "10"], "new_body"),
        block("Tool", [20., 120., 0.], ["20", "10", "10"], "new_body"),
        serde_json::json!({"type": "combine", "target": "Merged", "tools": ["Tool"], "operation": "join"}),
        serde_json::json!({"type": "pattern", "features": [], "bodies": ["Cut"],
            "pattern": {"type": "rectangular", "dir1": [1., 0., 0.], "count1": "3", "spacing1": "50"}}),
        serde_json::json!({"type": "mirror", "features": [], "bodies": ["Rounded"], "plane": {"type": "origin", "name": "YZ"}}),
        serde_json::json!({"type": "move", "bodies": ["Merged"], "copy": true, "translate": ["0", "40", "0"]}),
        block("Halved", [0., 200., 0.], ["20", "10", "10"], "new_body"),
        serde_json::json!({"type": "split", "body": "Halved",
            "plane": {"type": "custom", "plane": {"origin": [10., 0., 0.], "x_dir": [0., 1., 0.], "y_dir": [0., 0., 1.]}}}),
    ];
    let mut doc = crate::Document::new("every kind of body");
    let mut bodies: Vec<ModelBody> = Vec::new();
    let mut names: std::collections::BTreeMap<(bool, String), Vec3> = std::collections::BTreeMap::new();
    let last = steps.len() - 1;
    for (i, step) in steps.into_iter().enumerate() {
        let body_names = step.get("body_names").cloned();
        let id = doc.add_feature(serde_json::from_value(step).unwrap(), None).unwrap();
        if let Some(name) = body_names.and_then(|n| n[0].as_str().map(str::to_string)).filter(|n| !n.is_empty()) {
            doc.feature_mut(id).unwrap().body_names = vec![name];
        }
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "step {i}: {:?}", model.results);
        let state = model.state();
        for b in state.bodies.iter() {
            let lookup = LookupEdges::of(b);
            for (e, name) in naming::edge_name_index(b).names.iter().enumerate() {
                names.entry((false, name.clone())).or_insert_with(|| lookup.middle(e).unwrap());
            }
            for (v, name) in naming::vertex_name_index(b).names.iter().enumerate() {
                names.entry((true, name.clone())).or_insert_with(|| b.body.vertex_point(v).unwrap());
            }
            // Each body as it first was, and all as they are in the end.
            if i == last || !bodies.iter().any(|had| had.name == b.name) {
                bodies.push(b.clone());
            }
        }
    }
    let older: Vec<_> =
        names.iter().map(|((corner, name), at)| ((*corner, in_older_form(name)), *at)).filter(|(k, _)| !names.contains_key(k)).collect();
    assert!(!older.is_empty(), "some names must have an older form");
    for (part, what) in [("@", "a copy"), ("blend(", "a round"), ("inner(", "an inner wall"), ("#[", "a piece")] {
        assert!(names.keys().any(|(_, name)| name.contains(part)), "{what} must be named: {:?}", names.keys());
    }
    assert!(bodies.iter().any(|b| naming::names(b).info.iter().any(|i| !i.aliases.is_empty() || !i.synonyms.is_empty())), "a merged face");
    let mut found_older = 0;
    let (mut found, mut skipped, mut looked) = ([0; 2], [0; 2], [0; 2]);
    for (is_older, ((corner, name), at)) in names.iter().map(|(k, at)| (false, (k, at))).chain(older.iter().map(|(k, at)| (true, (k, at)))) {
        let kind = usize::from(*corner);
        for b in &bodies {
            for near in [*at, *at + Vec3::new(3., 0.5, -0.25), Vec3::new(f64::NAN, 0., 0.)] {
                let hit = same_either_way(b, name, near, *corner);
                found[kind] += usize::from(hit);
                found_older += usize::from(hit && is_older);
            }
            if left_out(b, name, *corner) {
                skipped[kind] += 1;
            } else {
                looked[kind] += 1;
            }
        }
    }
    assert!(found_older > 0, "names in the older form must be found too");
    for kind in 0..2 {
        assert!(found[kind] > 100 && skipped[kind] > looked[kind] && looked[kind] > 100, "{found:?} {skipped:?} {looked:?}");
    }
}

/// Faces of a converted mesh, and one of a face made on it.
const MESHES: [&str; 3] = ["F8:mesh:ab12:from:cd34:face:2", "F8:mesh:ab12:face:2", "F9:inner(F8:mesh:ab12:face:2)"];

/// The same for faces with any mix of other, merged and former names, those of edge names only
/// among them, and for names that do not read.
#[test]
fn edges_and_corners_of_any_names_are_found_as_when_no_body_is_left_out() {
    let mut rng = Lcg(44_871);
    let (mut found, mut skipped) = ([0; 2], [0; 2]);
    for _ in 0..5000 {
        let faces: Vec<String> = (0..6).map(|_| if rng.below(12) == 0 { MESHES[0] } else { POOL[rng.below(POOL.len())] }.to_string()).collect();
        let keep_former = rng.below(3) == 0;
        let mut some = |n: usize| -> Vec<String> { (0..rng.below(n)).map(|_| WANTED[rng.below(WANTED.len())].into()).collect() };
        let info: Vec<FaceInfo> = (0..6)
            .map(|_| FaceInfo {
                aliases: some(2),
                synonyms: some(2),
                former: some(2).pop(),
                edge_former: some(2).pop().filter(|_| keep_former),
                ..FaceInfo::default()
            })
            .collect();
        let mut body = named_body("B", &faces.iter().map(String::as_str).collect::<Vec<_>>());
        body.names = NameCell::saved(Arc::new(Names::new(faces, info)), None);
        let topology = body.body.topology();
        for _ in 0..6 {
            let corner = rng.below(2) == 0;
            let mut any = || match rng.below(16) {
                0 => MESHES[rng.below(MESHES.len())],
                n if n % 2 == 0 => POOL[rng.below(POOL.len())],
                _ => WANTED[rng.below(WANTED.len())],
            };
            let mut parts = vec![any(), any()];
            if corner {
                parts.push(any());
            }
            let number = if rng.below(4) == 0 { "~2" } else { "" };
            let name = format!("{}{number}", parts.join("|"));
            let near = if corner {
                body.body.vertex_point(rng.below(topology.vertex_count())).unwrap()
            } else {
                LookupEdges::of(&body).middle(rng.below(topology.edge_count())).unwrap()
            };
            let hit = same_either_way(&body, &name, near, corner);
            found[usize::from(corner)] += usize::from(hit);
            skipped[usize::from(corner)] += usize::from(left_out(&body, &name, corner));
        }
    }
    assert!(found.iter().chain(&skipped).all(|n| *n > 100), "found {found:?}, left out {skipped:?}");

    // A face that had another name in edge names only: its feature's names are not among those the
    // body answers to, and the edge is found all the same.
    let mut body = named_body("B", &[]);
    let faces: Vec<String> = (1..7).map(|i| format!("F2:side:l{i}")).collect();
    let [a, b] = body.body.topology().edge_faces(0)[..] else { panic!("an edge has two faces") };
    let mut info = vec![FaceInfo::default(); 6];
    info[a].edge_former = Some("F98:top".into());
    let name = format!("F98:top|{}", faces[b]);
    body.names = NameCell::saved(Arc::new(Names::new(faces, info)), None);
    assert!(no_face_answers_to(&naming::names(&body), "F98:top"));
    let near = LookupEdges::of(&body).middle(0).unwrap();
    assert!(same_either_way(&body, &name, near, false), "`{name}` must be found");
}

/// An edge's or corner's name is compared with the faces of the body it is on, and with none of
/// the design's other bodies.
#[test]
fn an_edge_and_a_corner_are_compared_with_the_faces_of_their_features_bodies() {
    let compared = || crate::history_names::COMPARED.with(|n| n.get());
    let bodies = plain_bodies(50, 6);
    let own = &bodies[19];
    let topology = own.body.topology();
    // The faces in the other order, so that no name is found without a comparison.
    let turned = |fs: Vec<usize>| {
        let mut names: Vec<String> = fs.into_iter().map(|f| format!("F20:side:l{}", f + 1)).collect();
        names.sort();
        names.reverse();
        names.join("|")
    };
    let edge = turned(topology.edge_faces(0));
    let incident = naming::vertex_name_index(own).incident[0].iter().map(|f| *f as usize).collect();
    let corner = turned(incident);
    for (name, at, is_corner) in [(edge, LookupEdges::of(own).middle(0).unwrap(), false), (corner, own.body.vertex_point(0).unwrap(), true)] {
        let count = |bodies: &[ModelBody], skip: bool| {
            let before = compared();
            let found = bodies
                .iter()
                .filter(|b| if is_corner { locate_vertex_as(b, &name, at, skip).is_ok() } else { locate_edge_for(b, &name, at, false, skip).is_ok() })
                .count();
            assert_eq!(found, 1, "{name}");
            compared() - before
        };
        let alone = count(std::slice::from_ref(own), true);
        assert!(alone > 0, "{name} must be compared");
        assert_eq!(count(&bodies, true), alone, "{name}: only its own body is looked at");
        assert!(count(&bodies, false) >= 50 * 6, "{name}: every body was looked at before");
    }
}

#[test]
fn reads_of_the_wanted_name_drop_by_the_number_of_faces() {
    let (old, new) = counts(50, 20, 10);
    assert_eq!((old, new), (50 * 20 * 10, 10));
}

#[test]
#[ignore = "a bench: prints the counts"]
fn bench_reads_of_the_wanted_name() {
    let (bodies, faces, searches) = (1000, 20, 100);
    let started = std::time::Instant::now();
    let (old, new) = counts(bodies, faces, searches);
    println!("{bodies} bodies x {faces} faces x {searches} searches (old and new timed together: {:?})", started.elapsed());
    println!("| Scenario | Before | After | Speedup |");
    println!("| --- | --- | --- | --- |");
    println!("| FaceName::parse calls | {old} | {new} | {}x |", old / new.max(1));
    assert_eq!(new, searches);
    assert_eq!(old, bodies * faces * searches);
}

/// The edge names in the quoted strings of `text`, each without its body and its own number.
fn edge_names_in(text: &str) -> impl Iterator<Item = &str> {
    let quoted = text.split('"').filter(|s| s.contains('|') && s.contains(':') && !s.contains(|c: char| c.is_whitespace() || "\\{}".contains(c)));
    let named = |s: &str| s.split(['|', '(', '[', ',']).any(|face| crate::persistent_name::made_by(face).is_some());
    quoted.map(|s| strip_edge_number(s.rsplit_once('/').map_or(s, |(_, edge)| edge).trim_start_matches('?'))).filter(move |s| named(s))
}

/// The names of the test files are split as they were before, at every `|`, so they find what they found.
/// A long one is split only where both halves read as a face: over the same names, that is where the way
/// for long names splits them too, and no body has a face for each half of a split that leaves out. The
/// faces are those of the names around it, with their stems, and each has all the others beside it.
#[test]
fn an_edge_name_finds_the_faces_it_found_split_at_every_bar() {
    let rounds = "F13:side:l5@F14.1|F4:inner(F2:start)#[F4:inner(F2:side:l1),F4:inner(F3:blend(F2:side:l1|F2:side:l2)),F4:inner(F3:blend(F2:side:l3|F2:side:l4))]";
    let files = [
        include_str!("clipboard.rs"),
        include_str!("drawing/dimension_tests.rs"),
        include_str!("history_names_tests.rs"),
        include_str!("name_lookup.rs"),
        include_str!("named_projection_tests.rs"),
        include_str!("persistent_name/tests.rs"),
        include_str!("../../../tests/action_matrix/baseline.json"),
    ];
    let names: Vec<&str> = files.into_iter().flat_map(edge_names_in).chain([rounds]).collect::<BTreeSet<_>>().into_iter().collect();
    let mut left_out = 0;
    for some in names.chunks(16) {
        let sides = some.iter().flat_map(|name| read_splits(name)).flat_map(|(x, y)| [x, y]);
        let faces: BTreeSet<String> = sides.flat_map(|face| [face.to_string(), strip_piece(face).to_string()]).collect();
        let beside = FaceInfo { bounds: faces.iter().cloned().collect(), ..FaceInfo::default() };
        let body = Names::new(faces.iter().cloned().collect(), vec![beside; faces.len()]);
        let answered = |half: &str| (0..faces.len()).any(|face| crate::history_names::matches(&body, face, half).is_some());
        for name in some {
            assert_eq!(face_splits(name), every_split(name).collect::<Vec<_>>(), "a name in the test files is past MAX_SPLIT_TEXT");
            let read = split_where_both_read(name);
            for (x, y) in every_split(name).filter(|split| !read.contains(split)) {
                left_out += 1;
                assert!(!(answered(x) && answered(y)), "{name}: `{x}` and `{y}`");
            }
        }
    }
    assert!(names.len() > 1000 && left_out > 100, "{} names, {left_out} splits left out", names.len());
}

/// The splits of `name` whose halves both read as a face, by reading each half of each. Reading the name
/// once has to give the same.
fn split_where_both_read(name: &str) -> Vec<(&str, &str)> {
    let reads = |half: &str| FaceName::parse(half).is_ok();
    let both: Vec<_> = every_split(name).filter(|(x, y)| reads(x) && reads(y)).collect();
    assert_eq!(read_splits(name).collect::<Vec<_>>(), both, "{name}");
    both
}

/// So it is for texts put together at random from what names are made of: curves with `:blend:` in their
/// id, numbered blends, blends in the older form of one face, of two and of each other, names that nest
/// about as deep as they may, and texts that are no names.
#[test]
fn a_name_read_once_is_split_where_both_halves_read() {
    const BEFORE: [&str; 7] = ["", "", "", "F5:blend:", "F6:blend:F5:blend:", "F4:inner:", "F6:edge:"];
    const FACES: [&str; 11] = [
        "F2:side:l1",
        "F2:side:x:blend:y",
        "x:blend:y",
        "F3:blend:3",
        "F5:blend(F2:side:l1|F2:top)",
        "F1:+z#[F5:blend:F2:side:l1|F2:top,F1:+x]",
        "F4:relief(F2:side:l1|F2:side:l2)",
        "Body1:face:3",
        "F2:side:c(1",
        "F5:blend(F2:top",
        "",
    ];
    const AFTER: [&str; 8] = ["", "", "", "#2", "@F9.1", "#[F1:-x|F1:+x]", "~2", "]"];
    let deep = [format!("{}F2:top{}", "F4:inner(".repeat(30), ")".repeat(30)), format!("{}F2:top", "F5:blend:".repeat(15))];
    let faces: Vec<&str> = FACES.into_iter().chain(deep.iter().map(String::as_str)).collect();
    let mut rng = Lcg(5857);
    let mut count = [0; 3];
    for _ in 0..30_000 {
        let faces: Vec<String> = (0..2 + rng.below(4))
            .map(|_| [BEFORE[rng.below(BEFORE.len())], faces[rng.below(faces.len())], AFTER[rng.below(AFTER.len())]].concat())
            .collect();
        let name = faces.join("|");
        count[split_where_both_read(&name).len().min(2)] += 1;
    }
    assert!(count.iter().all(|n| *n > 100), "no split, one and several: {count:?}");
}

/// The curve a face is swept from can have `:blend:` in its id, and a blend of a design saved long ago can
/// have a number for its edge or be written in the older form. Beside a face with many fillets around it,
/// whose name is past the limit, its edge is found as beside one with two, whichever face comes first.
#[test]
fn a_long_edge_name_finds_its_edge_beside_any_face_that_reads() {
    let near = Vec3::new(5., 0., 4.);
    for (own, saved) in [
        ("F2:side:x:blend:y", "F2:side:x:blend:y"),
        ("F3:blend:3", "F3:blend:3"),
        ("F5:blend:3", "F5:blend:3"),
        ("F5:blend(3)", "F5:blend:3"),
        ("F5:blend(F2:side:l1)", "F5:blend:F2:side:l1"),
        ("F5:blend(F2:side:l1|F2:top)", "F5:blend:F2:side:l1|F2:top"),
    ] {
        let mut found = Vec::new();
        for (neighbours, long) in [(2, false), (300, true)] {
            let around: Vec<String> = (1..=neighbours).map(|i| format!("F5:blend(F2:side:l{i}|F2:top)")).collect();
            let top = format!("F1:+z#[{}]", around.join(","));
            let body = named_body("Box", &["F1:-x", "F1:+x", own, "F1:+y", "F1:-z", &top]);
            for name in [format!("{top}|{saved}"), format!("{saved}|{top}")] {
                assert_eq!(face_splits(&name).len() < every_split(&name).count(), long, "{saved}: {} bytes", name.len());
                found.push(locate_edge(&body, &name, near).ok().map(|hit| hit.edge));
            }
        }
        assert!(found[0].is_some() && found.iter().all(|edge| *edge == found[0]), "{saved}: {found:?}");
    }
}

/// A long name is compared no more often than one ten times as long: the neighbours a piece is named after
/// hold a `|` each where they are fillets. It still finds its edge, and a name of nothing but `|` finds
/// nothing without a comparison.
#[test]
fn a_long_edge_name_is_compared_once_for_each_edge() {
    let work = || (crate::history_names::COMPARED.with(|n| n.get()), parses());
    let near = Vec3::new(5., 0., 0.);
    let cost = |body: &ModelBody, name: &str| {
        let before = work();
        let _ = successor_edge(body, name, near, Vec3::X, &[]);
        let hit = locate_edge(body, name, near).ok().map(|hit| hit.edge);
        let after = work();
        (hit, after.0 - before.0, after.1 - before.1)
    };
    let engraved = |neighbours: usize| {
        let around: Vec<String> = (1..=neighbours).map(|i| format!("F5:blend(F2:side:l{i}|F2:top)")).collect();
        let top = format!("F1:+z#[{}]", around.join(","));
        let body = named_body("Box", &["F1:-x", "F1:+x", "F1:-y", "F1:+y", "F1:-z", &top]);
        [format!("{top}|F1:-y"), format!("F1:-y|{top}"), format!("{top}|F1:gone")].map(|name| cost(&body, &name))
    };
    let [one, other, gone] = engraved(300);
    assert!(one.0.is_some() && one.0 == other.0 && gone.0.is_none(), "{one:?}, {other:?}, {gone:?}");
    assert_eq!([one, other, gone], engraved(3000));
    let body = named_body("Box", &["F1:-x", "F1:+x", "F1:-y", "F1:+y", "F1:-z", "F1:+z#[F1:-x]"]);
    for many in ["|".repeat(20_000), vec!["a"; 20_001].join("|"), vec!["F1:+z#[F1:-x]"; 20_001].join("|")] {
        let (hit, compared, read) = cost(&body, &many);
        assert_eq!((hit, compared, read), (None, 0, 0), "{} bytes", many.len());
    }
}

/// The body-finding helpers used by fingerprinting and face lookup filter bodies by `made_by`
/// (`Names::answers_to`) and parse the wanted name at most once per call.
#[test]
fn face_body_helpers_filter_by_maker_and_parse_once() {
    let compared = || crate::history_names::COMPARED.with(|n| n.get());
    let mut bodies = plain_bodies(50, 6);
    let mut info = vec![FaceInfo::default(); 6];
    info[0].synonyms.push("F90:top".into());
    info[1].aliases.push("F91:top".into());
    info[2].former = Some("F92:top".into());
    info[3].bounds.insert("F20:side:l1".into());
    let faces = naming::names(&bodies[3]).faces.to_vec();
    bodies[3].names = NameCell::saved(Arc::new(Names::new(faces, info)), None);
    let mut st = ModelState::default();
    st.bodies = bodies.into_iter().collect();
    let p = Vec3::new(1., 1., 1.);

    for (name, expected_body, max_compared, expected_parses) in [
        ("F20:side:l2", Some(19usize), 2usize, 1usize),
        ("F20:side:l2#[F20:side:l1]", None, 12usize, 2usize),
        ("F99:link:1b02716a67587f54", None, 0usize, 1usize),
        ("F90:top", Some(3usize), 1usize, 1usize),
        ("F91:top", None, 6usize, 1usize),
        ("F92:top", Some(3usize), 3usize, 1usize),
        ("B3:face:1", None, 50 * 6, 1usize),
    ] {
        let before_c = compared();
        let before_p = parses();
        let idx = face_body_index(&st, name);
        let after_c = compared();
        let after_p = parses();
        assert_eq!(idx, expected_body, "face_body_index({name})");
        assert_eq!(face_body(&st, name).map(|b| &b.name), expected_body.and_then(|i| st.bodies.get(i)).map(|b| &b.name), "face_body({name})");
        assert!(after_c - before_c <= max_compared, "face_body_index({name}) comparisons: {} > {max_compared}", after_c - before_c);
        assert!(after_p - before_p <= expected_parses, "face_body_index({name}) parses: {} > {expected_parses}", after_p - before_p);
        if name == "F99:link:1b02716a67587f54" {
            assert_eq!(after_c - before_c, 0, "missing maker skips every body");
        }
        if name == "B3:face:1" {
            assert_eq!(after_c - before_c, 50 * 6, "unprefixed name checks all faces");
            assert_eq!(after_p - before_p, 1, "unprefixed name still parses once");
        }

        let before_c = compared();
        let before_p = parses();
        let _ = sole_exact_face_body(&st, name, p);
        let sole_c = compared() - before_c;
        let sole_p = parses() - before_p;
        if expected_body.is_none() {
            assert!(sole_c <= max_compared, "sole_exact_face_body({name}) comparisons: {sole_c} > {max_compared}");
            assert_eq!(sole_p, 1, "sole_exact_face_body({name}) parses");
        } else {
            assert!(sole_c <= max_compared + 6, "sole_exact_face_body({name}) comparisons: {sole_c}");
            assert!(sole_p <= 2, "sole_exact_face_body({name}) parses: {sole_p}");
        }

        let before_c = compared();
        let before_p = parses();
        assert!(!several_bodies_have_face(&st, name), "several_bodies_have_face({name})");
        assert!(compared() - before_c <= max_compared, "several_bodies_have_face({name}) comparisons");
        assert_eq!(parses() - before_p, 1, "several_bodies_have_face({name}) parses");
    }

    // `unique_resuffixed_on_body` skips bodies whose maker cannot answer the name.
    let before_c = compared();
    assert_eq!(unique_resuffixed_on_body(&naming::names(&st.bodies[0]), "F99:side:l1#[F99:side:l2]"), None);
    assert_eq!(compared() - before_c, 0);

    // `is_exact_level_face_on_body` checks exact single-face resolution on the resolved body.
    assert!(!is_exact_level_face_on_body(&st, 0, "F99:link:1b02716a67587f54", p));
    assert!(is_exact_level_face_on_body(&st, 19, "F20:side:l2", p));
    assert!(is_exact_level_face_on_body(&st, 3, "F90:top", p));
}
