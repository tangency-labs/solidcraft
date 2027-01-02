//! Auto-paint from geometry alone (js/autoPaint.js, js/paintCore.js, js/seedFeatures.js), without the studio's
//! learned models: seeds in order of how well one simple primitive explains their neighbourhood, each fill typed by
//! fitting (the simplest primitive that explains the facets round the seed) and grown on its surface.

use super::fit::{Fit, classify, fit_region_as};
use super::geom::*;
use super::grow::{Region, connected_piece, crease_component, crease_for, crease_ring, paint_from, sorted};
use super::mesh::Mesh;
use super::par::par_map;
use super::supergroup::{SuperGroup, adopt_shared, find_supergroups, join_neighbours, vertex_distances, worst_distance};
use super::surface::Kind;
use super::watch::{Error, Stage, Watch};
use std::collections::HashMap;

/// Coherence ring: facets round a seed, within this crease.
pub const COHERENT_RING: usize = 24;
pub const COHERENT_CREASE: f64 = 30.0;
/// The crease barrier for a region with no analytic type.
pub const FREEFORM_CREASE: f64 = 30.0;
/// Facets round a seed its type is read from.
pub const SEED_RING: usize = 24;
/// Unpainted islands up to this size join the neighbouring group after the run.
pub const ABSORB_UP_TO: usize = 8;
/// typeFinalGroup's exactness bar, x the diagonal.
pub const EXACT_TYPE_BAR: f64 = 1e-6;
/// An edge bending less than this (degrees) is inside one plane.
pub const FLAT_DEG: f64 = 0.05;
/// Facets round the click its own type is read from (the second opinion).
pub const LOCAL_FACETS: usize = 16;

// ── seed order ──────────────────────────────────────────────────────────────

/// Quick closed-form primitives through a ring's centroids (seedFeatures.fitPrimitives).
struct Quick {
    plane: Option<(V3, V3)>,
    sphere: Option<(V3, f64)>,
    cylinder: Option<(V3, V3, f64)>,
    cone: Option<(V3, V3, f64, f64)>, // axis, apex, sin, cos
}

fn quick_fits(ring: &[usize], mesh: &Mesh) -> Option<Quick> {
    let n = ring.len();
    if n < 3 {
        return None;
    }
    let mut m = [0.0; 3];
    let mut sn = [0.0; 3];
    for &t in ring {
        m = add(m, mesh.centroids[t]);
        sn = add(sn, mesh.normals[t]);
    }
    m = scale(m, 1.0 / n as f64);
    let ss: f64 = ring.iter().map(|&t| dot(sub(mesh.centroids[t], m), sub(mesh.centroids[t], m))).sum();
    let s = (ss / n as f64).sqrt();
    if !(s > 0.0) {
        return None;
    }
    let p: Vec<V3> = ring.iter().map(|&t| scale(sub(mesh.centroids[t], m), 1.0 / s)).collect();
    let nn: Vec<V3> = ring.iter().map(|&t| mesh.normals[t]).collect();
    let mut out = Quick { plane: None, sphere: None, cylinder: None, cone: None };
    let sl = norm(sn);
    if sl > 1e-12 {
        out.plane = Some((m, scale(sn, 1.0 / sl)));
    }
    // sphere (Kasa): |p|^2 = 2 c.p + k
    {
        let mut a = vec![vec![0.0; 4]; 4];
        let mut b = vec![0.0; 4];
        for q in &p {
            let row = [2.0 * q[0], 2.0 * q[1], 2.0 * q[2], 1.0];
            let rhs = dot(*q, *q);
            for i in 0..4 {
                b[i] += row[i] * rhs;
                for j in 0..4 {
                    a[i][j] += row[i] * row[j];
                }
            }
        }
        if let Some(x) = solve_n(&a, &b) {
            let r2 = x[3] + x[0] * x[0] + x[1] * x[1] + x[2] * x[2];
            if r2 > 0.0 {
                out.sphere = Some((add(m, scale([x[0], x[1], x[2]], s)), s * r2.sqrt()));
            }
        }
    }
    let mut nm = [0.0; 6];
    for q in &nn {
        nm[0] += q[0] * q[0];
        nm[1] += q[0] * q[1];
        nm[2] += q[0] * q[2];
        nm[3] += q[1] * q[1];
        nm[4] += q[1] * q[2];
        nm[5] += q[2] * q[2];
    }
    // cylinder: the axis the normals avoid, then a circle across it
    {
        let axis = eigen3(nm).1[0];
        let (u, v) = perpendicular_basis(axis);
        let mut a = vec![vec![0.0; 3]; 3];
        let mut b = vec![0.0; 3];
        for q in &p {
            let (x, y) = (dot(*q, u), dot(*q, v));
            let row = [2.0 * x, 2.0 * y, 1.0];
            let rhs = x * x + y * y;
            for i in 0..3 {
                b[i] += row[i] * rhs;
                for j in 0..3 {
                    a[i][j] += row[i] * row[j];
                }
            }
        }
        if let Some(x) = solve_n(&a, &b) {
            let r2 = x[2] + x[0] * x[0] + x[1] * x[1];
            if r2 > 0.0 {
                out.cylinder = Some((axis, add(m, scale(add(scale(u, x[0]), scale(v, x[1])), s)), s * r2.sqrt()));
            }
        }
    }
    // cone: normals at a constant angle to the axis; every tangent plane through the apex
    {
        let nf = n as f64;
        let mn = scale(sn, 1.0 / nf);
        let cov = [
            nm[0] / nf - mn[0] * mn[0],
            nm[1] / nf - mn[0] * mn[1],
            nm[2] / nf - mn[0] * mn[2],
            nm[3] / nf - mn[1] * mn[1],
            nm[4] / nf - mn[1] * mn[2],
            nm[5] / nf - mn[2] * mn[2],
        ];
        let mut axis = eigen3(cov).1[0];
        let mut sdot = nn.iter().map(|q| dot(*q, axis)).sum::<f64>() / nf;
        if sdot < 0.0 {
            axis = neg(axis);
            sdot = -sdot;
        }
        let sin = sdot.min(1.0);
        let mut b = vec![0.0; 3];
        for i in 0..n {
            let np = dot(nn[i], p[i]);
            for k in 0..3 {
                b[k] += nn[i][k] * np;
            }
        }
        let a = vec![vec![nm[0], nm[1], nm[2]], vec![nm[1], nm[3], nm[4]], vec![nm[2], nm[4], nm[5]]];
        if let Some(x) = solve_n(&a, &b) {
            out.cone = Some((axis, add(m, scale([x[0], x[1], x[2]], s)), sin, (1.0 - sin * sin).max(0.0).sqrt()));
        }
    }
    Some(out)
}

fn perpendicular_basis(n: V3) -> (V3, V3) {
    let a = [n[0].abs(), n[1].abs(), n[2].abs()];
    let mut k = 0;
    if a[1] < a[k] {
        k = 1;
    }
    if a[2] < a[k] {
        k = 2;
    }
    let mut w = [0.0; 3];
    w[k] = 1.0;
    let t1 = cross(n, w);
    let l1 = norm(t1);
    let t1 = scale(t1, 1.0 / if l1 > 0.0 { l1 } else { 1e-30 });
    (t1, cross(n, t1))
}

/// Unsigned distance and |cos| of a facet (centroid q, normal nt) to each quick fit.
fn quick_distance(q: &Quick, which: usize, c: V3, nt: V3) -> Option<(f64, f64)> {
    // round a radius: w from the axis or centre to the facet
    let round = |w: V3, radius: f64| {
        let y = norm(w);
        if y > 1e-30 { ((y - radius).abs(), dot(nt, w).abs() / y) } else { (f64::INFINITY, 0.0) }
    };
    match which {
        0 => q.plane.map(|(o, n)| (dot(sub(c, o), n).abs(), dot(nt, n).abs())),
        1 => q.cylinder.map(|(axis, center, radius)| {
            let v = sub(c, center);
            round(sub(v, scale(axis, dot(v, axis))), radius)
        }),
        2 => q.cone.map(|(axis, apex, sin, cos)| {
            let v = sub(c, apex);
            let al = dot(v, axis);
            let w = sub(v, scale(axis, al));
            let y = norm(w);
            if !(y > 1e-30) {
                return (f64::INFINITY, 0.0);
            }
            let sg = if al < 0.0 { -1.0 } else { 1.0 };
            let nrm = sub(scale(w, cos / y), scale(axis, sin * sg));
            ((y * cos - al.abs() * sin).abs(), dot(nt, nrm).abs())
        }),
        _ => q.sphere.map(|(center, radius)| round(sub(c, center), radius)),
    }
}

/// How well one simple primitive explains facet t's crease-bounded neighbourhood: lower is better.
pub fn coherence_of(t: usize, mesh: &Mesh) -> f64 {
    let ring = crease_ring(t, mesh, COHERENT_RING, COHERENT_CREASE, None);
    if ring.len() < 8 {
        return f64::INFINITY;
    }
    let Some(fits) = quick_fits(&ring, mesh) else {
        return f64::INFINITY;
    };
    let nf = ring.len() as f64;
    let mut m = [0.0; 3];
    for &u in &ring {
        m = add(m, mesh.centroids[u]);
    }
    m = scale(m, 1.0 / nf);
    let ss: f64 = ring.iter().map(|&u| dot(sub(mesh.centroids[u], m), sub(mesh.centroids[u], m))).sum();
    let radius = {
        let r = (ss / nf).sqrt();
        if r > 0.0 { r } else { 1.0 }
    };
    let mut best = f64::INFINITY;
    for which in 0..4 {
        let (mut d2, mut mis) = (0.0, 0.0);
        let mut ok = true;
        for &u in &ring {
            let Some((d, cos)) = quick_distance(&fits, which, mesh.centroids[u], mesh.normals[u]) else {
                ok = false;
                break;
            };
            d2 += d * d;
            mis += 1.0 - cos.min(1.0);
        }
        if !ok {
            continue;
        }
        let s = (d2 / nf).sqrt() / radius + mis / nf;
        if s.is_finite() && s < best {
            best = s;
        }
    }
    best
}

/// Facets best seed first: lowest coherence, larger facet on ties; degenerate facets left out.
pub fn seed_order(mesh: &Mesh, watch: &Watch) -> Vec<usize> {
    // the watch asked every so many facets (once it says stop, the order is never used)
    let scores: Vec<f64> = par_map(mesh.count, |t| {
        if mesh.degenerate[t] || (t % super::smooth::WATCH_EVERY == 0 && watch.cancelled()) { f64::INFINITY } else { coherence_of(t, mesh) }
    });
    let mut ids: Vec<usize> = (0..mesh.count).filter(|&t| !mesh.degenerate[t]).collect();
    ids.sort_by(|&a, &b| {
        let (sa, sb) = (scores[a], scores[b]);
        let by_score = if sa == sb { std::cmp::Ordering::Equal } else { sa.partial_cmp(&sb).unwrap_or(std::cmp::Ordering::Equal) };
        by_score.then(cmp_f64(mesh.areas[b], mesh.areas[a])).then(a.cmp(&b))
    });
    ids
}

// ── one fill ────────────────────────────────────────────────────────────────

pub struct FillOut {
    pub region: Region,
    pub kind: Option<Kind>,
    /// The type was switched to the click's own surface (the second opinion).
    pub second_opinion: bool,
}

/// Breadth-first facets round `seed`, never across `crease` or into taken ones (paintCore.around).
fn around(seed: usize, mesh: &Mesh, want: usize, crease: f64, taken: &[bool]) -> Region {
    super::grow::neighbourhood(seed, mesh, taken, want, crease)
}

/// Whether the surface `kind` fitted to `region` passes through the click (paintCore.holdsClick): fitted without the
/// flat patch the click is on, that patch must lie on it as closely as the rest of the region does.
fn holds_click(seed: usize, region: &Region, kind: Kind, mesh: &Mesh, flat: &Region) -> bool {
    if !region.contains(&seed) {
        return false;
    }
    let core: Vec<usize> = sorted(region).into_iter().filter(|t| !flat.contains(t)).collect();
    let fit_on = if core.len() >= (if kind.curved() { 3 } else { 1 }) { core } else { sorted(region) };
    let Some(fit) = fit_region_as(kind, &fit_on, mesh) else {
        return false;
    };
    let mut rest = vertex_distances(&fit_on, mesh, &fit.surface);
    rest.sort_by(|a, b| cmp_f64(*a, *b));
    let p90 = rest.get(((0.9 * (rest.len().max(1) - 1) as f64).floor()) as usize).copied().unwrap_or(0.0);
    let mut mine: Vec<usize> = flat.iter().copied().filter(|t| region.contains(t)).collect();
    mine.push(seed);
    mine.sort_unstable();
    mine.dedup();
    let worst = worst_distance(&mine, mesh, &fit.surface, f64::INFINITY);
    worst <= (3.0 * p90).max(EXACT_TYPE_BAR * mesh.diagonal)
}

/// The facets of `region` on the plane through the flat patch, joined to the seed (paintCore.onPlaneOf).
fn on_plane_of(seed: usize, flat: &Region, region: &Region, mesh: &Mesh) -> Region {
    let flat_list = sorted(flat);
    let Some(fit) = fit_region_as(Kind::Plane, &flat_list, mesh) else {
        return region.clone();
    };
    let spread = worst_distance(&flat_list, mesh, &fit.surface, f64::INFINITY);
    let tol = (EXACT_TYPE_BAR * mesh.diagonal).max(3.0 * spread);
    let mut on: Region =
        region.iter().copied().filter(|&t| flat.contains(&t) || worst_distance(&[t], mesh, &fit.surface, f64::INFINITY) <= tol).collect();
    on.insert(seed);
    crease_component(seed, &on, mesh, 181.0)
}

/// Fill from `seed`, typed automatically, never entering taken facets.
pub fn fill(seed: usize, mesh: &Mesh, taken: &[bool], watch: &Watch) -> FillOut {
    // the type: the simplest primitive explaining the facets round the seed (a smaller ring when that is freeform)
    let ring = crease_ring(seed, mesh, SEED_RING, FREEFORM_CREASE, Some(taken));
    let mut kind = None;
    let mut start: Region = ring.iter().copied().collect();
    for size in [SEED_RING, SEED_RING / 2] {
        let r: Vec<usize> = ring.iter().copied().take(size).collect();
        if r.len() < 3 {
            break;
        }
        if let Some(f) = classify(&r, mesh) {
            kind = Some(f.kind());
            start = r.into_iter().collect();
            break;
        }
    }
    let Some(kind) = kind else {
        // no primitive: the ring's crease-bounded piece, untyped
        let region = connected_piece(seed, &ring.iter().copied().collect(), mesh, FREEFORM_CREASE);
        return FillOut { region, kind: None, second_opinion: false };
    };
    let mut out = grow_fill(seed, kind, mesh, &start, taken, watch);

    // SECOND OPINION: the ring can reach past a tangent edge (a flat face running into its fillet) and type the click
    // as the neighbour. When the surface the fill settled on does not pass through the click, the click's own surface
    // is tried, grown from the click, and kept when it does.
    if !out.region.is_empty() {
        let flat = around(seed, mesh, usize::MAX, FLAT_DEG, taken);
        if !holds_click(seed, &out.region, kind, mesh, &flat) {
            let mut tries: Vec<(Kind, Region)> = Vec::new();
            if flat.len() >= 2 && kind != Kind::Plane {
                tries.push((Kind::Plane, flat.clone()));
            }
            let near = sorted(&around(seed, mesh, LOCAL_FACETS, FREEFORM_CREASE, taken));
            if near.len() >= 3
                && let Some(local) = classify(&near, mesh).map(|f| f.kind())
                && local != kind
                && !tries.iter().any(|(k, _)| *k == local)
            {
                tries.push((local, around(seed, mesh, LOCAL_FACETS, crease_for(mesh, local), taken)));
            }
            for (k, from) in tries {
                if watch.cancelled() {
                    break;
                }
                let mut alt = grow_fill(seed, k, mesh, &from, taken, watch);
                if k == Kind::Plane {
                    alt.region = on_plane_of(seed, &flat, &alt.region, mesh);
                }
                if holds_click(seed, &alt.region, k, mesh, &flat) {
                    out = FillOut { second_opinion: true, ..alt };
                    break;
                }
            }
        }
    }
    out
}

fn grow_fill(seed: usize, kind: Kind, mesh: &Mesh, start: &Region, taken: &[bool], watch: &Watch) -> FillOut {
    let grown = paint_from(seed, kind, mesh, Some(start), taken, watch);
    let region = connected_piece(seed, &grown.region, mesh, crease_for(mesh, kind));
    let region = trim_to_surface(seed, region, kind, mesh);
    FillOut { region, kind: Some(kind), second_opinion: false }
}

/// A region this exact (median vertex distance from its fit, x the diagonal) is a CAD tessellation's face.
pub const EXACT_REGION: f64 = 1e-5;
/// On such a region, facets with a vertex this many times the median distance off the fit are not on its surface.
pub const OFF_SURFACE: f64 = 10.0;

/// EXACTNESS TRIM. Growth takes any facet whose centroid is within half a facet of the surface and whose normal is
/// within 15 degrees, and across a tangent edge that is the neighbour's first row: a flat strip running into a large
/// fillet fits the fillet's cylinder that loosely, and the fillet's first row fits the wall's plane. On a CAD mesh the
/// face's own vertices lie ON its surface, so when the region's median vertex is (EXACT_REGION), the facets with a
/// vertex well off the surface (OFF_SURFACE x the median, never less than EXACT_TYPE_BAR x the diagonal) are left for
/// another fill, and the seed's piece of the rest is kept. Two rounds: the second fit is no longer pulled by them.
/// A scanned or game mesh is not that exact and is left as grown. (Not in the studio, whose learned face boundaries
/// stop most of these.)
fn trim_to_surface(seed: usize, mut region: Region, kind: Kind, mesh: &Mesh) -> Region {
    for _ in 0..2 {
        let tris = sorted(&region);
        let Some(fit) = fit_region_as(kind, &tris, mesh) else {
            break;
        };
        let mut all = vertex_distances(&tris, mesh, &fit.surface);
        if all.is_empty() {
            break;
        }
        all.sort_by(|a, b| cmp_f64(*a, *b));
        let median = all[all.len() / 2];
        if median > EXACT_REGION * mesh.diagonal {
            break;
        }
        let tol = (OFF_SURFACE * median).max(EXACT_TYPE_BAR * mesh.diagonal);
        let on: Region = tris.iter().copied().filter(|&t| (0..3).all(|k| fit.surface.distance(mesh.corner(t, k)).abs() <= tol)).collect();
        if on.len() == region.len() || !on.contains(&seed) {
            break;
        }
        region = crease_component(seed, &on, mesh, 181.0);
    }
    region
}

// ── the whole part ──────────────────────────────────────────────────────────

/// A face group: its facets and, once typed, its surface.
#[derive(Clone)]
pub struct Group {
    pub id: usize,
    pub tris: Vec<usize>,
    /// The type the fill painted it as (None: freeform).
    pub painted: Option<Kind>,
    /// The type it exports as, and its fit.
    pub kind: Option<Kind>,
    pub fit: Option<Fit>,
    /// Largest distance of its vertices from its surface.
    pub max_deviation: f64,
    pub typed_by: &'static str,
    /// The supergroup it belongs to, if any (supergroup.rs).
    pub supergroup: Option<usize>,
    /// Without an analytic surface: its freeform form and B-spline surface (freeform.rs).
    pub freeform: Option<super::freeform::Freeform>,
}

#[derive(Default)]
pub struct Painted {
    pub groups: Vec<Group>,
    pub owner: Vec<i64>,
    pub fills: usize,
    pub second_opinions: usize,
    pub absorbed: usize,
    pub unpainted: usize,
    /// Groups joined into a neighbour on the same surface (supergroup.rs).
    pub joined: usize,
    /// Groups that lie on one surface, each set with that surface (supergroup.rs).
    pub supergroups: Vec<SuperGroup>,
    /// The next choice, for a caller whose kernel does not build this one: the same painting without the rounds read by
    /// the rows of facets beside them (refine::round_beside_bands), then without the single rows read as straight
    /// (refine::single_rows), each also with the thin triangles of a flat end left with the round that held them
    /// (refine::end_slivers); last, with the rows beside flat ends as facets. Only where a step changed something. After
    /// each that keeps a round in two uneven rows, the same with the round as two cones (refine::without_made_rounds).
    pub or_else: Option<Box<Painted>>,
}

/// Paint every facet the seeds reach, best seed first; then unpainted islands of up to ABSORB_UP_TO facets join the
/// group they share most edges with; then each group is typed (type_final_group) and fitted.
pub fn auto_paint(mesh: &Mesh, progress: &mut dyn FnMut(usize, usize)) -> Painted {
    // a watch that never cancels: the work always ends
    paint_watched(mesh, &Watch::none(), progress).unwrap_or_default()
}

/// [`auto_paint`], watched: stopped when the watch says to (Err(Cancelled)), its progress told the watch by stage
/// (see watch.rs). With a watch that never cancels it is auto_paint exactly.
///
/// # Errors
/// [`Error::Cancelled`] when the watch said to stop.
pub fn auto_paint_watched(mesh: &Mesh, watch: &Watch) -> Result<Painted, Error> {
    paint_watched(mesh, watch, &mut |_, _| {})
}

/// The passes after the fits, each a step of [`Stage::Joining`].
const JOINING_PASSES: usize = 21;

/// auto_paint, watched, with the painting's progress also told `progress` (facets painted, of the mesh's).
fn paint_watched(mesh: &Mesh, watch: &Watch, progress: &mut dyn FnMut(usize, usize)) -> Result<Painted, Error> {
    let pass = |k: usize| -> Result<(), Error> {
        watch.check()?;
        watch.progress(Stage::Joining, k, JOINING_PASSES);
        Ok(())
    };
    let n = mesh.count;
    let order = seed_order(mesh, watch);
    watch.check()?;
    let mut taken: Vec<bool> = mesh.degenerate.clone();
    let mut tried = vec![false; n];
    let mut seg_of = vec![-1i64; n];
    let mut groups: Vec<(Vec<usize>, Option<Kind>)> = Vec::new();
    let (mut fills, mut seconds) = (0, 0);
    let mut free = taken.iter().filter(|t| !**t).count();
    for &seed in &order {
        if taken[seed] || tried[seed] {
            continue;
        }
        tried[seed] = true;
        let out = fill(seed, mesh, &taken, watch);
        fills += 1;
        let mut claim: Vec<usize> = out.region.iter().copied().filter(|&t| !taken[t]).collect();
        if claim.is_empty() {
            continue;
        }
        claim.sort_unstable();
        if out.second_opinion {
            seconds += 1;
        }
        for &t in &claim {
            taken[t] = true;
            seg_of[t] = groups.len() as i64;
        }
        free -= claim.len();
        groups.push((claim, out.kind));
        progress(n - free, n);
        watch.progress(Stage::Painting, n - free, n);
        watch.check()?;
    }

    // leftover islands join the run's group they share the most gentle edges with
    let mut absorbed = 0;
    let mut seen = vec![false; n];
    for s in 0..n {
        if taken[s] || seen[s] || mesh.degenerate[s] {
            continue;
        }
        let mut island = vec![s];
        seen[s] = true;
        let mut votes: HashMap<i64, usize> = HashMap::new();
        let mut i = 0;
        while i < island.len() {
            let t = island[i];
            i += 1;
            for e in &mesh.adjacency[t] {
                let u = e.neighbor;
                if !taken[u] && !mesh.degenerate[u] {
                    if !seen[u] {
                        seen[u] = true;
                        island.push(u);
                    }
                } else if seg_of[u] >= 0 && e.angle < COHERENT_CREASE {
                    *votes.entry(seg_of[u]).or_default() += 1;
                }
            }
        }
        if island.len() > ABSORB_UP_TO || votes.is_empty() {
            continue;
        }
        let Some(best) = votes.iter().max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0))).map(|(k, _)| *k) else { continue };
        for &t in &island {
            taken[t] = true;
            seg_of[t] = best;
        }
        groups[best as usize].0.extend(island.iter().copied());
        absorbed += island.len();
    }

    let mut owner = vec![-1i64; n];
    for (id, (tris, _)) in groups.iter_mut().enumerate() {
        tris.sort_unstable();
        for &t in tris.iter() {
            owner[t] = id as i64;
        }
    }
    // each group is typed and fitted on its own: in parallel
    // (each asks the watch first: once it says stop, the rest are skipped and their result dropped below)
    let fitted = std::sync::atomic::AtomicUsize::new(0);
    let typed = par_map(groups.len(), |id| {
        if watch.cancelled() {
            return (None, "", None, f64::NAN);
        }
        let (tris, painted) = &groups[id];
        let (kind, typed_by) = type_final_group(tris, mesh, *painted);
        let fit = kind.and_then(|k| fit_region_as(k, tris, mesh));
        let max_deviation = fit.map_or(f64::NAN, |f| worst_distance(tris, mesh, &f.surface, f64::INFINITY));
        let done = fitted.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        watch.progress(Stage::Fitting, done, groups.len());
        (kind, typed_by, fit, max_deviation)
    });
    watch.check()?;
    let mut out_groups = Vec::with_capacity(groups.len());
    for (id, ((tris, painted), (kind, typed_by, fit, max_deviation))) in groups.into_iter().zip(typed).enumerate() {
        out_groups.push(Group {
            id,
            tris,
            painted,
            kind: if fit.is_some() { kind } else { None },
            fit,
            max_deviation,
            typed_by,
            supergroup: None,
            freeform: None,
        });
    }
    mark_freeform(mesh, &mut out_groups);
    pass(1)?;
    // a group painted a strip too far gives it back to the neighbour it lies on
    // regions no surface fits, regrown as a few exact faces when they are (refine.rs)
    let (out_groups, _) = super::refine::regrow_freeform(mesh, out_groups, &mut owner, watch);
    pass(2)?;
    let (mut out_groups, _) = super::refine::give_back(mesh, out_groups, &mut owner, true, watch);
    pass(3)?;
    // the simplest type that holds each group exactly, so the pieces of one surface agree
    super::refine::simplest_types(mesh, &mut out_groups, watch);
    pass(4)?;
    // slivers on a neighbour's surface, facing a little further off than growth allows, join it
    let (out_groups, _) = super::refine::adopt_slivers(mesh, out_groups, &mut owner, watch);
    pass(5)?;
    // neighbours on one surface are one face: joined; then the groups still apart on one surface, supergroups
    let (out_groups, joined) = join_neighbours(mesh, out_groups, &mut owner, watch);
    pass(6)?;
    let mut out_groups = out_groups;
    let mut supergroups = find_supergroups(mesh, &out_groups, watch);
    pass(7)?;
    adopt_shared(mesh, &mut out_groups, &supergroups);
    pass(8)?;
    // outlines as smooth as the surfaces allow (smooth.rs)
    if super::smooth::smooth_outlines(mesh, &mut out_groups, &mut owner, watch) > 0 {
        // a supergroup's members may have taken facets: its deviation is its members' worst on its surface
        refresh(&mut supergroups, &out_groups);
        // a group that gave facets away may now be held by a simpler type (00003485_000: a chamfer that held a
        // facet of its hole as a torus is a cone without it)
        super::refine::simplest_types(mesh, &mut out_groups, watch);
    }
    pass(9)?;
    // what still has no analytic surface: its freeform form (an extrusion, ...) and B-spline surface
    super::freeform::describe_freeform(mesh, &mut out_groups);
    pass(10)?;
    // a patch painted with an analytic face beside it: the two apart (refine.rs)
    let split = super::refine::split_patches(mesh, &mut out_groups, &mut owner, watch);
    pass(11)?;
    // with the freeform surfaces fitted, an extrusion takes back what a neighbour took of it (ids unchanged)
    let refined = super::refine::give_to_extrusions(mesh, &mut out_groups, &mut owner, watch);
    pass(12)?;
    // what still has no surface, painted again from its exact neighbours (refine.rs)
    let repainted = super::refine::repaint_patches(mesh, &mut out_groups, &mut owner, watch);
    pass(13)?;
    // a fillet of a few chords still with no surface: the cylinder its tangent neighbours pin down (refine.rs)
    let filleted = super::refine::fillet_patches(mesh, &mut out_groups, &mut owner, watch);
    pass(14)?;
    // a fillet meshed as one chord along it, its arc showing only at its ends (refine.rs)
    let chords = super::refine::chord_fillets(mesh, &mut out_groups, &mut owner, watch);
    pass(15)?;
    // a small hole meshed with a few uneven chords: the cylinder on the axis of a cylinder found (refine.rs)
    let coaxial = super::refine::coaxial_cylinders(mesh, &mut out_groups, &mut owner, watch);
    pass(16)?;
    // a fillet's bends meshed with too few rows to fit: the tori going on from its pieces found (refine.rs)
    let spined = super::refine::continue_fillets(mesh, &mut out_groups, &mut owner, watch);
    if chords + coaxial + spined > 0 {
        leave_supergroups(&mut out_groups, &mut supergroups);
    }
    pass(17)?;
    // a round's straight run meshed as a few planes: the cylinder going on from the torus or sphere beside it
    let continued = super::refine::round_continuations(mesh, &mut out_groups, &mut owner, watch);
    pass(18)?;
    // a curved surface its few vertex directions do not pin down, its facets all on its exact neighbours' (refine.rs)
    let given_back = super::refine::give_back_undetermined(mesh, &mut out_groups, &mut owner, watch);
    pass(19)?;
    if refined + split + repainted + filleted + chords + coaxial + spined + continued + given_back > 0 {
        drop_empty(&mut out_groups, &mut supergroups, &mut owner);
        refresh(&mut supergroups, &out_groups);
    }
    // members of one supergroup the passes above brought together are one face
    let (out_groups, supergroups, touching) = super::supergroup::join_touching_members(mesh, out_groups, supergroups, &mut owner);
    let joined = joined + touching;
    pass(20)?;
    // a group on a surface of no plausible size (a torus of a thousand on a small hole) takes a plausible type
    let mut out_groups = out_groups;
    super::refine::plausible_types(mesh, &mut out_groups);
    let found = Faces { groups: out_groups, supergroups, owner };
    // a flat end, its rim on the last circle of the row beside it: apart from it in every choice, for a row running on
    // over the flat end is not the mesh's shape
    let mut parted = found.clone();
    let mut beside = super::refine::end_slivers(mesh, &mut parted.groups, &mut parted.owner);
    let slivers = !beside.is_empty();
    beside.extend(super::refine::flat_ends(mesh, &mut parted.groups, &mut parted.owner));
    let mut choices: Vec<(usize, Faces)> = ruled(mesh, parted.clone()).into_iter().enumerate().collect();
    if slivers {
        // the round keeps the few thin triangles it holds of the end
        let mut kept = found;
        super::refine::flat_ends(mesh, &mut kept.groups, &mut kept.owner);
        choices.extend(ruled(mesh, kept).into_iter().enumerate());
        choices.sort_by_key(|(steps_undone, _)| *steps_undone);
    }
    if !beside.is_empty() {
        // last, the rows beside the ends as facets, which the conversion says
        for g in beside {
            if let Some(g) = parted.groups.get_mut(g) {
                super::refine::leave_as_facets(g);
            }
        }
        choices.extend(ruled(mesh, parted).into_iter().enumerate());
    }
    let mut painted = None;
    for (_, Faces { mut groups, supergroups, mut owner }) in choices.into_iter().rev() {
        // the arc through the three circles of two bands holds their vertices as the two cones do: unevenly turning
        // bands are the cones, and a torus that may as well be two is marked for the conversion to say so
        super::refine::part_uneven_bands(mesh, &mut groups, &mut owner);
        let unpainted = owner.iter().filter(|o| **o < 0).count();
        let mut or_else = painted.map(Box::new);
        // a round the mesh shows, in two uneven rows, may be refused by the kernel where its two cones are not
        if let Some((groups, owner)) = super::refine::without_made_rounds(mesh, &groups, &owner) {
            let supergroups = supergroups.clone();
            or_else = Some(Box::new(Painted { groups, owner, fills, second_opinions: seconds, absorbed, unpainted, joined, supergroups, or_else }));
        }
        painted = Some(Painted { groups, owner, fills, second_opinions: seconds, absorbed, unpainted, joined, supergroups, or_else });
    }
    let Some(painted) = painted else { return Err(super::watch::Error::Refused("the mesh has no faces to paint".into())) };
    pass(21)?;
    Ok(painted)
}

/// The faces of a painting: its groups, the surfaces some share, and the group of each facet.
#[derive(Clone)]
struct Faces {
    groups: Vec<Group>,
    supergroups: Vec<SuperGroup>,
    owner: Vec<i64>,
}

/// `faces` with the rows of facets read as what they lie along (row_readings), the likeliest reading first. One row of
/// facets painted as several cones and cylinders side by side is one face round the axis of the flat end; the readings of
/// `faces` without that come between its own, so that where the kernel's check refuses one, the next is as far read.
fn ruled(mesh: &Mesh, faces: Faces) -> Vec<Faces> {
    let mut whole = faces.clone();
    if super::refine::parted_rows(mesh, &mut whole.groups, &mut whole.owner) == 0 {
        return row_readings(mesh, faces);
    }
    leave_supergroups(&mut whole.groups, &mut whole.supergroups);
    drop_empty(&mut whole.groups, &mut whole.supergroups, &mut whole.owner);
    let mut choices: Vec<(usize, Faces)> = [whole, faces].into_iter().flat_map(|f| row_readings(mesh, f).into_iter().enumerate()).collect();
    choices.sort_by_key(|(steps_undone, _)| *steps_undone);
    choices.into_iter().map(|(_, f)| f).collect()
}

/// `faces` with its bands and single rows read as what they lie along: the whole of it first, then without its last step,
/// and so on back to `faces` themselves, where a step changed something.
fn row_readings(mesh: &Mesh, mut faces: Faces) -> Vec<Faces> {
    let mut choices = Vec::new();
    // two rows of vertices round one axis lie on a sphere too: a band whose facets cut across that sphere is the
    // cylinder or cone they lie along, and so are groups on one sphere, or on a ring without a hole, that together are
    // one row
    let before = faces.clone();
    if super::refine::ruled_bands(mesh, &mut faces.groups) + super::refine::single_rows(mesh, &mut faces.groups, &mut faces.owner) > 0 {
        choices.push(before);
        leave_supergroups(&mut faces.groups, &mut faces.supergroups);
        drop_empty(&mut faces.groups, &mut faces.supergroups, &mut faces.owner);
    }
    // a shaft and the first row of the round at its end are on one torus too, though not on the round's: the rows of
    // the groups beside it tell
    let before = faces.clone();
    if super::refine::round_beside_bands(mesh, &mut faces.groups, &mut faces.owner) > 0 {
        choices.push(before);
        drop_empty(&mut faces.groups, &mut faces.supergroups, &mut faces.owner);
    }
    choices.push(faces);
    choices.reverse();
    choices
}

/// Groups left with no facets (a patch split_patches gave to its neighbours) are dropped, the rest renumbered in order
/// and the supergroups' members with them.
fn drop_empty(groups: &mut Vec<Group>, supergroups: &mut [SuperGroup], owner: &mut [i64]) {
    if groups.iter().all(|g| !g.tris.is_empty()) {
        return;
    }
    let mut id = vec![usize::MAX; groups.len()];
    let mut next = 0;
    for (old, g) in groups.iter().enumerate() {
        if !g.tris.is_empty() {
            id[old] = next;
            next += 1;
        }
    }
    groups.retain(|g| !g.tris.is_empty());
    for (i, g) in groups.iter_mut().enumerate() {
        g.id = i;
        for &t in &g.tris {
            owner[t] = i as i64;
        }
    }
    for sg in supergroups.iter_mut() {
        sg.members = sg.members.iter().filter_map(|&m| id.get(m).copied().filter(|&i| i != usize::MAX)).collect();
    }
}

/// Members a pass took out of their supergroups (`supergroup` None) leave them; a supergroup left with fewer than two
/// members is none, and the rest are numbered again in order.
fn leave_supergroups(groups: &mut [Group], supergroups: &mut Vec<SuperGroup>) {
    for sg in supergroups.iter_mut() {
        sg.members.retain(|&m| groups.get(m).is_some_and(|g| g.supergroup == Some(sg.id)));
        if sg.members.len() < 2 {
            for &m in &sg.members {
                if let Some(g) = groups.get_mut(m) {
                    g.supergroup = None;
                }
            }
            sg.members.clear();
        }
    }
    supergroups.retain(|sg| !sg.members.is_empty());
    for (i, sg) in supergroups.iter_mut().enumerate() {
        sg.id = i;
        for &m in &sg.members {
            if let Some(g) = groups.get_mut(m) {
                g.supergroup = Some(i);
            }
        }
    }
}

/// A supergroup's deviation is its members' worst on its surface: refreshed after they take facets.
fn refresh(supergroups: &mut [SuperGroup], groups: &[Group]) {
    for sg in supergroups.iter_mut() {
        sg.max_deviation = sg.members.iter().map(|&m| groups[m].max_deviation).fold(0.0, f64::max);
    }
}

/// On a mostly exact part, a group further than this (x the diagonal) from its surface is freeform.
pub const FREEFORM_DEV: f64 = 1e-4;

/// FREEFORM FACES. Growth takes a B-spline face as whatever primitive explains it loosely (a cone, a torus): on a CAD
/// mesh, where the faces' vertices lie on their surfaces, such a group stands out by its distance. When most of the
/// part's area is in exact groups (within the tolerance, Mesh::exact), each group further than FREEFORM_DEV from its surface is untyped, the
/// way the studio's export treats a face with no analytic surface (it fits a B-spline). On the watch stand the
/// groups fall either side of a gap: 7e-5 at most, then 2e-4 and up. A scanned or game mesh has no exact majority
/// and keeps its types.
fn mark_freeform(mesh: &Mesh, groups: &mut [Group]) {
    let area = |g: &Group| g.tris.iter().map(|&t| mesh.areas[t]).sum::<f64>();
    let total: f64 = groups.iter().map(area).sum();
    let exact: f64 = groups.iter().filter(|g| g.fit.is_some() && g.max_deviation <= mesh.exact()).map(area).sum();
    if !(total > 0.0) || exact < 0.5 * total {
        return;
    }
    for g in groups.iter_mut() {
        if g.fit.is_some() && g.max_deviation > FREEFORM_DEV * mesh.diagonal {
            g.kind = None;
            g.fit = None;
            g.max_deviation = f64::NAN;
            g.typed_by = "freeform (no surface fits it exactly)";
        }
    }
}

/// How many groups of each type: plane, cylinder, cone, sphere, torus, then untyped.
pub fn type_counts(groups: &[Group]) -> [usize; 6] {
    let mut counts = [0usize; 6];
    for g in groups {
        counts[g.kind.map_or(5, |k| k.rank())] += 1;
    }
    counts
}

/// The type a finished group exports as (paintCore.typeFinalGroup): the classifier's type replaces the painted one only
/// when it fits every vertex within EXACT_TYPE_BAR x the diagonal, on at least 3 x its degrees of freedom vertices; an
/// untyped group takes the classifier's type; one or two facets painted curved become a plane when they are flat.
pub fn type_final_group(tris: &[usize], mesh: &Mesh, painted: Option<Kind>) -> (Option<Kind>, &'static str) {
    let keep = (painted, "fill");
    if tris.len() < 3 {
        if painted.is_some_and(|k| !k.curved()) || tris.is_empty() {
            return keep;
        }
        if let Some(plane) = fit_region_as(Kind::Plane, tris, mesh) {
            let d = worst_distance(tris, mesh, &plane.surface, f64::INFINITY);
            if d <= 5e-4 * mesh.diagonal {
                return (Some(Kind::Plane), "small flat");
            }
        }
        return keep;
    }
    let Some(c) = classify(tris, mesh) else {
        return keep;
    };
    let Some(p) = painted else {
        return (Some(c.kind()), "classifier");
    };
    if c.kind() == p {
        return keep;
    }
    let d = vertex_distances(tris, mesh, &c.surface);
    let worst = d.iter().copied().fold(0.0, f64::max);
    if worst <= EXACT_TYPE_BAR * mesh.diagonal && d.len() >= 3 * c.kind().dof() {
        return (Some(c.kind()), "exact rule");
    }
    keep
}
