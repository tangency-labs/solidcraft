//! The source's faceted solid: adjacent triangles on one seed plane become one face.
//! Directed source edges retain their subdivisions and material strands at shared vertices.
//!
//! Deviations: no upstream counterpart. No recursion; all walks are source-count bounded.

use solidcore_kernel::math::det;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::Write as _;

use solidcore_faceted::mesh_reduce::nesting::{Facets, met_shells_of};
use solidcore_kernel::curve::curve::Curve;
use solidcore_kernel::curve::line::Line;
use solidcore_kernel::geom::assert_array::labels;
use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::mass::integrator::properties::no_unsure_region;
use solidcore_kernel::math::Vec3;
use solidcore_kernel::query::poly::{PolyBrep, PolyEdgeId};
use solidcore_kernel::query::poly_properties::poly_brep_compute_volume;
use solidcore_kernel::topology::brep::is_manifold_solid;
use solidcore_kernel::topology::brep::validation::{CheckLevel, check_brep};
use solidcore_kernel::{Brep, Result};

use super::geometry::{MeshPlane, normalize};
use super::topology::{self, Face, Region, Side};
use super::{ReconstructionError, TriMesh, invalid, native};

const COPLANAR: f64 = 1e-7;
const INVALID_GEOMETRY: &str = "faceted solid failed geometry validation";
/// The body check's test that an inner shell lies inside its outer shell, in [`labels::BREP`].
const INNER_SHELL_INSIDE: usize = 12;
type Owners = BTreeMap<(u32, u32), usize>;
type SourceShells = (Vec<Vec<usize>>, Vec<f64>, Vec<Vec<usize>>);

fn point(mesh: &TriMesh, i: u32) -> Result<Vec3> {
    mesh.positions
        .get(i as usize)
        .copied()
        .ok_or_else(|| invalid("missing facet vertex"))
}
fn triangle(mesh: &TriMesh, i: usize) -> Result<[u32; 3]> {
    mesh.triangles
        .get(i)
        .copied()
        .ok_or_else(|| invalid("missing facet triangle"))
}
fn sides([a, b, c]: [u32; 3]) -> [(u32, u32); 3] {
    [(a, b), (b, c), (c, a)]
}

/// Retain the original triangle shell, sharing the source's exact edge topology.
pub(super) fn build(
    k: &mut Kernel,
    mesh: &TriMesh,
) -> std::result::Result<Brep, ReconstructionError> {
    let mut touching = BTreeMap::<(u32, u32), Vec<usize>>::new();
    let mut owner = Owners::new();
    for (i, &t) in mesh.triangles.iter().enumerate() {
        for (a, b) in sides(t) {
            touching.entry((a.min(b), a.max(b))).or_default().push(i);
            owner.insert((a, b), i);
        }
    }
    let mut groups = vec![None; mesh.triangles.len()];
    let mut planes = Vec::new();
    for seed in 0..mesh.triangles.len() {
        if groups.get(seed).copied().flatten().is_some() {
            continue;
        }
        k.check_cancelled("reconstruct mesh")?;
        let [a, b, c] = triangle(mesh, seed)?;
        let (a, b, c) = (point(mesh, a)?, point(mesh, b)?, point(mesh, c)?);
        let n = normalize((b - a).cross(c - a)).ok_or_else(|| invalid("degenerate facet"))?;
        let group = planes.len();
        let distance = n.dot(a);
        planes.push((n, distance));
        *groups
            .get_mut(seed)
            .ok_or_else(|| invalid("missing facet group"))? = Some(group);
        let mut queue = vec![seed];
        while let Some(t) = queue.pop() {
            for (a, b) in sides(triangle(mesh, t)?) {
                for &u in touching.get(&(a.min(b), a.max(b))).into_iter().flatten() {
                    if groups.get(u).copied().flatten().is_some() {
                        continue;
                    }
                    let [p, q, r] = triangle(mesh, u)?;
                    let (p, q, r) = (point(mesh, p)?, point(mesh, q)?, point(mesh, r)?);
                    let coplanar = [p, q, r]
                        .iter()
                        .all(|v| (n.dot(*v) - distance).abs() <= COPLANAR);
                    // A coplanar neighbour facing the other way is the far side of a fold.
                    if coplanar && (q - p).cross(r - p).dot(n) > 0. {
                        *groups
                            .get_mut(u)
                            .ok_or_else(|| invalid("missing facet group"))? = Some(group);
                        queue.push(u);
                    }
                }
            }
        }
    }
    split_touching_loop_groups(k, mesh, &mut groups, &mut planes)?;
    let mut uses = BTreeMap::<(usize, (u32, u32)), Vec<(u32, u32)>>::new();
    for (i, &t) in mesh.triangles.iter().enumerate() {
        let g = groups
            .get(i)
            .copied()
            .flatten()
            .ok_or_else(|| invalid("missing facet group"))?;
        for (a, b) in sides(t) {
            uses.entry((g, (a.min(b), a.max(b))))
                .or_default()
                .push((a, b));
        }
    }
    let mut rims = vec![Vec::new(); planes.len()];
    for ((g, _), directed) in uses {
        if let [side] = directed.as_slice() {
            rims.get_mut(g)
                .ok_or_else(|| invalid("missing facet rim"))?
                .push(*side);
        }
    }
    let mut faces = Vec::new();
    let mut polygons = Vec::new();
    for (g, sides) in rims.iter().enumerate() {
        let &(normal, _) = planes
            .get(g)
            .ok_or_else(|| invalid("missing facet plane"))?;
        let loops = face_loops(mesh, sides, &owner, normal)?;
        let outer = loops.first().map_or(&[][..], Vec::as_slice);
        let first = outer
            .first()
            .copied()
            .ok_or_else(|| invalid("empty facet boundary"))?;
        let frame = MeshPlane::from_normal(first, normal)
            .ok_or_else(|| invalid("invalid facet plane"))?
            .frame();
        let domain = native::plane_bounds(&frame, loops.iter().flatten().copied())?;
        let support = plane_support_bounds(
            k,
            &frame,
            domain,
            outer,
            topology::ZONE,
            topology::COINCIDENT,
        );
        let surface = native::plane_surface(&frame, &support);
        polygons.push(loops.clone());
        let mut wires = Vec::new();
        for lp in loops {
            let mut wire = Vec::new();
            for (&a, &b) in lp.iter().zip(lp.iter().cycle().skip(1)).take(lp.len()) {
                wire.push(Side::new(Curve::from(Line::create_line_segment(
                    3, a, b, None,
                )?)));
            }
            wires.push(wire);
        }
        faces.push(Face {
            loops: wires,
            surface,
            domain,
            forward: true,
        });
    }
    let (shells, volumes, triangles) = shells(mesh, &touching, &groups)?;
    let outer: Vec<_> = volumes
        .iter()
        .enumerate()
        .filter_map(|(i, &v)| (v > 0.).then_some(i))
        .collect();
    let holders = check_crossings(k, mesh, &mesh.triangles, &outer, &volumes, &triangles)?;
    let cavities = assign_cavities(k, mesh, &outer, &volumes, &triangles, &holders)?;
    let mut regions = vec![Region {
        void: true,
        shells: outer.clone(),
    }];
    for &o in &outer {
        let inner = cavities
            .get(o)
            .ok_or_else(|| invalid("missing shell cavities"))?;
        let mut list = vec![o];
        list.extend(inner);
        regions.push(Region {
            void: false,
            shells: list,
        });
        for &c in inner {
            regions.push(Region {
                void: true,
                shells: vec![c],
            });
        }
    }
    let rebuilt = polygonal_volume(k, &polygons, &shells)?;
    let mut body = topology::build(k, faces, &shells, &regions)?;
    validate(k, &mut body)?;
    no_unsure_region(&body)?;
    let original = mesh.volume();
    if !original.is_finite()
        || original <= 0.
        || !rebuilt.is_finite()
        || rebuilt <= 0.
        || (rebuilt - original).abs() > original.abs() * 1e-6 + COPLANAR * det::powi(mesh.size(), 2)
    {
        return Err(invalid("faceted volume differs from the source mesh").into());
    }
    Ok(body)
}

/// How far a text file with three decimals (in millimetres) moves a coordinate: half a unit in
/// its last place.
pub(super) const TEXT_DECIMALS_ROUNDING: f64 = 5e-4;

/// How far a text file with six significant digits (`%.6g`, an ASCII STL) moves a coordinate, as
/// a share of the coordinate: half a unit in the sixth digit.
pub(super) const TEXT_DIGITS_ROUNDING: f64 = 5e-6;

/// Refuse a cavity that crosses an outer shell and lies in no other, whatever the order of the
/// facets. One point of a cavity finds the solid that holds it ([`assign_cavities`]), and one ray
/// from it proves it inside in the body check ([`validate`]): either speaks for the whole cavity
/// only when that solid's shell does not cross it. Returns, for each cavity that some outer shell
/// crosses, the outer shells that hold it whole. `joined`: the facets over the corners that close
/// their shells, the mesh's own but where near corners had to be joined ([`Facets::joined`]).
pub(super) fn check_crossings(
    k: &Kernel,
    mesh: &TriMesh,
    joined: &[[u32; 3]],
    outer: &[usize],
    volumes: &[f64],
    triangles: &[Vec<usize>],
) -> std::result::Result<BTreeMap<usize, BTreeSet<usize>>, ReconstructionError> {
    let cavities: Vec<_> = volumes
        .iter()
        .enumerate()
        .filter_map(|(i, &v)| (v < 0.).then_some(i))
        .collect();
    // A file rounds each coordinate before it is read. The coarsest are text files: three
    // decimals move a coordinate by up to half a thousandth of a millimetre, six significant
    // digits (`%.6g`) by up to 5e-6 of its size. Single precision (a binary STL) moves it by half
    // a unit in its last place, less than either. A corner then moves by at most the root of 3
    // times that, and two facets that touched pass through each other by at most twice as much.
    // The size is that of the two facets' own coordinates: a shell far away does not make a deep
    // crossing a touch.
    let rounding = |wall: &[[f64; 3]; 3], facet: &[[f64; 3]; 3]| {
        let largest = wall
            .iter()
            .chain(facet)
            .flatten()
            .fold(0f64, |m, c| m.max(c.abs()));
        2. * 3f64.sqrt() * TEXT_DECIMALS_ROUNDING.max(TEXT_DIGITS_ROUNDING * largest)
    };
    let facets = Facets {
        positions: &mesh.positions,
        triangles: &mesh.triangles,
        joined,
    };
    let met = met_shells_of(facets, triangles, &cavities, outer, rounding, || {
        k.check_cancelled("reconstruct mesh").is_err()
    })?;
    let mut holders = BTreeMap::new();
    for (&cavity, met) in cavities.iter().zip(&met) {
        if !met.values().any(|beside| beside.crosses()) {
            continue;
        }
        // Whether another solid holds it: the side it is on where the two meet says so, or else
        // the side of a point inside it, of a solid larger than it. A corner of it would not do: it
        // can be the one point where the two touch, on that solid's surface (#38132 review).
        let own = triangles.get(cavity).map_or(&[][..], Vec::as_slice);
        let place = match super::shells::middle(k, mesh, own)? {
            Some(place) => place,
            None => first_corner(mesh, triangles, cavity)?,
        };
        let size = |shell: usize| volumes.get(shell).map_or(0., |v| v.abs());
        let mut holding = BTreeSet::new();
        for &o in outer {
            k.check_cancelled("reconstruct mesh")?;
            let holds = if let Some(beside) = met.get(&o) {
                !beside.outside
            } else {
                let shell = triangles.get(o).map_or(&[][..], Vec::as_slice);
                size(o) > size(cavity) && winding(mesh, shell, place)?.abs() > 0.5
            };
            if holds {
                holding.insert(o);
            }
        }
        if holding.is_empty() {
            let label = labels::BREP
                .get(INNER_SHELL_INSIDE)
                .ok_or_else(|| invalid("missing check label"))?;
            let message = label.message.unwrap_or_default();
            return Err(ReconstructionError::FacetedValidity {
                check: INVALID_GEOMETRY,
                detail: Some(format!(
                    "{}: {message}: the two shells cross: {}",
                    label.name,
                    placed(mesh, triangles, cavity)
                )),
            });
        }
        holders.insert(cavity, holding);
    }
    Ok(holders)
}

/// Which shell of the mesh a refusal is about, and where it is: its number in the order of the
/// shells' first facets, and the middle of its box.
pub(super) fn placed(mesh: &TriMesh, shells: &[Vec<usize>], shell: usize) -> String {
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    let facets = shells.get(shell).map_or(&[][..], Vec::as_slice);
    let corners = facets
        .iter()
        .filter_map(|&i| mesh.triangles.get(i))
        .flatten();
    for p in corners.filter_map(|&v| mesh.positions.get(v as usize)) {
        for ((lo, hi), c) in lo.iter_mut().zip(&mut hi).zip(p.to_array()) {
            *lo = lo.min(c);
            *hi = hi.max(c);
        }
    }
    let [x, y, z] = [0, 1, 2].map(|i: usize| match (lo.get(i), hi.get(i)) {
        (Some(lo), Some(hi)) => (lo + hi) * 0.5,
        _ => 0.,
    });
    format!(
        "shell {} of {}, around ({x:.1}, {y:.1}, {z:.1}) mm",
        shell + 1,
        shells.len()
    )
}

/// The point that speaks for a shell: the first corner of its first triangle.
fn first_corner(mesh: &TriMesh, triangles: &[Vec<usize>], shell: usize) -> Result<Vec3> {
    let i = triangles
        .get(shell)
        .and_then(|ts| ts.first())
        .and_then(|t| mesh.triangles.get(*t))
        .and_then(|t| t.first())
        .copied()
        .ok_or_else(|| invalid("empty cavity"))?;
    point(mesh, i)
}

fn validate(k: &mut Kernel, body: &mut Brep) -> std::result::Result<(), ReconstructionError> {
    let check = check_brep(k, body, CheckLevel::Level0)?;
    if !is_manifold_solid(body)? {
        return Err(ReconstructionError::FacetedValidity {
            check: "rebuilt facets do not form a manifold solid",
            detail: None,
        });
    }
    let (stage, reports) = if !check.pointers.is_passed() || check.assert_valid.is_none() {
        (
            "faceted solid failed topology validation",
            &check.pointer_reports,
        )
    } else if check.assert_valid == Some(false) {
        (INVALID_GEOMETRY, &check.reports)
    } else {
        return Ok(());
    };
    let detail = reports
        .reports()
        .iter()
        .find(|report| !report.ok && !report.is_warning())
        .map(|report| format_validity_failure(body, report));
    Err(ReconstructionError::FacetedValidity {
        check: stage,
        detail,
    })
}

/// The kernel's exact polygonal volume primitive, on the produced face loops. Faceted
/// validity and source-volume acceptance do not integrate thousands of planar surfaces.
fn polygonal_volume(k: &Kernel, faces: &[Vec<Vec<Vec3>>], shells: &[Vec<usize>]) -> Result<f64> {
    let mut poly = PolyBrep::new(k, 5e-7);
    let region = poly.add_region()?;
    let mut vertices = BTreeMap::new();
    let mut uses = BTreeMap::<(usize, usize), Vec<PolyEdgeId>>::new();
    for list in shells {
        let shell = poly.add_shell(region)?;
        for &fi in list {
            let face = poly.add_face(k, shell, 5e-7, None)?;
            for lp in faces
                .get(fi)
                .ok_or_else(|| invalid("missing polygonal facet"))?
            {
                let ploop = poly.start_poly_edge_loop(face)?;
                for (&a, &b) in lp.iter().zip(lp.iter().cycle().skip(1)).take(lp.len()) {
                    let mut at = |p: Vec3| -> Result<_> {
                        let key = (p.x.to_bits(), p.y.to_bits(), p.z.to_bits());
                        if let Some(&v) = vertices.get(&key) {
                            return Ok(v);
                        }
                        let v = poly.add_vertex(k, p, 5e-7)?;
                        let i = vertices.len();
                        vertices.insert(key, (i, v));
                        Ok((i, v))
                    };
                    let (ai, av) = at(a)?;
                    let (bi, _) = at(b)?;
                    let e = poly.add_poly_edge(k, ploop, 5e-7, a, b, av)?;
                    uses.entry((ai.min(bi), ai.max(bi))).or_default().push(e);
                }
                poly.finish_poly_edge_loop(ploop)?;
            }
        }
    }
    for pair in uses.values() {
        poly.link_radials(pair)?;
    }
    poly_brep_compute_volume(k, &mut poly)
}

/// Source triangles, grouped through edges; planar groups cannot cross those components.
fn shells(
    mesh: &TriMesh,
    touching: &BTreeMap<(u32, u32), Vec<usize>>,
    groups: &[Option<usize>],
) -> Result<SourceShells> {
    let mut seen = vec![false; mesh.triangles.len()];
    let (mut shells, mut volumes, mut triangles) = (Vec::new(), Vec::new(), Vec::new());
    for seed in 0..mesh.triangles.len() {
        if seen.get(seed).copied().unwrap_or(true) {
            continue;
        }
        let mut queue = vec![seed];
        let mut faces = BTreeSet::new();
        let mut ts = Vec::new();
        let mut volume = 0.;
        let [start, _, _] = triangle(mesh, seed)?;
        let origin = point(mesh, start)?;
        while let Some(i) = queue.pop() {
            let slot = seen
                .get_mut(i)
                .ok_or_else(|| invalid("missing shell triangle"))?;
            if *slot {
                continue;
            }
            *slot = true;
            let t = triangle(mesh, i)?;
            let [a, b, c] = t;
            volume += (point(mesh, a)? - origin)
                .dot((point(mesh, b)? - origin).cross(point(mesh, c)? - origin))
                / 6.;
            ts.push(i);
            faces.insert(
                groups
                    .get(i)
                    .copied()
                    .flatten()
                    .ok_or_else(|| invalid("missing shell face"))?,
            );
            for (a, b) in sides(t) {
                queue.extend(
                    touching
                        .get(&(a.min(b), a.max(b)))
                        .into_iter()
                        .flatten()
                        .copied(),
                );
            }
        }
        if !volume.is_finite() || volume == 0. {
            return Err(invalid("a closed shell encloses no volume"));
        }
        shells.push(faces.into_iter().collect());
        volumes.push(volume);
        triangles.push(ts);
    }
    Ok((shells, volumes, triangles))
}

/// Axis-aligned box of a closed shell, with a margin far above the winding sum's rounding noise.
pub(super) struct ShellBox {
    lo: [f64; 3],
    hi: [f64; 3],
    margin: f64,
}

impl ShellBox {
    /// `None` unless the shell is a closed cycle (every directed edge is matched by its reverse), has
    /// finite, moderate coordinates and resolves every vertex: only then is its winding number zero
    /// away from its box, so the filter is certain. Anything else keeps the full winding scan.
    pub(super) fn of(mesh: &TriMesh, triangles: &[usize]) -> Option<Self> {
        let mut forward = Vec::new();
        let mut backward = Vec::new();
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for &i in triangles {
            let t = mesh.triangles.get(i).copied()?;
            for (a, b) in sides(t) {
                forward.push((a, b));
                backward.push((b, a));
            }
            for v in t {
                let p = mesh.positions.get(v as usize)?;
                for (axis, c) in [p.x, p.y, p.z].into_iter().enumerate() {
                    if !c.is_finite() || c.abs() > 1e150 {
                        return None;
                    }
                    *lo.get_mut(axis)? = lo.get(axis)?.min(c);
                    *hi.get_mut(axis)? = hi.get(axis)?.max(c);
                }
            }
        }
        forward.sort_unstable();
        backward.sort_unstable();
        if forward.is_empty() || forward != backward {
            return None;
        }
        let scale = lo
            .iter()
            .zip(&hi)
            .map(|(l, h)| (h - l).max(l.abs()).max(h.abs()))
            .fold(0., f64::max);
        Some(Self {
            lo,
            hi,
            margin: scale * 1e-3,
        })
    }

    /// The box of a shell that is closed only once near corners are joined: `near` has its facets over
    /// the joined corners, `written` the same facets over their own, and after them the ones that
    /// joining folds away.
    ///
    /// Over the joined corners the shell winds round nothing beyond its box. Moving a facet's corners
    /// to where they were written sweeps a strip along each of its sides, so beyond the box the shell
    /// as written winds round a point by at most the solid angle of all strips and folded facets. A
    /// surface of the area `A`, no nearer than `m`, takes at most `A / (4 pi m^2)` of the full sphere,
    /// which a margin of `sqrt(A / pi)` keeps to a quarter, half of what counts as inside.
    pub(super) fn rounded_apart(
        near: &TriMesh,
        written: &TriMesh,
        shell: &[usize],
    ) -> Option<Self> {
        let place = |mesh: &TriMesh, i: usize| -> Option<[Vec3; 3]> {
            let t = mesh.triangles.get(i)?;
            let [a, b, c] = t.map(|v| mesh.positions.get(v as usize).copied());
            Some([a?, b?, c?])
        };
        let joined = |i: &usize| *i < near.triangles.len();
        let own: Vec<usize> = shell.iter().copied().filter(joined).collect();
        let mut bounds = Self::of(near, &own)?;
        let mut area = 0.;
        for i in shell {
            let now = place(written, *i)?;
            let [a, b, c] = now;
            if joined(i) {
                let [p, q, r] = place(near, *i)?;
                let moved = [a - p, b - q, c - r]
                    .iter()
                    .fold(0f64, |most, by| most.max(by.length()));
                let round = (q - p).length() + (r - q).length() + (p - r).length();
                area += moved * (round + 1.5 * moved);
            } else {
                area += (b - a).cross(c - a).length() / 2.;
            }
            for p in now {
                for (axis, c) in p.to_array().into_iter().enumerate() {
                    *bounds.lo.get_mut(axis)? = bounds.lo.get(axis)?.min(c);
                    *bounds.hi.get_mut(axis)? = bounds.hi.get(axis)?.max(c);
                }
            }
        }
        if !area.is_finite() {
            return None;
        }
        bounds.margin = bounds.margin.max((area / std::f64::consts::PI).sqrt());
        Some(bounds)
    }

    /// True only when `q` is certainly outside the shell's box, inflated by the margin.
    pub(super) fn excludes(&self, q: Vec3) -> bool {
        let c = [q.x, q.y, q.z];
        c.iter()
            .zip(self.lo.iter().zip(&self.hi))
            .any(|(&v, (&l, &h))| v.is_finite() && (v < l - self.margin || v > h + self.margin))
    }
}

/// Put each cavity (negative shell) into the smallest outer shell that winds around its first vertex;
/// equal volumes keep the earliest outer shell. Outer shells are visited by increasing volume then
/// index, so the first containing one is the original choice, and shells whose box excludes the
/// point are skipped: they cannot contain it, so only the winding of the others is evaluated.
fn assign_cavities(
    k: &Kernel,
    mesh: &TriMesh,
    outer: &[usize],
    volumes: &[f64],
    triangles: &[Vec<usize>],
    holders: &BTreeMap<usize, BTreeSet<usize>>,
) -> Result<Vec<Vec<usize>>> {
    let mut cavities = vec![Vec::new(); volumes.len()];
    let size = |o: usize| volumes.get(o).copied().unwrap_or(f64::INFINITY);
    let mut order = outer.to_vec();
    order.sort_by(|&a, &b| size(a).total_cmp(&size(b)).then(a.cmp(&b)));
    // A lone outer shell takes every cavity without any winding, so it needs no box.
    let boxes: Vec<Option<ShellBox>> = order
        .iter()
        .map(|&o| {
            if outer.len() == 1 {
                None
            } else {
                triangles.get(o).and_then(|ts| ShellBox::of(mesh, ts))
            }
        })
        .collect();
    for (i, &v) in volumes.iter().enumerate() {
        if v >= 0. {
            continue;
        }
        let q = first_corner(mesh, triangles, i)?;
        let mut found = None;
        for (visited, (&o, shell_box)) in order.iter().zip(&boxes).enumerate() {
            k.check_cancelled("reconstruct mesh")?;
            let holds = if let Some(known) = holders.get(&i) {
                known.contains(&o)
            } else if shell_box.as_ref().is_some_and(|b| b.excludes(q)) {
                false
            } else {
                outer.len() == 1
                    || winding(mesh, triangles.get(o).map_or(&[], Vec::as_slice), q)?.abs() > 0.5
            };
            if holds {
                found = Some((o, visited));
                break;
            }
        }
        let (o, visited) = found.ok_or_else(|| invalid("a cavity lies in no solid"))?;
        // The full scan observes cancellation once per outer shell.
        for _ in order.iter().skip(visited + 1) {
            k.check_cancelled("reconstruct mesh")?;
        }
        cavities
            .get_mut(o)
            .ok_or_else(|| invalid("missing cavity shell"))?
            .push(i);
    }
    Ok(cavities)
}

/// Bounds for the plane supporting a polygonal face. A transverse outer edge
/// with distinct endpoint zones can establish a width within the kernel's seam
/// tolerance. In that case pad the support while keeping the supplied trim bounds.
#[must_use]
fn plane_support_bounds(
    k: &Kernel,
    frame: &solidcore_kernel::eval::Frame,
    trim: solidcore_kernel::geom::extent2d::Extent2d,
    outer: &[solidcore_kernel::math::Point3],
    endpoint_zone: f64,
    coincidence_tol: f64,
) -> solidcore_kernel::geom::extent2d::Extent2d {
    let seam_tol = solidcore_kernel::geom::tol::context_xsect_tol_3d(
        k,
        None,
        solidcore_kernel::geom::tol::SmallTopoType::NormalSize,
    );
    solidcore_kernel::prism::profile::plane_support_bounds(
        frame,
        trim,
        outer,
        seam_tol,
        endpoint_zone,
        coincidence_tol,
    )
}

/// Describe a failed check on rebuilt facets and identify its face when available.
#[must_use]
fn format_validity_failure(
    body: &Brep,
    report: &solidcore_kernel::geom::assert_array::AssertReport,
) -> String {
    let mut message = format!("{}: {}", report.name, report.format_log_message());
    if let Some(face) = solidcore_kernel::topology::brep::validation::reported_face(report) {
        let _ = write!(message, " (rebuilt face {}", u64::from(face.index()) + 1);
        if let Some(point) =
            solidcore_kernel::topology::face::p4::vertices(body, face, None, false, None)
                .ok()
                .and_then(|vertices| vertices.first().copied())
                .and_then(|vertex| solidcore_kernel::topology::vertex::point(body, vertex).ok())
        {
            let _ = write!(
                message,
                ", boundary vertex ({:.6}, {:.6}, {:.6}) mm",
                point.x, point.y, point.z
            );
        }
        message.push(')');
    }
    message
}

#[cfg(test)]
thread_local! {
    /// (calls, triangles walked) of `winding` on this thread, for the parity and count tests.
    pub(super) static WINDING_COUNTS: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

#[cfg(test)]
#[path = "faceted_cavities_tests.rs"]
mod cavities_tests;

/// The exact solid-angle integral of each planar source triangle, divided by a full sphere.
/// Only shell nesting reads it; the reconstructed faces remain the source's own facets.
pub(super) fn winding(mesh: &TriMesh, triangles: &[usize], q: Vec3) -> Result<f64> {
    #[cfg(test)]
    WINDING_COUNTS.with(|c| c.set((c.get().0 + 1, c.get().1 + triangles.len())));
    let mut corners = Vec::new();
    for &i in triangles {
        let [a, b, c] = triangle(mesh, i)?;
        corners.push([point(mesh, a)?, point(mesh, b)?, point(mesh, c)?]);
    }
    Ok(solidcore_faceted::mesh_reduce::volume::winding_number(
        corners, q,
    ))
}

/// Follow the strand reached by rotating through this group's incident source triangles.
fn face_loops(
    mesh: &TriMesh,
    sides: &[(u32, u32)],
    owner: &Owners,
    normal: Vec3,
) -> Result<Vec<Vec<Vec3>>> {
    let boundary: BTreeSet<_> = sides.iter().copied().collect();
    let mut used = BTreeSet::new();
    let mut loops = Vec::new();
    for &(start, into) in sides {
        if !used.insert((start, into)) {
            continue;
        }
        let (mut previous, mut current) = (start, into);
        let mut chain = vec![point(mesh, start)?];
        loop {
            chain.push(point(mesh, current)?);
            if chain.len() > sides.len() + 1 {
                return Err(invalid("a planar group's boundary does not close"));
            }
            let mut side = (previous, current);
            let mut next = None;
            for _ in 0..=mesh.triangles.len() {
                let &t = owner
                    .get(&side)
                    .ok_or_else(|| invalid("a facet side has no triangle"))?;
                let third = triangle(mesh, t)?
                    .into_iter()
                    .find(|&v| v != side.0 && v != side.1)
                    .ok_or_else(|| invalid("degenerate facet side"))?;
                if boundary.contains(&(current, third)) {
                    next = Some(third);
                    break;
                }
                side = (third, current);
            }
            let next = next.ok_or_else(|| invalid("a vertex has no way around its triangles"))?;
            used.insert((current, next));
            previous = current;
            if next == start {
                break;
            }
            current = next;
        }
        if chain.len() < 3 {
            return Err(invalid("a planar group's boundary has no loop"));
        }
        loops.push(chain);
    }
    let signed = |lp: &Vec<Vec3>| {
        lp.iter()
            .zip(lp.iter().cycle().skip(1))
            .take(lp.len())
            .fold(Vec3::ZERO, |v, (&a, &b)| v + a.cross(b))
            .dot(normal)
    };
    let outer = loops
        .iter()
        .position(|lp| signed(lp) > 0.)
        .ok_or_else(|| invalid("a planar group's boundary does not enclose it"))?;
    if let Some(index) = outer.checked_sub(1) {
        let (first, remaining) = loops
            .split_first_mut()
            .ok_or_else(|| invalid("a planar group has no boundary loops"))?;
        let outer_loop = remaining
            .get_mut(index)
            .ok_or_else(|| invalid("a planar group is missing its outer boundary loop"))?;
        std::mem::swap(first, outer_loop);
    }
    Ok(loops)
}

/// Split any planar triangle group whose boundary has a vertex with out-degree >= 2.
///
/// Two boundary loops of one face (outer boundary touching a hole, or two holes touching each
/// other) share a vertex iff that vertex starts at least two boundary edges of the group. Because
/// an oriented triangle emits at most one outgoing edge from any vertex, two outgoing boundary
/// edges at the same vertex always belong to two distinct triangles `t1 != t2`. Simultaneous
/// two-source BFS from `t1` and `t2` over the group's interior edges partitions the group into
/// strictly smaller edge-connected subgroups until every subgroup has boundary out-degree <= 1
/// everywhere, so no rebuilt face can have loops sharing a vertex (#34774).
fn split_touching_loop_groups(
    k: &Kernel,
    mesh: &TriMesh,
    groups: &mut [Option<usize>],
    planes: &mut Vec<(Vec3, f64)>,
) -> Result<()> {
    let initial_groups = planes.len();
    let mut by_group = vec![Vec::new(); initial_groups];
    for (tri_idx, group) in groups.iter().enumerate() {
        let g = group.ok_or_else(|| invalid("missing facet group"))?;
        by_group
            .get_mut(g)
            .ok_or_else(|| invalid("missing facet group"))?
            .push(tri_idx);
    }
    for (g, tris) in by_group.into_iter().enumerate() {
        k.check_cancelled("reconstruct mesh")?;
        let Some((t1, t2)) = first_pinch_seeds(mesh, &tris)? else {
            continue;
        };
        let plane = *planes
            .get(g)
            .ok_or_else(|| invalid("missing facet plane"))?;
        let mut pending = VecDeque::new();
        pending.push_back((tris, Some((t1, t2))));
        let mut finished = Vec::new();
        while let Some((comp, cached_seeds)) = pending.pop_front() {
            k.check_cancelled("reconstruct mesh")?;
            let seeds = match cached_seeds {
                Some(pair) => Some(pair),
                None => first_pinch_seeds(mesh, &comp)?,
            };
            let Some((seed_a, seed_b)) = seeds else {
                finished.push(comp);
                continue;
            };
            let adj = interior_adjacency(mesh, &comp)?;
            let mut side_of = BTreeMap::<usize, u8>::new();
            let mut queue = VecDeque::new();
            side_of.insert(seed_a, 0);
            side_of.insert(seed_b, 1);
            queue.push_back(seed_a);
            queue.push_back(seed_b);
            while let Some(cur) = queue.pop_front() {
                let Some(&side) = side_of.get(&cur) else {
                    continue;
                };
                for &nxt in adj.get(&cur).into_iter().flatten() {
                    if let std::collections::btree_map::Entry::Vacant(slot) = side_of.entry(nxt) {
                        slot.insert(side);
                        queue.push_back(nxt);
                    }
                }
            }
            let mut side_a = Vec::new();
            let mut side_b = Vec::new();
            for &tri in &comp {
                if side_of.get(&tri).copied() == Some(1) {
                    side_b.push(tri);
                } else {
                    side_a.push(tri);
                }
            }
            if side_a.is_empty() || side_b.is_empty() {
                finished.push(comp);
                continue;
            }
            for piece in connected_subgroups(&side_a, &adj)
                .into_iter()
                .chain(connected_subgroups(&side_b, &adj))
            {
                pending.push_back((piece, None));
            }
        }
        // Keep the first piece on the original group id; give each extra piece a fresh group id.
        for piece in finished.into_iter().skip(1) {
            let new_group = planes.len();
            planes.push(plane);
            for tri in piece {
                *groups
                    .get_mut(tri)
                    .ok_or_else(|| invalid("missing facet group"))? = Some(new_group);
            }
        }
    }
    Ok(())
}

/// Find two distinct triangles in `tris` that each own an outgoing boundary edge from the same
/// vertex, or `None` if every boundary vertex of `tris` has out-degree <= 1.
fn first_pinch_seeds(mesh: &TriMesh, tris: &[usize]) -> Result<Option<(usize, usize)>> {
    let mut edge_uses = BTreeMap::<(u32, u32), Vec<((u32, u32), usize)>>::new();
    for &tri in tris {
        for (a, b) in sides(triangle(mesh, tri)?) {
            edge_uses
                .entry((a.min(b), a.max(b)))
                .or_default()
                .push(((a, b), tri));
        }
    }
    let mut first_out = BTreeMap::<u32, usize>::new();
    for entries in edge_uses.values() {
        if let &[(side, tri)] = entries.as_slice() {
            if let Some(&prev) = first_out.get(&side.0) {
                if prev != tri {
                    return Ok(Some((prev, tri)));
                }
            } else {
                first_out.insert(side.0, tri);
            }
        }
    }
    Ok(None)
}

/// Build the dual adjacency of triangles in `tris` across edges shared inside `tris`.
fn interior_adjacency(mesh: &TriMesh, tris: &[usize]) -> Result<BTreeMap<usize, Vec<usize>>> {
    let mut edge_tris = BTreeMap::<(u32, u32), Vec<usize>>::new();
    for &tri in tris {
        for (a, b) in sides(triangle(mesh, tri)?) {
            edge_tris.entry((a.min(b), a.max(b))).or_default().push(tri);
        }
    }
    let mut adj = BTreeMap::<usize, Vec<usize>>::new();
    for incident in edge_tris.values() {
        if incident.len() < 2 {
            continue;
        }
        for (i, &u) in incident.iter().enumerate() {
            for &v in incident.iter().skip(i + 1) {
                if u != v {
                    adj.entry(u).or_default().push(v);
                    adj.entry(v).or_default().push(u);
                }
            }
        }
    }
    Ok(adj)
}

/// Split `subset` into edge-connected components using `adj`.
fn connected_subgroups(subset: &[usize], adj: &BTreeMap<usize, Vec<usize>>) -> Vec<Vec<usize>> {
    let members: BTreeSet<usize> = subset.iter().copied().collect();
    let mut seen = BTreeSet::new();
    let mut components = Vec::new();
    for &seed in subset {
        if !seen.insert(seed) {
            continue;
        }
        let mut comp = Vec::new();
        let mut queue = VecDeque::new();
        queue.push_back(seed);
        while let Some(cur) = queue.pop_front() {
            comp.push(cur);
            for &nxt in adj.get(&cur).into_iter().flatten() {
                if members.contains(&nxt) && seen.insert(nxt) {
                    queue.push_back(nxt);
                }
            }
        }
        components.push(comp);
    }
    components
}
