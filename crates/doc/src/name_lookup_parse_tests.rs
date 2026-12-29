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
        let (distance, point) = nearest_on_face(&b.mesh(), face, p)?;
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
            let (distance, point) = nearest_on_face(&b.mesh(), *face, p).ok_or(Miss::Gone)?;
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

/// Builds before gave every face of a copy whose body had lost its history to the copying feature, 9
/// here, and today's names give them to the feature copied, 8 (#43436). An edge name saved then that
/// finds no edge now is still replaced, or refused, by who made the faces as that build saw it.
#[test]
fn an_edge_saved_under_guessed_names_is_replaced_by_who_made_the_faces_then() {
    // A 10 x 6 x 4 box, its top the plate's and the others the copy's. The kernel gives the faces their order.
    let mut body = named_body("Box", &[]);
    let sides = [
        (Vec3::new(-1., 0., 0.), "F8:side:l1@F9.1", Some("F9:face:0")),
        (Vec3::new(1., 0., 0.), "F8:side:l2@F9.1", Some("F9:face:1")),
        (Vec3::new(0., -1., 0.), "F8:side:l3@F9.1", Some("F9:face:2")),
        (Vec3::new(0., 1., 0.), "F8:side:l4@F9.1", Some("F9:face:3")),
        (Vec3::new(0., 0., -1.), "F8:start@F9.1", Some("F9:face:4")),
        (Vec3::new(0., 0., 1.), "F2:top", None),
    ];
    let (names, info): (Vec<String>, Vec<FaceInfo>) = (0..6)
        .map(|f| {
            let Some(solidcraft_kernel::FaceSurface::Plane { normal, .. }) = solidcraft_kernel::face_surface(&body.body, f) else {
                panic!("face {f} is not flat")
            };
            let normal = Vec3::from(normal);
            let (_, name, guess) = sides.iter().find(|(out, ..)| out.dot(normal) > 0.9).unwrap();
            (name.to_string(), FaceInfo { verified: true, guessed_former: guess.is_some(), former: guess.map(String::from), ..FaceInfo::default() })
        })
        .unzip();
    let back = names.iter().position(|name| name == "F8:side:l4@F9.1").unwrap();
    body.names = NameCell::shared(Arc::new(Names::new(names.clone(), info.clone())));
    let (nearer_top, on_bottom, on_top) = (Vec3::new(5., 0., 2.5), Vec3::new(5., 0., 0.), Vec3::new(5., 0., 4.));
    let replaced = |body: &ModelBody, name: &str| successor_edge(body, name, nearer_top, Vec3::X, &[]).map(|hit| (hit.point, hit.verified));
    // The front and the back do not meet: the corner nearest the pick that is the copy's own takes the
    // edge's place, the front's with the underside, though the one with the plate's top is nearer.
    assert_eq!(replaced(&body, "F9:face:2|F9:face:3"), Some((on_bottom, false)));
    // A name of today is told by today's names.
    assert_eq!(replaced(&body, "F8:side:l3@F9.1|F8:side:l4@F9.1"), Some((on_bottom, false)));
    // A face the copy no longer has: the edge at the pick is the front's with a face something else
    // made, or it is the copy's own corner, which is another edge.
    let found = |body: &ModelBody, near: Vec3| locate_edge(body, "F9:face:2|F9:face:7", near).ok().map(|hit| (hit.point, hit.verified));
    assert_eq!(found(&body, on_top), Some((on_top, false)));
    assert_eq!(found(&body, on_bottom), None);
    // The back had that name, and another face has had it since: it is not gone, and does not meet the front.
    let mut kept = info.clone();
    kept[back] = FaceInfo { former: None, edge_former: Some("F9:face:7".into()), ..kept[back].clone() };
    body.names = NameCell::shared(Arc::new(Names::new(names.clone(), kept)));
    assert_eq!(found(&body, on_top), None);
    // A number a face has today is that face's name: the front's guess makes it no part of feature 9 then.
    let mut numbered = names;
    let top = numbered.iter().position(|name| name == "F2:top").unwrap();
    numbered[top] = "F9:face:9".into();
    body.names = NameCell::shared(Arc::new(Names::new(numbered, info)));
    assert_eq!(replaced(&body, "F9:face:9|F8:start@F9.1"), Some((on_bottom, false)));
}

/// A guessed name written in the older form is the guess it was, so a pick found by it still says to
/// check it (#43436).
#[test]
fn a_guessed_name_in_the_older_form_is_a_guess_too() {
    let round = FaceInfo { verified: true, guessed_former: true, former: Some("F10:blend(F9:face:2|F9:face:3)".into()), ..FaceInfo::default() };
    let names = Names::new(vec!["F10:blend(F8:side:l3@F9.1|F8:side:l4@F9.1)".into()], vec![round]);
    for saved in ["F10:blend(F9:face:2|F9:face:3)", "F10:blend:F9:face:2|F9:face:3"] {
        assert!(crate::history_names::matches(&names, 0, saved).is_some_and(exactly), "{saved}");
        assert!(names.guessed(saved), "{saved}");
    }
    assert!(!names.guessed("F10:blend(F8:side:l3@F9.1|F8:side:l4@F9.1)"));
}
