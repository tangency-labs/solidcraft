//! A closed mesh told apart into its separate parts, each with the hollows in it, for a fitter
//! that takes one closed surface at a time (Convert Mesh's Reconstruct method, #36008).
//!
//! A mesh file lists facets only: a plate of five parts, and one part with a hollow in it, are
//! both several closed shells. The shells are found through the sides two facets share. Which way
//! a shell is wound says whether it is the outside of a part or a hollow, as Convert Mesh's
//! Standard method reads it ([`super::faceted`]), and a hollow belongs to the smallest part
//! around it.
//!
//! Deviations: no upstream counterpart. No recursion.

use std::collections::{BTreeMap, BTreeSet};

use solidcore_faceted::mesh_reduce::volume::Volume;
use solidcore_kernel::Result;
use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::math::Vec3;

use super::faceted::{
    ShellBox, TEXT_DECIMALS_ROUNDING, TEXT_DIGITS_ROUNDING, check_crossings, placed, winding,
};
use super::geometry::normalize;
use super::{ReconstructionError, TriMesh, invalid, mesh_size};

/// Where a mesh is not closed as written, corners this share of its diagonal apart are one, as the
/// fitter joins them (untessellator's `weld`): what it reads as one body is one part here too.
const JOIN: f64 = 1e-6;

/// How many of a hollow's largest facets [`middle`] looks behind for a point inside it.
const MIDDLE_TRIES: usize = 8;

/// A separate part of a mesh, over corners of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct MeshPart {
    /// The corners the part's shells use, in the mesh's order and where the mesh has them.
    pub positions: Vec<Vec3>,
    /// The part's outside first, wound outward, then each hollow in it, wound into the hollow.
    pub shells: Vec<Vec<[u32; 3]>>,
}

/// The separate parts of the closed mesh `triangles` over `positions`, in the order of their
/// first facets, a hollow's counted too. Empty for a mesh of one closed surface, and for one whose surfaces are not all
/// closed and consistently wound: it stays whole, for its fitter to take or to refuse.
///
/// A mesh whose facets meet at the same corners, to the last digit, is told apart by them alone, so
/// a part or a hollow is kept however small it is beside the whole. Only where a file has corners
/// rounded apart are those within [`JOIN`] of the whole mesh taken for one, to find what belongs
/// together: the parts still have their corners as written, for the fitter to join on their own
/// scale, and every facet, also the ones that joining folds away ([`owners`]).
///
/// Parts that touch along an edge or share a whole face are told apart; so are parts that pass
/// through each other, which share no corner.
///
/// # Errors
/// A hollow that crosses the outside of a part and lies in no other, a shell wound as a hollow
/// that lies in no part, a part or a hollow so small beside a whole mesh with corners rounded apart
/// that all its own are joined into one, and cancellation.
pub fn separate_parts(
    k: &Kernel,
    positions: &[Vec3],
    triangles: &[[u32; 3]],
) -> std::result::Result<Vec<MeshPart>, ReconstructionError> {
    let Some(same) = joined(positions, triangles, written_at) else {
        return Ok(Vec::new());
    };
    k.check_cancelled("reconstruct mesh")?;
    let mesh_of = |triangles| TriMesh {
        positions: positions.to_vec(),
        triangles,
    };
    let mut mesh = mesh_of(same.kept);
    // Where each facet of `mesh`, and then each one folded away, stands in the file.
    let mut order = same.kept_at;
    // The same facets over the corners they have in the file, where `mesh` has others.
    let mut written = None;
    // The shell each facet belongs to that near corners fold away ([`owners`]).
    let mut folded_of = Vec::new();
    let mut lost = false;
    let mut shells = closed_shells(&mesh);
    if shells.is_none() {
        k.check_cancelled("reconstruct mesh")?;
        let corners = mesh.triangles.iter().flatten();
        let corners: Vec<Vec3> = corners
            .filter_map(|&i| positions.get(i as usize).copied())
            .collect();
        let grid = JOIN * mesh_size(&corners).max(1e-300);
        let cell = |c: f64| (c / grid + 0.5).floor() as i64;
        let near = joined(positions, &mesh.triangles, |p| p.to_array().map(cell));
        let Some(near) = near else {
            return Ok(Vec::new());
        };
        lost = loses_a_shell(positions, &near.folded)
            || loses_an_island(positions, &near, |p| p.to_array().map(cell));
        mesh.triangles = near.kept;
        let left = near.kept_at.iter().chain(&near.folded_at);
        order = left.filter_map(|&i| order.get(i).copied()).collect();
        shells = closed_shells(&mesh);
        if let (Some(shells), false) = (&shells, lost || near.folded.is_empty()) {
            let place = |p: Vec3| p.to_array().map(cell);
            folded_of = owners(positions, &near.written, &near.folded, shells, place)
                .ok_or_else(|| {
                    invalid("facets smaller than a millionth of the whole mesh lie between separate parts, and could belong to either: convert it without the parts far from it")
                })?;
        }
        // An open surface of its own that joining folded: a mesh that is not all closed stays whole.
        let of_no_shell = near.folded.iter().zip(&folded_of);
        let of_no_shell = of_no_shell.filter_map(|(facet, shell)| shell.is_none().then_some(facet));
        let open = !sides_left_open(positions, of_no_shell, written_at).is_empty();
        let shells = shells.iter().flatten();
        if open || has_a_loose_piece(positions, &near.written, &near.folded, shells, &folded_of) {
            return Ok(Vec::new());
        }
        // The folded facets after the ones that are left, as `folded_of` counts them.
        let mut facets = near.written;
        facets.extend(near.folded);
        written = Some(mesh_of(facets));
    }
    let Some(shells) = shells.filter(|shells| shells.len() > 1) else {
        return Ok(Vec::new());
    };
    // Facets folded flat on each other bound no part: the fitter says so. A thin part can be flat
    // over its joined corners alone, and is one still. Pinned by
    // `a_part_that_joining_flattens_is_still_a_part`.
    let bounds_nothing = |shell: &Vec<usize>| {
        let over_joined = volume(&mesh, shell);
        !over_joined.is_finite()
            || over_joined == 0.
                && written
                    .as_ref()
                    .is_none_or(|written| flat(written, shell, Rounding::Text))
    };
    if shells.iter().any(bounds_nothing) {
        return Ok(Vec::new());
    }
    if lost {
        return Err(invalid(
            "one of the separate parts, or a hollow in one, is smaller than a millionth of the whole mesh and would be lost: convert it without the parts far from it",
        )
        .into());
    }
    // A shell's own facets first, then the ones folded away: without those it would not be closed
    // over the corners it was written with.
    let left = mesh.triangles.len();
    let mut whole = shells;
    for (i, owner) in folded_of.into_iter().enumerate() {
        if let Some(shell) = owner.and_then(|shell: usize| whole.get_mut(shell)) {
            shell.push(left + i);
        }
    }
    // Which part a hollow is in is read off the corners as written, the ones the parts get: joining
    // can move a corner of a hollow from one part into another.
    let (mut mesh, mut near) = match written {
        Some(written) => (written, Some(mesh)),
        None => (mesh, None),
    };
    let mut volumes: Vec<f64> = whole.iter().map(|shell| volume(&mesh, shell)).collect();
    // So is which way round the mesh is written: joining can turn a shell a corner of which lies
    // close to the opposite face, and one large shell would then turn every other.
    if volumes.iter().sum::<f64>() < 0. {
        let near = near.iter_mut().flat_map(|near| &mut near.triangles);
        for triangle in mesh.triangles.iter_mut().chain(near) {
            let [a, b, c] = *triangle;
            *triangle = [a, c, b];
        }
        for v in &mut volumes {
            *v = -*v;
        }
    }
    let mut parts: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (shell, holder) in holders(k, &mesh, near.as_ref(), &whole, &volumes)?
        .into_iter()
        .enumerate()
    {
        match holder {
            Some(part) => parts.entry(part).or_default().push(shell),
            None => {
                parts.entry(shell).or_default();
            }
        }
    }
    // A part comes where the first of its facets stands in the file, also where that is one of a
    // hollow or one that joining folded away.
    let starts: Vec<Option<usize>> = whole
        .iter()
        .map(|shell| shell.iter().filter_map(|&i| order.get(i).copied()).min())
        .collect();
    let start = |shell: usize| starts.get(shell).copied().flatten();
    let first = |(outside, hollows): &(usize, Vec<usize>)| {
        let shells = std::iter::once(*outside).chain(hollows.iter().copied());
        shells.filter_map(start).min()
    };
    let mut parts: Vec<(usize, Vec<usize>)> = parts.into_iter().collect();
    parts.sort_by_key(first);
    let mut out = Vec::new();
    for (outside, hollows) in parts {
        k.check_cancelled("reconstruct mesh")?;
        let of_part = std::iter::once(outside).chain(hollows);
        out.push(part(&mesh, of_part.filter_map(|s| whole.get(s)))?);
    }
    Ok(out)
}

/// Facets over joined corners ([`joined`]).
struct Joined {
    /// The facets that still have three corners.
    kept: Vec<[u32; 3]>,
    /// Where each of them stood among the facets given.
    kept_at: Vec<usize>,
    /// The same facets over the corners they came with.
    written: Vec<[u32; 3]>,
    /// The facets that have not, over the corners they came with.
    folded: Vec<[u32; 3]>,
    /// Where each of these stood.
    folded_at: Vec<usize>,
}

/// Where a corner is to the last digit, 0 and -0 being one.
fn written_at(p: Vec3) -> [u64; 3] {
    p.to_array().map(|c| (c + 0.).to_bits())
}

/// `triangles` over `positions` with the corners of one `place` made one, the first of them. `None`
/// where a corner is not there or is not a finite point.
fn joined<P: Ord>(
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    place: impl Fn(Vec3) -> P,
) -> Option<Joined> {
    // A corner no facet uses is joined to none: it would take the place of one that is used, and
    // it may be no finite point.
    let mut used: Vec<u32> = triangles.iter().flatten().copied().collect();
    used.sort_unstable();
    used.dedup();
    let mut places = used
        .into_iter()
        .map(|i| {
            let p = *positions.get(i as usize)?;
            let finite = p.to_array().iter().all(|c| c.is_finite());
            finite.then(|| (place(p), i))
        })
        .collect::<Option<Vec<_>>>()?;
    places.sort_unstable();
    let mut first: Vec<u32> = (0u32..).take(positions.len()).collect();
    for same in places.chunk_by(|a, b| a.0 == b.0) {
        let &(_, one) = same.first()?;
        for &(_, i) in same {
            *first.get_mut(i as usize)? = one;
        }
    }
    let (mut kept, mut written, mut folded) = (Vec::new(), Vec::new(), Vec::new());
    let (mut kept_at, mut folded_at) = (Vec::new(), Vec::new());
    for (i, &own) in triangles.iter().enumerate() {
        let [a, b, c] = own;
        let (&a, &b, &c) = (
            first.get(a as usize)?,
            first.get(b as usize)?,
            first.get(c as usize)?,
        );
        if a != b && b != c && c != a {
            kept.push([a, b, c]);
            written.push(own);
            kept_at.push(i);
        } else {
            folded.push(own);
            folded_at.push(i);
        }
    }
    Some(Joined {
        kept,
        kept_at,
        written,
        folded,
        folded_at,
    })
}

/// Whether a whole shell of the mesh lies in the facets [`joined`] left out as `folded`: a closed one
/// that encloses something. A part or a hollow that small, beside parts far apart, would be gone
/// without a word, while a sliver between corners that are kept takes nothing away.
fn loses_a_shell(positions: &[Vec3], folded: &[[u32; 3]]) -> bool {
    let Some(same) = joined(positions, folded, written_at) else {
        return false;
    };
    let mesh = TriMesh {
        positions: positions.to_vec(),
        triangles: same.kept,
    };
    let Some(shells) = shells_of(&mesh, Across::Nothing, Rounding::Single) else {
        return false;
    };
    shells.iter().any(|(shell, closed)| {
        let corners: Vec<Vec3> = shell
            .iter()
            .filter_map(|&i| corners(&mesh, i))
            .flatten()
            .collect();
        let size = mesh_size(&corners);
        *closed && volume(&mesh, shell).abs() > 1e-9 * size * size * size
    })
}

/// Whether the facets [`joined`] left out hold a piece with no `place` in common with a kept facet,
/// and it is not flat. It is a part or a hollow of its own, also where its corners are rounded
/// apart, so that [`loses_a_shell`] finds it open.
fn loses_an_island<P: Ord + Copy>(
    positions: &[Vec3],
    near: &Joined,
    place: impl Fn(Vec3) -> P,
) -> bool {
    if near.folded.is_empty() {
        return false;
    }
    let place_of = |i: &u32| positions.get(*i as usize).map(|&p| place(p));
    // Which folded facets have a corner at each place.
    let mut at = BTreeMap::<P, Vec<usize>>::new();
    for (i, facet) in near.folded.iter().enumerate() {
        for p in facet.iter().filter_map(place_of) {
            at.entry(p).or_default().push(i);
        }
    }
    let kept: BTreeSet<P> = near
        .written
        .iter()
        .flatten()
        .filter_map(place_of)
        .filter(|p| at.contains_key(p))
        .collect();
    let mut seen = vec![false; near.folded.len()];
    for seed in 0..near.folded.len() {
        let (mut waiting, mut piece, mut alone) = (vec![seed], Vec::new(), true);
        while let Some(i) = waiting.pop() {
            let (Some(done), Some(&facet)) = (seen.get_mut(i), near.folded.get(i)) else {
                continue;
            };
            if std::mem::replace(done, true) {
                continue;
            }
            piece.push(facet);
            for p in facet.iter().filter_map(place_of) {
                alone &= !kept.contains(&p);
                // Taken out: each place is gone through once.
                waiting.extend(at.remove(&p).into_iter().flatten());
            }
        }
        if alone && encloses(positions, &piece) {
            return true;
        }
    }
    false
}

/// The shell each of the `folded` facets ([`joined`]) belongs to: a bevel narrower than the joining
/// grid is still part of its shell's surface, and without it the shell is open over the corners it
/// was written with. `None` for a flat piece that touches no shell and bounds nothing.
///
/// A facet belongs with the ones it shares a side with to the last digit, else a corner, else only a
/// near corner; pieces of folded facets go together. `None` for all where a piece meets two shells
/// alike: guessing would leave one of them open.
fn owners<P: Ord>(
    positions: &[Vec3],
    left: &[[u32; 3]],
    folded: &[[u32; 3]],
    shells: &[Vec<usize>],
    place: impl Fn(Vec3) -> P,
) -> Option<Vec<Option<usize>>> {
    let mut owner = vec![None; left.len()];
    for (s, shell) in shells.iter().enumerate() {
        for &i in shell {
            *owner.get_mut(i)? = Some(s);
        }
    }
    owner.resize(left.len() + folded.len(), None);
    let facets: Vec<[u32; 3]> = left.iter().chain(folded).copied().collect();
    let at = |i: u32| positions.get(i as usize).copied();
    let exact = |f: &[u32; 3]| f.map(|i| at(i).map(written_at));
    settle(&mut owner, &facets, |f| {
        let [a, b, c] = exact(f);
        [(a, b), (b, c), (c, a)].map(|(a, b)| if b < a { (b, a) } else { (a, b) })
    })?;
    settle(&mut owner, &facets, exact)?;
    settle(&mut owner, &facets, |f| f.map(|i| at(i).map(&place)))?;
    Some(owner.into_iter().skip(left.len()).collect())
}

/// Whether an open surface of its own is among the `folded` facets that have a shell ([`owners`]): it
/// was only near one, or meets it at a corner. A piece of a shell's surface closes one of the shell's
/// sides at least, over corners joined on the shell's own scale, where nothing of it folds that the
/// fitter would keep apart (#38132 review).
fn has_a_loose_piece<'a>(
    positions: &[Vec3],
    left: &[[u32; 3]],
    folded: &[[u32; 3]],
    shells: impl Iterator<Item = &'a Vec<usize>>,
    folded_of: &[Option<usize>],
) -> bool {
    let mut of_shell = BTreeMap::<usize, Vec<[u32; 3]>>::new();
    for (facet, shell) in folded.iter().zip(folded_of) {
        if let Some(shell) = *shell {
            of_shell.entry(shell).or_default().push(*facet);
        }
    }
    for (s, shell) in shells.enumerate() {
        let Some(own) = of_shell.get(&s) else {
            continue;
        };
        let mut facets: Vec<[u32; 3]> =
            shell.iter().filter_map(|&i| left.get(i).copied()).collect();
        facets.extend(own);
        let corners = facets.iter().flatten();
        let corners: Vec<Vec3> = corners
            .filter_map(|&i| positions.get(i as usize).copied())
            .collect();
        let grid = JOIN * mesh_size(&corners).max(1e-300);
        let place = |p: Vec3| p.to_array().map(|c| (c / grid + 0.5).floor() as i64);
        let of_all = sides_left_open(positions, facets.iter(), place);
        if of_all.is_empty() {
            continue;
        }
        // The facets that share a side, a piece at a time.
        let at = |i: u32| positions.get(i as usize).copied().map(place);
        let sides = |f: &[u32; 3]| {
            let [a, b, c] = f.map(at);
            [(a, b), (b, c), (c, a)].map(|(a, b)| if b < a { (b, a) } else { (a, b) })
        };
        let mut by_side = BTreeMap::<_, Vec<usize>>::new();
        for (i, facet) in own.iter().enumerate() {
            for side in sides(facet) {
                by_side.entry(side).or_default().push(i);
            }
        }
        let mut seen = BTreeSet::new();
        for seed in 0..own.len() {
            let mut waiting = vec![seed];
            let mut piece = Vec::new();
            while let Some(i) = waiting.pop() {
                let Some(facet) = own.get(i).filter(|_| seen.insert(i)) else {
                    continue;
                };
                piece.push(*facet);
                for side in sides(facet) {
                    // Taken out: each side is gone through once.
                    waiting.extend(by_side.remove(&side).into_iter().flatten());
                }
            }
            let open = sides_left_open(positions, piece.iter(), place);
            if !open.is_empty() && open.is_subset(&of_all) {
                return true;
            }
        }
    }
    false
}

/// The sides `facets` leave open, with the corners of one `place` taken for one: those run the one way
/// more often than the other. A facet that has two of its corners in one place runs its sides both ways.
fn sides_left_open<'a, P: Ord>(
    positions: &[Vec3],
    facets: impl Iterator<Item = &'a [u32; 3]>,
    place: impl Fn(Vec3) -> P + Copy,
) -> BTreeSet<(Option<P>, Option<P>)> {
    let at = |i: u32| positions.get(i as usize).copied().map(place);
    let mut runs = BTreeMap::new();
    for facet in facets {
        let [a, b, c] = *facet;
        for (a, b) in [(a, b), (b, c), (c, a)].map(|(a, b)| (at(a), at(b))) {
            if a < b {
                *runs.entry((a, b)).or_insert(0_i64) += 1;
            } else if b < a {
                *runs.entry((b, a)).or_insert(0_i64) -= 1;
            }
        }
    }
    let open = runs.into_iter().filter(|(_, over)| *over != 0);
    open.map(|(side, _)| side).collect()
}

/// Gives every piece of `facets` without an `owner` the one shell it meets, facets that have a key of
/// `keys` in common meeting. A piece that meets none stays without; `None` where one meets two.
fn settle<K: Ord>(
    owner: &mut [Option<usize>],
    facets: &[[u32; 3]],
    keys: impl Fn(&[u32; 3]) -> [K; 3],
) -> Option<()> {
    // The facets without an owner, and the shells, at each key such a facet has.
    let mut at = BTreeMap::<K, (Vec<usize>, BTreeSet<usize>)>::new();
    for (i, facet) in facets.iter().enumerate() {
        if owner.get(i)?.is_none() {
            for key in keys(facet) {
                at.entry(key).or_default().0.push(i);
            }
        }
    }
    if at.is_empty() {
        return Some(());
    }
    for (facet, shell) in facets.iter().zip(&*owner) {
        let Some(shell) = *shell else { continue };
        for key in keys(facet) {
            if let Some((_, shells)) = at.get_mut(&key) {
                shells.insert(shell);
            }
        }
    }
    let mut seen = vec![false; facets.len()];
    for seed in 0..facets.len() {
        if owner.get(seed)?.is_some() {
            continue;
        }
        let (mut waiting, mut piece, mut met) = (vec![seed], Vec::new(), BTreeSet::new());
        while let Some(i) = waiting.pop() {
            if std::mem::replace(seen.get_mut(i)?, true) {
                continue;
            }
            piece.push(i);
            for key in keys(facets.get(i)?) {
                // Taken out: each key is gone through once.
                if let Some((beside, shells)) = at.remove(&key) {
                    waiting.extend(beside);
                    met.extend(shells);
                }
            }
        }
        if met.len() > 1 {
            return None;
        }
        for i in piece {
            *owner.get_mut(i)? = met.first().copied();
        }
    }
    Some(())
}

/// Whether `facets` enclose something, measured from a corner of theirs: they need not close to the
/// last digit.
fn encloses(positions: &[Vec3], facets: &[[u32; 3]]) -> bool {
    let corners: Option<Vec<[Vec3; 3]>> = facets
        .iter()
        .map(|&[a, b, c]| {
            let at = |i: u32| positions.get(i as usize).copied();
            Some([at(a)?, at(b)?, at(c)?])
        })
        .collect();
    let Some(corners) = corners else {
        return false;
    };
    let Some(&[from, ..]) = corners.first() else {
        return false;
    };
    let size = mesh_size(&corners.concat());
    let six = corners.iter().map(|&[a, b, c]| {
        let (a, b, c) = (a - from, b - from, c - from);
        a.dot(b.cross(c))
    });
    six.sum::<f64>().abs() / 6. > 1e-9 * size * size * size
}

/// The shells of `mesh` where they are all closed ([`shells_of`]), `None` where one is not.
///
/// Parts that share a whole face meet with four facets at each side of it. Only where that leaves a shell
/// open are such sides told apart by where the material lies ([`Across`]): inside the facets, or, for a
/// mesh written inside out, outside them. The wrong one of the two folds the shared face flat on itself.
///
/// How far the file rounded the corners is not known, so each such side is read twice, as single
/// precision and as text round them, and the reading that gives the most shells is taken: a side read
/// the wrong way joins two parts, and never takes one apart into pieces that enclose something.
/// Pinned by `parts_that_share_a_whole_face_are_told_apart` and
/// `turned_parts_that_share_a_wall_are_told_apart_with_rounded_corners`.
fn closed_shells(mesh: &TriMesh) -> Option<Vec<Vec<usize>>> {
    let closed = |across, rounding| -> Option<Vec<Vec<usize>>> {
        shells_of(mesh, across, rounding)?
            .into_iter()
            .map(|(shell, closed)| closed.then_some(shell))
            .collect()
    };
    let solid = |shells: &Vec<Vec<usize>>, rounding| {
        shells.iter().all(|shell| !flat(mesh, shell, rounding))
    };
    closed(Across::Nothing, Rounding::Single)
        .or_else(|| {
            [Rounding::Single, Rounding::Text]
                .into_iter()
                .flat_map(|rounding| {
                    [Across::Inside, Across::Outside].map(|across| (across, rounding))
                })
                .filter_map(|(across, rounding)| closed(across, rounding))
                .filter(|shells| solid(shells, Rounding::Text))
                .reduce(|most, next| if next.len() > most.len() { next } else { most })
        })
        .or_else(|| {
            // Far from the origin a part can be smaller than what a few digits of text may move
            // its corners, and no reading passes. Of corners that close to single precision, only
            // the wrong side leaves a wall folded flat: where that tells the two sides apart, the
            // other one is right. Pinned by `parts_far_from_the_origin_that_share_a_wall`.
            let mut left = [Across::Inside, Across::Outside]
                .into_iter()
                .filter_map(|across| closed(across, Rounding::Single))
                .filter(|shells| solid(shells, Rounding::Single));
            let only = left.next()?;
            left.next().is_none().then_some(only)
        })
}

/// How far a file rounds the corners of a mesh.
#[derive(Clone, Copy, PartialEq)]
enum Rounding {
    /// To single precision, as a binary STL and most readers do.
    Single,
    /// To a few digits of text.
    Text,
}

impl Rounding {
    /// The most (mm) it moves a corner of a facet with these corners.
    fn of(self, corners: &[Vec3; 3]) -> f64 {
        let largest = corners
            .iter()
            .flat_map(|p| p.to_array())
            .fold(0f64, |m, c| m.max(c.abs()));
        let coordinate = match self {
            Rounding::Single => f64::from(f32::EPSILON) * 0.5 * largest,
            Rounding::Text => TEXT_DECIMALS_ROUNDING.max(TEXT_DIGITS_ROUNDING * largest),
        };
        3f64.sqrt() * coordinate
    }
}

/// Whether `shell` encloses no more than the `rounding` of its corners may: the two halves of a
/// shared wall, folded flat on each other. Moving every corner by `e` moves the volume
/// by up to `e` times the area.
fn flat(mesh: &TriMesh, shell: &[usize], rounding: Rounding) -> bool {
    let corners: Vec<[Vec3; 3]> = shell.iter().filter_map(|&i| corners_of(mesh, i)).collect();
    let Some(&[from, ..]) = corners.first() else {
        return true;
    };
    let (mut six, mut twice) = (0f64, 0f64);
    for facet in &corners {
        let &[a, b, c] = facet;
        let (a, b, c) = (a - from, b - from, c - from);
        six += a.dot(b.cross(c));
        twice += (b - a).cross(c - a).length() * rounding.of(facet);
    }
    let size = mesh_size(&corners.concat());
    six.abs() / 6. <= (twice / 2.).max(1e-9 * size * size * size)
}

/// The corners of a facet of `mesh`.
fn corners_of(mesh: &TriMesh, facet: usize) -> Option<[Vec3; 3]> {
    let &[a, b, c] = mesh.triangles.get(facet)?;
    let at = |i: u32| mesh.positions.get(i as usize).copied();
    Some([at(a)?, at(b)?, at(c)?])
}

/// How [`shells_of`] joins the facets of a side that more than two have.
#[derive(Clone, Copy, PartialEq)]
enum Across {
    /// Not at all: shells that touch along an edge stay apart.
    Nothing,
    /// Each with the next one behind it, so that a part's own facets go together.
    Inside,
    /// Each with the next one in front of it: the same for a mesh written inside out.
    Outside,
}

/// Two facets round a side lie on each other where their directions differ by less than the rounding of
/// their corners may turn the two, in quarter turns; by less than this in any case.
const ON_EACH_OTHER: f64 = 1e-9;
/// The most the rounding of a facet's corners counts for, in quarter turns: a sliver as thin as the
/// rounding has no direction.
const MOST_TURNED: f64 = 0.1;

/// The facets of `side` in pairs, each with the first facet the turn round the side meets behind it (or in
/// front of it) that runs the other way along the side: the two bound one wedge of material. Where two
/// facets lie on each other, the one that ends a wedge comes first. Empty where they do not pair up.
fn paired(
    mesh: &TriMesh,
    side: &[((u32, u32), bool, usize)],
    across: Across,
    rounding: Rounding,
) -> Vec<(usize, usize)> {
    let all = || -> Option<Vec<(usize, usize)>> {
        let &((from, to), ..) = side.first()?;
        let at = |i: u32| mesh.positions.get(i as usize).copied();
        let (start, end) = (at(from)?, at(to)?);
        let along = normalize(end - start)?;
        let length = (end - start).length();
        // which way a facet lies from the side, square to it, and how far the rounding of its
        // corners may have turned it: its third corner's, and the side's own carried on to there
        let lies = |facet: usize| {
            let corners = mesh.triangles.get(facet)?;
            let third = *corners.iter().find(|&&c| c != from && c != to)?;
            let to_it = at(third)? - start;
            let square = to_it - along * to_it.dot(along);
            let share = to_it.dot(along) / length;
            let moved = rounding.of(&corners_of(mesh, facet)?);
            let turned = moved * (1. + share.abs() + (1. - share).abs()) / square.length();
            let turned = if turned < MOST_TURNED {
                turned.max(ON_EACH_OTHER)
            } else {
                MOST_TURNED
            };
            Some((normalize(square)?, turned))
        };
        let opens = |forward: bool| forward == (across == Across::Inside);
        let &(_, _, first) = side.iter().find(|&&(_, forward, _)| opens(forward))?;
        let (zero, first_turned) = lies(first)?;
        // behind a facet that runs forward is `lies x along`; one that runs back, in front of it, turns
        // the same way
        let quarter = zero.cross(along);
        let mut round = side
            .iter()
            .filter(|&&(_, _, i)| i != first)
            .map(|&(_, forward, i)| {
                let (lies, turned) = lies(i)?;
                let (c, s) = (lies.dot(zero), lies.dot(quarter));
                let s = s / (c.abs() + s.abs());
                // 0 to 4 in one turn, even near each quarter
                let turn = match (c >= 0., s >= 0.) {
                    (false, _) => 2. - s,
                    (true, true) => s,
                    (true, false) => 4. + s,
                };
                let near = first_turned + turned;
                let on_first = !(near..4. - near).contains(&turn);
                let turn = match (on_first, opens(forward)) {
                    (true, true) => 0.,
                    (true, false) => 4.,
                    _ => turn,
                };
                Some((turn, opens(forward), i, turned))
            })
            .collect::<Option<Vec<_>>>()?;
        round.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.2.cmp(&y.2)));
        for same in round.chunk_by_mut(|x, y| y.0 - x.0 < x.3 + y.3) {
            same.sort_by_key(|&(_, opens, ..)| opens);
        }
        let (mut open, mut pairs) = (vec![first], Vec::new());
        for (_, opens, i, _) in round {
            if opens {
                open.push(i);
            } else {
                pairs.push((open.pop()?, i));
            }
        }
        open.is_empty().then_some(pairs)
    };
    all().unwrap_or_default()
}

/// The shells of `mesh`, each as its triangles, in the order of their first ones, and whether it
/// is closed: whether it runs along each of its sides as often one way as the other. Else it is
/// open, or its facets do not agree on which way is out. A side two facets share joins them; one
/// of more facets, where shells touch along an edge, does as `across` says.
fn shells_of(
    mesh: &TriMesh,
    across: Across,
    rounding: Rounding,
) -> Option<Vec<(Vec<usize>, bool)>> {
    // Each facet's sides (the two corners in order, whether the facet runs from the lower one),
    // sorted so that the facets of a side stand together.
    let mut sides: Vec<((u32, u32), bool, usize)> = mesh
        .triangles
        .iter()
        .enumerate()
        .flat_map(|(i, &[a, b, c])| {
            [(a, b), (b, c), (c, a)].map(|(a, b)| ((a.min(b), a.max(b)), a < b, i))
        })
        .collect();
    sides.sort_unstable();
    let mut beside: Vec<(usize, usize)> = sides
        .chunk_by(|x, y| x.0 == y.0)
        .flat_map(|side| match side {
            &[(_, _, a), (_, _, b)] => vec![(a, b)],
            _ if across == Across::Nothing => Vec::new(),
            _ => paired(mesh, side, across, rounding),
        })
        .flat_map(|(a, b)| [(a, b), (b, a)])
        .collect();
    beside.sort_unstable();
    let mut shell_of = vec![None; mesh.triangles.len()];
    let mut shells = Vec::new();
    for seed in 0..mesh.triangles.len() {
        let slot = shell_of.get_mut(seed)?;
        if slot.is_some() {
            continue;
        }
        *slot = Some(shells.len());
        let (mut waiting, mut shell) = (vec![seed], Vec::new());
        while let Some(i) = waiting.pop() {
            shell.push(i);
            let from = beside.partition_point(|&(of, _)| of < i);
            for &(_, next) in beside.get(from..)?.iter().take_while(|&&(of, _)| of == i) {
                let slot = shell_of.get_mut(next)?;
                if slot.is_none() {
                    *slot = Some(shells.len());
                    waiting.push(next);
                }
            }
        }
        shell.sort_unstable();
        shells.push((shell, true));
    }
    for side in sides.chunk_by(|x, y| x.0 == y.0) {
        if let [one, other] = side {
            if one.1 == other.1 {
                shells.get_mut((*shell_of.get(one.2)?)?)?.1 = false;
            }
            continue;
        }
        let mut balance = BTreeMap::<usize, i64>::new();
        for &(_, forward, i) in side {
            let shell = (*shell_of.get(i)?)?;
            *balance.entry(shell).or_default() += if forward { 1 } else { -1 };
        }
        for (shell, _) in balance.into_iter().filter(|&(_, b)| b != 0) {
            shells.get_mut(shell)?.1 = false;
        }
    }
    Some(shells)
}

/// For each shell, the part whose hollow it is; `None` for the outside of a part. `near`: the mesh's
/// facets over the joined corners, where `mesh` has them rounded apart.
fn holders(
    k: &Kernel,
    mesh: &TriMesh,
    near: Option<&TriMesh>,
    shells: &[Vec<usize>],
    volumes: &[f64],
) -> std::result::Result<Vec<Option<usize>>, ReconstructionError> {
    let mut held = vec![None; shells.len()];
    let volume_of = |shell: usize| volumes.get(shell).copied().unwrap_or(0.);
    let (mut outsides, hollows): (Vec<usize>, Vec<usize>) =
        (0..shells.len()).partition(|&shell| volume_of(shell) > 0.);
    if hollows.is_empty() {
        return Ok(held);
    }
    // The hollows that cross a part's outside, each with the parts that hold it whole.
    let joined = near.map_or(&mesh.triangles, |near| &near.triangles);
    let crossing: BTreeMap<usize, BTreeSet<usize>> =
        check_crossings(k, mesh, joined, &outsides, volumes, shells)?;
    outsides.sort_by(|&a, &b| volume_of(a).total_cmp(&volume_of(b)).then(a.cmp(&b)));
    let boxes: Vec<_> = outsides
        .iter()
        .map(|&part| {
            let shell = shells.get(part)?;
            match near {
                Some(near) => ShellBox::rounded_apart(near, mesh, shell),
                None => ShellBox::of(mesh, shell),
            }
        })
        .collect();
    for hollow in hollows {
        let shell = shells
            .get(hollow)
            .ok_or_else(|| invalid("missing shell facet"))?;
        let refused = |check| ReconstructionError::FacetedValidity {
            check,
            detail: Some(placed(mesh, shells, hollow)),
        };
        let place = middle(k, mesh, shell)?.ok_or_else(|| {
            refused("a hollow of the mesh is too thin to tell which part it is in")
        })?;
        for (&part, bounds) in outsides.iter().zip(&boxes) {
            k.check_cancelled("reconstruct mesh")?;
            // Neither surface crosses the other, so the larger one is not inside the hollow, and
            // one point inside the hollow speaks for all of it.
            let holds = if let Some(whole) = crossing.get(&hollow) {
                whole.contains(&part)
            } else {
                volume_of(part) > -volume_of(hollow)
                    && !bounds.as_ref().is_some_and(|b| b.excludes(place))
                    && winds(mesh, shells.get(part), place)?
            };
            if holds {
                *held
                    .get_mut(hollow)
                    .ok_or_else(|| invalid("missing shell facet"))? = Some(part);
                break;
            }
        }
        if held.get(hollow).copied().flatten().is_none() {
            return Err(refused(
                "a part of the mesh is wound inside out, or a hollow lies in no part: turn on Repair mesh first",
            ));
        }
    }
    Ok(held)
}

/// Whether `shell` winds round `at`: whether `at`, off its surface, is inside it.
fn winds(mesh: &TriMesh, shell: Option<&Vec<usize>>, at: Vec3) -> Result<bool> {
    let shell = shell.ok_or_else(|| invalid("missing shell facet"))?;
    Ok(winding(mesh, shell, at)?.abs() > 0.5)
}

/// A point inside the closed shell of a hollow, away from its surface: from the middle of one of
/// its largest facets, half the way across. A corner would not do, as a hollow may touch the wall
/// round it there. `None` where the way across is not found behind any of [`MIDDLE_TRIES`] facets.
pub(super) fn middle(k: &Kernel, mesh: &TriMesh, shell: &[usize]) -> Result<Option<Vec3>> {
    let mut facets: Vec<(f64, usize, [Vec3; 3])> = shell
        .iter()
        .filter_map(|&i| {
            let [a, b, c] = corners(mesh, i)?;
            Some(((b - a).cross(c - a).length(), i, [a, b, c]))
        })
        .collect();
    facets.sort_by(|x, y| y.0.total_cmp(&x.0).then(x.1.cmp(&y.1)));
    for &(_, own, [a, b, c]) in facets.iter().take(MIDDLE_TRIES) {
        k.check_cancelled("reconstruct mesh")?;
        // A hollow's facets look into it.
        let Some(inward) = normalize((b - a).cross(c - a)) else {
            continue;
        };
        let from = (a + b + c) / 3.;
        let across = facets
            .iter()
            .filter(|&&(_, i, _)| i != own)
            .filter_map(|&(_, _, facet)| ray_hit(from, inward, facet))
            .fold(f64::INFINITY, f64::min);
        if !across.is_finite() {
            continue;
        }
        let place = from + inward * (across / 2.);
        // A ray through a side can miss both facets there, and end behind the shell.
        if winding(mesh, shell, place)?.abs() > 0.5 {
            return Ok(Some(place));
        }
    }
    Ok(None)
}

/// How far along the unit direction `dir` from `from` the ray meets the triangle, its sides
/// included; `None` where it misses, runs along it or meets it behind `from`. The hit is worked
/// out as `from + dir * t = a + (b - a) * u + (c - a) * v`, solved by Cramer's rule.
fn ray_hit(from: Vec3, dir: Vec3, [a, b, c]: [Vec3; 3]) -> Option<f64> {
    const SIDE: f64 = 1e-9;
    let (ab, ac) = (b - a, c - a);
    let p = dir.cross(ac);
    let det = ab.dot(p);
    if det == 0. {
        return None;
    }
    let to = from - a;
    let q = to.cross(ab);
    let (u, v, t) = (to.dot(p) / det, dir.dot(q) / det, ac.dot(q) / det);
    (u >= -SIDE && v >= -SIDE && u + v <= 1. + SIDE && t > 0.).then_some(t)
}

/// The corners of triangle `i`.
fn corners(mesh: &TriMesh, i: usize) -> Option<[Vec3; 3]> {
    let [a, b, c] = mesh
        .triangles
        .get(i)?
        .map(|v| mesh.positions.get(v as usize).copied());
    Some([a?, b?, c?])
}

/// The volume a closed shell encloses, negative for one wound inward, about a corner of its own.
fn volume(mesh: &TriMesh, shell: &[usize]) -> f64 {
    let origin = shell.first().and_then(|&i| corners(mesh, i));
    let mut volume = Volume::new(origin.map_or(Vec3::ZERO, |[a, _, _]| a));
    for facet in shell.iter().filter_map(|&i| corners(mesh, i)) {
        volume.add(facet);
    }
    volume.value()
}

/// `shells` over the corners they use, numbered in the mesh's order.
fn part<'a>(mesh: &TriMesh, shells: impl Iterator<Item = &'a Vec<usize>>) -> Result<MeshPart> {
    let missing = || invalid("missing shell facet");
    let shells = shells
        .map(|shell| {
            shell
                .iter()
                .map(|&i| mesh.triangles.get(i).copied())
                .collect::<Option<Vec<_>>>()
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(missing)?;
    let used: BTreeSet<u32> = shells.iter().flatten().flatten().copied().collect();
    let used: Vec<u32> = used.into_iter().collect();
    let positions = used
        .iter()
        .map(|&v| mesh.positions.get(v as usize).copied())
        .collect::<Option<Vec<_>>>()
        .ok_or_else(missing)?;
    let own = |v: u32| {
        let at = used.binary_search(&v).ok()?;
        u32::try_from(at).ok()
    };
    let shells = shells
        .into_iter()
        .map(|shell| {
            shell
                .into_iter()
                .map(|[a, b, c]| Some([own(a)?, own(b)?, own(c)?]))
                .collect::<Option<Vec<_>>>()
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(missing)?;
    Ok(MeshPart { positions, shells })
}

#[cfg(test)]
#[path = "shells_tests.rs"]
mod tests;
