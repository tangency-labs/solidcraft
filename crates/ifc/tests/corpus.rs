//! What the reader makes of files of your own, in numbers:
//!
//!     IFC_CORPUS=<folder of .ifc files, or files with ; between> cargo test --release -p solidcraft-ifc --test corpus -- --ignored --nocapture
//!
//! For each file: its bodies as triangles, how many of them are closed as a design takes a mesh
//! (corners the same when exactly equal, every edge used once each way), and why the others are
//! not; after the files, the open bodies by how their file gives their shape. More is said on
//! asking:
//!
//! - `IFC_CORPUS_DETAIL=1`: the first open bodies of each file, its elements without a body and
//!   its issues by kind.
//! - `IFC_CORPUS_BODY=<part of a name>`: for an open body of that name, the edges that keep it
//!   open (`IFC_CORPUS_EDGES=<how many>`, 6 unless said), the sheets it is made of and the parts
//!   it was read as.
//! - `IFC_CORPUS_PROFILE=<part of a name>`: the profile of a body that is a straight extrusion.
//! - `IFC_CORPUS_SIZES=1`: every body with its volume and the box round it.
//! - `IFC_CORPUS_FACES=1`: every flat face of the file cut into triangles on its own, and how
//!   many do not add up to their face's area.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::time::Instant;

use solidcraft_ifc::{Mesh, build};

/// How a mesh is, or fails to be, closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum State {
    Closed,
    /// Its faces meet part way along each other's edges.
    Junctions,
    /// More than two faces share an edge, and nothing else is wrong.
    Shared,
    /// Edges only one face has, that no other face's corner lies on.
    Gaps,
}

fn state(mesh: &Mesh) -> State {
    let mut ids: HashMap<[u64; 3], u32> = HashMap::new();
    let mut points: Vec<[f64; 3]> = Vec::new();
    let mut edges: HashMap<(u32, u32), (u32, i32)> = HashMap::new();
    for t in mesh.triangles() {
        let c = t.map(|i| {
            let p = mesh.positions()[i as usize];
            *ids.entry(p.map(|x| (x + 0.0).to_bits())).or_insert_with(|| {
                points.push(p);
                points.len() as u32 - 1
            })
        });
        if c[0] == c[1] || c[1] == c[2] || c[0] == c[2] {
            continue;
        }
        for (a, b) in [(c[0], c[1]), (c[1], c[2]), (c[2], c[0])] {
            let entry = edges.entry((a.min(b), a.max(b))).or_default();
            entry.0 += 1;
            entry.1 += if a < b { 1 } else { -1 };
        }
    }
    let lone: Vec<(u32, u32)> = edges.iter().filter(|(_, n)| n.0 == 1).map(|(e, _)| *e).collect();
    if lone.is_empty() {
        return if edges.values().all(|n| n.0 == 2) { State::Closed } else { State::Shared };
    }
    let mut corners: Vec<u32> = lone.iter().flat_map(|(a, b)| [*a, *b]).collect();
    corners.sort_unstable();
    corners.dedup();
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let on = |v: u32, (a, b): (u32, u32)| {
        if v == a || v == b {
            return false;
        }
        let (pa, pb, pv) = (points[a as usize], points[b as usize], points[v as usize]);
        let (ab, av) = (sub(pb, pa), sub(pv, pa));
        let along = dot(av, ab) / dot(ab, ab).max(1e-18);
        if !(1e-6..=1.0 - 1e-6).contains(&along) {
            return false;
        }
        let off = sub(av, ab.map(|c| c * along));
        dot(off, off).sqrt() < 0.01
    };
    if lone.iter().take(3000).any(|edge| corners.iter().take(3000).any(|v| on(*v, *edge))) { State::Junctions } else { State::Gaps }
}

/// What is odd about a mesh, in numbers.
fn faults(mesh: &Mesh) -> String {
    let mut ids: HashMap<[u64; 3], u32> = HashMap::new();
    let mut edges: HashMap<(u32, u32), u32> = HashMap::new();
    let mut seen: HashMap<[u32; 3], u32> = HashMap::new();
    for t in mesh.triangles() {
        let c = t.map(|i| {
            let next = ids.len() as u32;
            *ids.entry(mesh.positions()[i as usize].map(|x| (x + 0.0).to_bits())).or_insert(next)
        });
        let mut sorted = c;
        sorted.sort_unstable();
        *seen.entry(sorted).or_default() += 1;
        for (a, b) in [(c[0], c[1]), (c[1], c[2]), (c[2], c[0])] {
            *edges.entry((a.min(b), a.max(b))).or_default() += 1;
        }
    }
    let with = |n: u32| edges.values().filter(|c| **c == n).count();
    format!(
        "{} triangles; edges with 1 face {}, 3 faces {}, 4 faces {}, more {}; triangles twice {}",
        mesh.triangles().len(),
        with(1),
        with(3),
        with(4),
        edges.values().filter(|c| **c > 4).count(),
        seen.values().filter(|n| **n > 1).count()
    )
}

fn files() -> Vec<PathBuf> {
    let Ok(given) = std::env::var("IFC_CORPUS") else { return Vec::new() };
    let mut files = Vec::new();
    for one in given.split(';').map(PathBuf::from) {
        if one.is_dir() {
            files.extend(
                std::fs::read_dir(&one)
                    .unwrap()
                    .filter_map(|e| Some(e.ok()?.path()))
                    .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("ifc"))),
            );
        } else {
            files.push(one);
        }
    }
    files.sort_by_key(|path| std::fs::metadata(path).map_or(0, |m| m.len()));
    files
}

/// The edges of a mesh that keep it from being closed, for a look at why: the first of them
/// with the faces at each, and for the edges only one face has, how near another such edge's
/// corner comes to them (a corner a little off an edge is a junction that was not found).
fn dump_edges(mesh: &Mesh) {
    let mut ids: HashMap<[u64; 3], u32> = HashMap::new();
    let mut edges: HashMap<(u32, u32), Vec<[u32; 3]>> = HashMap::new();
    let mut points = Vec::new();
    for t in mesh.triangles() {
        let c = t.map(|i| {
            let p = mesh.positions()[i as usize];
            *ids.entry(p.map(|x| (x + 0.0).to_bits())).or_insert_with(|| {
                points.push(p);
                points.len() as u32 - 1
            })
        });
        for (a, b) in [(c[0], c[1]), (c[1], c[2]), (c[2], c[0])] {
            edges.entry((a.min(b), a.max(b))).or_default().push(c);
        }
    }
    let mut odd: Vec<(&(u32, u32), &Vec<[u32; 3]>)> = edges.iter().filter(|(_, faces)| faces.len() != 2).collect();
    odd.sort();
    let most: usize = std::env::var("IFC_CORPUS_EDGES").ok().and_then(|n| n.parse().ok()).unwrap_or(6);
    for ((a, b), faces) in odd.iter().take(most) {
        println!("      edge {:.4?} - {:.4?}", points[*a as usize], points[*b as usize]);
        for face in faces.iter() {
            let third = face.iter().find(|c| *c != a && *c != b).unwrap();
            let way = face.iter().position(|c| c == a).is_some_and(|at| face[(at + 1) % 3] == *b);
            println!("        {} third {:.4?}", if way { "forward " } else { "backward" }, points[*third as usize]);
        }
    }
    // The sheets it is made of: what hangs together over edges two faces share.
    let triangles: Vec<[u32; 3]> = edges.values().flatten().copied().collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    let place: HashMap<[u32; 3], usize> = triangles.iter().enumerate().map(|(at, t)| (*t, at)).collect();
    let mut group: Vec<usize> = (0..triangles.len()).collect();
    fn root(group: &mut [usize], mut i: usize) -> usize {
        while group[i] != i {
            group[i] = group[group[i]];
            i = group[i];
        }
        i
    }
    for faces in edges.values().filter(|faces| faces.len() == 2) {
        let (a, b) = (root(&mut group, place[&faces[0]]), root(&mut group, place[&faces[1]]));
        group[a] = b;
    }
    let mut sheets: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for at in 0..triangles.len() {
        sheets.entry(root(&mut group, at)).or_default().push(at);
    }
    println!("      {} sheets:", sheets.len());
    for members in sheets.values().take(most.max(12)) {
        let corners: Vec<[f64; 3]> = members.iter().flat_map(|at| triangles[*at]).map(|c| points[c as usize]).collect();
        let low = corners.iter().fold([f64::MAX; 3], |low, p| [low[0].min(p[0]), low[1].min(p[1]), low[2].min(p[2])]);
        let high = corners.iter().fold([f64::MIN; 3], |high, p| [high[0].max(p[0]), high[1].max(p[1]), high[2].max(p[2])]);
        let inside: std::collections::HashSet<usize> = members.iter().copied().collect();
        let mut rim: BTreeMap<usize, usize> = BTreeMap::new();
        for faces in edges.values().filter(|faces| faces.len() != 2) {
            if faces.iter().any(|face| inside.contains(&place[face])) {
                *rim.entry(faces.len()).or_default() += 1;
            }
        }
        println!("        {} triangles, {:.1?} to {:.1?}, rim edges by faces at them {rim:?}", members.len(), low, high);
        if members.len() <= 12 && !rim.is_empty() && most > 0 {
            for at in members {
                println!("           {:.2?}", triangles[*at].map(|c| points[c as usize]));
            }
        }
    }
    let lone: Vec<(u32, u32)> = odd.iter().filter(|(_, faces)| faces.len() == 1).map(|(edge, _)| **edge).collect();
    let mut corners: Vec<u32> = lone.iter().flat_map(|(a, b)| [*a, *b]).collect();
    corners.sort_unstable();
    corners.dedup();
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let mut near: Vec<f64> = lone
        .iter()
        .take(2000)
        .filter_map(|(a, b)| {
            let (pa, pb) = (points[*a as usize], points[*b as usize]);
            let ab = sub(pb, pa);
            corners
                .iter()
                .filter(|v| *v != a && *v != b)
                .map(|v| {
                    let av = sub(points[*v as usize], pa);
                    let along = (dot(av, ab) / dot(ab, ab).max(1e-18)).clamp(0.0, 1.0);
                    let off = sub(av, ab.map(|c| c * along));
                    dot(off, off).sqrt()
                })
                .min_by(f64::total_cmp)
        })
        .collect();
    near.sort_by(f64::total_cmp);
    let at = |q: f64| near.get(((near.len() as f64 - 1.0) * q) as usize).copied().unwrap_or(f64::NAN);
    println!(
        "      {} lone edges; the nearest other open corner to each: least {:.5} mm, a quarter under {:.5}, half under {:.5}, most {:.5}",
        lone.len(),
        at(0.0),
        at(0.25),
        at(0.5),
        at(1.0)
    );
}

/// Every flat face of a file cut into triangles, and those whose triangles do not add up to
/// the face's own area: (faces, faces that do not, the first of those as its rings).
fn faces_that_do_not_add_up(file: &solidcraft_ifc::step::StepFile) -> (usize, usize, Option<String>) {
    use solidcraft_ifc::step::{StepEntity, StepValue};
    let point = |v: &StepValue| -> Option<[f64; 3]> {
        let c = file.deref(v)?.attr(0).as_list()?;
        Some([c.first()?.as_f64()?, c.get(1)?.as_f64()?, c.get(2).and_then(|z| z.as_f64()).unwrap_or(0.0)])
    };
    let area = |ring: &[[f64; 3]]| {
        let mut n = [0.0f64; 3];
        for k in 0..ring.len() {
            let (p, q) = (ring[k], ring[(k + 1) % ring.len()]);
            let (p, q) = ([p[0] - ring[0][0], p[1] - ring[0][1], p[2] - ring[0][2]], [q[0] - ring[0][0], q[1] - ring[0][1], q[2] - ring[0][2]]);
            n[0] += p[1] * q[2] - p[2] * q[1];
            n[1] += p[2] * q[0] - p[0] * q[2];
            n[2] += p[0] * q[1] - p[1] * q[0];
        }
        (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt() / 2.0
    };
    let (mut all, mut bad, mut first) = (0, 0, None);
    let mut check = |outer: Vec<[f64; 3]>, holes: Vec<Vec<[f64; 3]>>, from: &StepEntity| {
        if outer.len() < 3 {
            return;
        }
        all += 1;
        let (points, triangles) = solidcraft_ifc::geometry::triangulate_face(&outer, &holes);
        let made: f64 = triangles.iter().map(|t| area(&[points[t[0] as usize], points[t[1] as usize], points[t[2] as usize]])).sum();
        let want = area(&outer) - holes.iter().map(|hole| area(hole)).sum::<f64>();
        if (made - want).abs() > 1e-6 * want.abs() + 1e-9 {
            bad += 1;
            first.get_or_insert_with(|| {
                format!("#{} {}: triangles {made:.4} against {want:.4}; outer {outer:.3?}; holes {holes:.3?}", from.id, from.name)
            });
        }
    };
    for face in file.entities.values().filter(|e| e.name == "IFCFACE") {
        let (mut outer, mut holes) = (None, Vec::new());
        for bound in face.attr(0).as_list().unwrap_or(&[]).iter().filter_map(|v| file.deref(v)) {
            let Some(ring) = file.deref(bound.attr(0)).filter(|l| l.name == "IFCPOLYLOOP") else { continue };
            let Some(ring) = ring.attr(0).as_list().and_then(|points| points.iter().map(&point).collect::<Option<Vec<_>>>()) else { continue };
            if bound.name == "IFCFACEOUTERBOUND" && outer.is_none() {
                outer = Some(ring);
            } else {
                holes.push(ring);
            }
        }
        let outer = match outer {
            Some(ring) => ring,
            None if !holes.is_empty() => holes.remove(0),
            None => continue,
        };
        check(outer, holes, face);
    }
    for set in file.entities.values().filter(|e| e.name == "IFCPOLYGONALFACESET" && e.attr(3).as_list().is_none()) {
        let Some(list) = file.deref(set.attr(0)).and_then(|points| points.attr(0).as_list()) else { continue };
        let all_points: Vec<[f64; 3]> = list
            .iter()
            .filter_map(|c| {
                let c = c.as_list()?;
                Some([c.first()?.as_f64()?, c.get(1)?.as_f64()?, c.get(2)?.as_f64()?])
            })
            .collect();
        let ring = |v: &StepValue| -> Option<Vec<[f64; 3]>> {
            v.as_list()?.iter().map(|i| all_points.get((i.as_f64()? as usize).checked_sub(1)?).copied()).collect()
        };
        for face in set.attr(2).as_list().unwrap_or(&[]).iter().filter_map(|v| file.deref(v)) {
            let Some(outer) = ring(face.attr(0)) else { continue };
            let holes = match face.name.as_str() {
                "IFCINDEXEDPOLYGONALFACEWITHVOIDS" => face.attr(1).as_list().unwrap_or(&[]).iter().filter_map(&ring).collect(),
                _ => Vec::new(),
            };
            check(outer, holes, face);
        }
    }
    (all, bad, first)
}

/// The kinds of shape items an element's body is given in, through mapped items and boolean
/// results, as the file names them.
fn kinds_of(file: &solidcraft_ifc::step::StepFile, product: &solidcraft_ifc::step::StepEntity) -> String {
    fn walk(
        file: &solidcraft_ifc::step::StepFile,
        item: &solidcraft_ifc::step::StepEntity,
        depth: usize,
        out: &mut std::collections::BTreeSet<String>,
    ) {
        if depth > 8 {
            return;
        }
        match item.name.as_str() {
            "IFCMAPPEDITEM" => {
                let mapped = file.deref(item.attr(0)).and_then(|map| file.deref(map.attr(1)));
                for inner in mapped.iter().flat_map(|rep| rep.attr(3).as_list().unwrap_or(&[])).filter_map(|v| file.deref(v)) {
                    walk(file, inner, depth + 1, out);
                }
            }
            "IFCBOOLEANRESULT" | "IFCBOOLEANCLIPPINGRESULT" => {
                out.insert("BOOLEAN".into());
                for operand in [1, 2].iter().filter_map(|at| file.deref(item.attr(*at))) {
                    walk(file, operand, depth + 1, out);
                }
            }
            "IFCFACETEDBREP" | "IFCFACETEDBREPWITHVOIDS" | "IFCADVANCEDBREP" => {
                let shell = file.deref(item.attr(0)).map_or("?", |shell| shell.name.as_str());
                out.insert(format!("{}/{}", item.name.trim_start_matches("IFC"), shell.trim_start_matches("IFC")));
            }
            "IFCSHELLBASEDSURFACEMODEL" => {
                for shell in item.attr(0).as_list().unwrap_or(&[]).iter().filter_map(|v| file.deref(v)) {
                    out.insert(format!("SURFACEMODEL/{}", shell.name.trim_start_matches("IFC")));
                }
            }
            "IFCPOLYGONALFACESET" | "IFCTRIANGULATEDFACESET" => {
                out.insert(format!(
                    "{}/closed={}",
                    item.name.trim_start_matches("IFC"),
                    item.attr(if item.name == "IFCPOLYGONALFACESET" { 1 } else { 2 }).as_enum().unwrap_or("$")
                ));
            }
            other => {
                out.insert(other.trim_start_matches("IFC").to_string());
            }
        }
    }
    let mut out = std::collections::BTreeSet::new();
    let shape = file.deref(product.attr(6));
    for rep in shape.iter().flat_map(|shape| shape.attr(2).as_list().unwrap_or(&[])).filter_map(|v| file.deref(v)) {
        let id = rep.attr(1).as_str().unwrap_or("");
        if !(id.is_empty() || id.eq_ignore_ascii_case("Body") || id.eq_ignore_ascii_case("Facetation")) {
            continue;
        }
        for item in rep.attr(3).as_list().unwrap_or(&[]).iter().filter_map(|v| file.deref(v)) {
            walk(file, item, 0, &mut out);
        }
    }
    out.into_iter().collect::<Vec<_>>().join("+")
}

#[test]
#[ignore = "needs IFC_CORPUS, a folder of IFC files"]
fn the_bodies_of_a_corpus() {
    let mut all: BTreeMap<State, usize> = BTreeMap::new();
    let mut by_kind: BTreeMap<(State, String), (usize, String)> = BTreeMap::new();
    println!(
        "{:44} {:>7} {:>7} {:>7} {:>9} {:>7} {:>6} {:>8} {:>8}",
        "file", "bodies", "solids", "closed", "junctions", "shared", "gaps", "issues", "seconds"
    );
    for path in files() {
        let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let started = Instant::now();
        let built = match build(&text) {
            Ok(built) => built,
            Err(why) => {
                println!("{name:44} REFUSED: {why}");
                continue;
            }
        };
        let mut issues = built.issues.clone();
        let mut here: BTreeMap<State, usize> = BTreeMap::new();
        let mut solids = 0;
        let mut open: Vec<String> = Vec::new();
        let step = solidcraft_ifc::step::parse(&text).ok();
        if let Some(file) = step.as_ref().filter(|_| std::env::var_os("IFC_CORPUS_FACES").is_some()) {
            let (all, bad, first) = faces_that_do_not_add_up(file);
            println!("      {name}: {all} flat faces, {bad} whose triangles do not add up to them");
            if let Some(first) = first {
                println!("         {}", first.chars().take(1500).collect::<String>());
            }
        }
        let products: HashMap<String, u64> = step
            .iter()
            .flat_map(|file| file.entities.values())
            .filter_map(|entity| Some((entity.attr(0).as_str().filter(|id| id.len() == 22)?.to_string(), entity.id)))
            .collect();
        for body in &built.bodies {
            if matches!(body.shape, solidcraft_ifc::Shape::Solid { .. }) {
                solids += 1;
            }
            let mesh = body.shape.mesh(&body.name, &mut issues);
            let found = state(&mesh);
            if let (solidcraft_ifc::Shape::Solid { extrusion, openings }, Ok(wanted)) = (&body.shape, std::env::var("IFC_CORPUS_PROFILE"))
                && body.name.contains(&wanted)
            {
                println!(
                    "      {}: depth {}, along {:?}, {} openings, profile {:.4?}, holes {:.4?}",
                    body.name,
                    extrusion.depth_mm,
                    extrusion.direction,
                    openings.len(),
                    extrusion.profile,
                    extrusion.holes
                );
            }
            if std::env::var_os("IFC_CORPUS_SIZES").is_some() {
                println!(
                    "      {}: {found:?}, {:.6} m3, from {:.1?} to {:.1?}",
                    body.name,
                    mesh.volume_mm3() / 1e9,
                    mesh.bounds().map(|b| b.0),
                    mesh.bounds().map(|b| b.1)
                );
            }
            *here.entry(found).or_default() += 1;
            *all.entry(found).or_default() += 1;
            if found != State::Closed {
                let element = &built.model.elements[body.element];
                let kinds =
                    step.as_ref().and_then(|file| Some(kinds_of(file, file.get(*products.get(element.global_id.as_str())?)?))).unwrap_or_default();
                let entry = by_kind.entry((found, kinds)).or_insert_with(|| (0, format!("{name}: {}", body.name)));
                entry.0 += 1;
            }
            if found != State::Closed && std::env::var("IFC_CORPUS_BODY").is_ok_and(|wanted| body.name.contains(&wanted)) {
                println!("      {} ({found:?}): {}", body.name, faults(&mesh));
                dump_edges(&mesh);
                // The parts the body was read as, each as read and joined on its own.
                if let Ok(read) = solidcraft_ifc::import_ifc(&text) {
                    for (at, part) in read.elements[body.element].geometry.iter().enumerate() {
                        let part = match part {
                            solidcraft_ifc::ImportedGeometry::Extrusion(extrusion) => match extrusion.to_mesh() {
                                Ok(mesh) => mesh,
                                Err(why) => {
                                    println!("      part {at}: extrusion not meshed: {why}");
                                    continue;
                                }
                            },
                            solidcraft_ifc::ImportedGeometry::Mesh(mesh)
                            | solidcraft_ifc::ImportedGeometry::WithVoids(mesh)
                            | solidcraft_ifc::ImportedGeometry::Surface(mesh) => mesh.clone(),
                            solidcraft_ifc::ImportedGeometry::CutPieces(_) => match part.to_mesh() {
                                Ok(mesh) => mesh,
                                Err(why) => {
                                    println!("      part {at}: cut pieces not meshed: {why}");
                                    continue;
                                }
                            },
                        };
                        let alone = solidcraft_ifc::mend::join(std::slice::from_ref(&part));
                        println!(
                            "      part {at}: as read {:?} ({}); joined alone {:?} ({})",
                            state(&part),
                            faults(&part),
                            state(&alone),
                            faults(&alone)
                        );
                    }
                }
            }
            if found != State::Closed && open.len() < 8 {
                let class = built.model.elements[body.element].class;
                open.push(format!("{} ({found:?}, {class:?}): {}", body.name, faults(&mesh)));
            }
        }
        let count = |s: State| here.get(&s).copied().unwrap_or(0);
        println!(
            "{:44} {:>7} {:>7} {:>7} {:>9} {:>7} {:>6} {:>8} {:>8.1}",
            name.chars().take(44).collect::<String>(),
            built.bodies.len(),
            solids,
            count(State::Closed),
            count(State::Junctions),
            count(State::Shared),
            count(State::Gaps),
            issues.len(),
            started.elapsed().as_secs_f64()
        );
        if std::env::var_os("IFC_CORPUS_DETAIL").is_some() {
            for line in open {
                println!("      open: {line}");
            }
            let bare: Vec<String> =
                built.model.elements.iter().filter(|e| e.source.is_empty()).map(|e| format!("{} ({:?})", e.name, e.class)).collect();
            if !bare.is_empty() {
                println!("      {} elements without a body: {}", bare.len(), bare.iter().take(12).cloned().collect::<Vec<_>>().join("; "));
            }
            let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
            for issue in &issues {
                let kind: String = issue
                    .split_once(": ")
                    .map_or(issue.as_str(), |(_, tail)| tail)
                    .chars()
                    .map(|c| if c.is_ascii_digit() { 'N' } else { c })
                    .collect();
                *kinds.entry(kind).or_default() += 1;
            }
            for (kind, count) in kinds {
                println!("      {count:5} x {}", kind.chars().take(150).collect::<String>());
            }
        }
    }
    println!("all: {all:?}");
    let mut kinds: Vec<_> = by_kind.into_iter().collect();
    kinds.sort_by_key(|(_, (count, _))| std::cmp::Reverse(*count));
    for ((state, kind), (count, first)) in kinds {
        println!("   {count:5} {state:?} given as {kind} (e.g. {first})");
    }
}
