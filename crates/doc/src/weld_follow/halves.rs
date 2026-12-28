//! A part that a later Split Body cuts in two is still welded over both halves (hunt 28, W643). They are bodies of
//! their own, each with the picked face or edge under its one name: the pick stays on the half that keeps the part's
//! name, and the builder joins the halves again ([`WeldSettings::halves`]). A pick made on one half since the cut is
//! named as that half's ([`name_half`]) and stays on it.

use cad_values::Vec3;

use super::{TOUCH, inside, kept, saved_point_on};
use crate::ModelBody;
use crate::history_names::{Match, matches_read};
use crate::name_lookup::{edge_pieces, face_pieces, faces_with_stem, locate_edge};
use crate::naming;
use crate::persistent_name::{EdgeName, FaceName, made_by};
use crate::piece_names::strip_edge_number;
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_build::one_in_halves;

/// The faces of `part` (its edges, with `edge`) named `name`: the one of that very name, else its pieces.
fn named(part: &ModelBody, name: &str, edge: bool) -> Vec<usize> {
    if edge {
        // (one of several edges between its faces is told by its number, and each half numbers its own)
        if strip_edge_number(name).len() != name.len() {
            return Vec::new();
        }
        let whole = naming::edge_name_index(part).find_exact(name);
        return whole.map_or_else(|| edge_pieces(part, name), |e| vec![e]);
    }
    let names = naming::names(part);
    if made_by(name).is_some_and(|maker| !names.answers_to(maker)) {
        return Vec::new();
    }
    let read = FaceName::parse(name).ok();
    let whole = |&f: &usize| matches_read(&names, f, name, read.as_ref()) == Some(Match::Exact);
    let whole: Vec<usize> = (0..names.faces.len()).filter(whole).collect();
    if whole.is_empty() { face_pieces(part, name) } else { whole }
}

/// The face of `a` a later cut parts it from `b` at, by name: one feature made it on both, and there they touch. Not
/// the feature `own` that made the whole part: two plates drawn side by side in one sketch share a wall as well.
fn parted_at(a: &ModelBody, b: &ModelBody, own: u64) -> Option<String> {
    let maker = |name: &String| made_by(name).filter(|f| *f != own);
    let (on_a, on_b) = (naming::face_names(a), naming::face_names(b));
    let makers: std::collections::BTreeSet<u64> = on_a.iter().filter_map(maker).collect();
    on_b.iter().enumerate().find_map(|(face, name)| {
        let by = maker(name).filter(|f| makers.contains(f))?;
        let near = a.body.faces_within(inside(b, face)?, TOUCH).ok()?;
        near.into_iter().filter_map(|(f, _)| on_a.get(f)).find(|n| maker(n) == Some(by)).cloned()
    })
}

/// Whether `b` may be a body that a later cut made of the part `whole`, lying against its piece `from`.
fn may_be_cut_off(from: &ModelBody, b: &ModelBody, whole: &ModelBody) -> bool {
    // (a piece is its cut's body, in the part's own frame; another placement of the part is not)
    let mut frames = whole.source_transform.iter().flatten().zip(b.source_transform.iter().flatten());
    let of_whole = b.feature != whole.feature && b.component == whole.component && !b.body.is_mesh() && !b.kept_removed;
    of_whole
        && !frames.any(|(x, y)| (x - y).abs() > 1e-9)
        && matches!((from.body.exact_bounds(), b.body.exact_bounds()), (Ok(p), Ok(q)) if p.inflated(TOUCH).meets(&q))
}

/// The cut ([`parted_at`]) between `from` and `b`, two bodies the part `whole` was cut in, `b` with the face or edge
/// `name` of the whole; `None` for any other two parts.
fn cut_between(from: &ModelBody, b: &ModelBody, whole: &ModelBody, name: &str, edge: bool) -> Option<String> {
    if !may_be_cut_off(from, b, whole) || named(b, name, edge).is_empty() {
        return None;
    }
    parted_at(from, b, whole.feature)
}

/// The part `name` of `parts` and every body later cuts made of it, whatever faces they have left: a cut that leaves lumps
/// says so on them ([`ModelBody::split_from`]), a Split Body does not, and is known by the cut between them (W660).
pub(super) fn bodies_of<'a>(name: &str, parts: &[&'a ModelBody]) -> Vec<&'a ModelBody> {
    let whole = parts.iter().copied().find(|b| b.name == name);
    // (with a face the whole was made with: a tool kept beside what it cut has none)
    let halved = |from: &ModelBody, b: &ModelBody| {
        let own = |whole: &&ModelBody| naming::face_names(b).iter().any(|face| made_by(face) == Some(whole.feature));
        whole.filter(|whole| may_be_cut_off(from, b, whole)).filter(own).is_some_and(|whole| parted_at(from, b, whole.feature).is_some())
    };
    let lumps = parts.iter().copied().filter(|b| b.name != name && b.split_from.as_deref() == Some(name));
    let mut all: Vec<&'a ModelBody> = whole.into_iter().chain(lumps).collect();
    let mut next = 0;
    while let Some(&from) = all.get(next) {
        next += 1;
        for &b in parts {
            if !all.iter().any(|had| had.name == b.name) && (b.split_from.as_deref() == Some(from.name.as_str()) || halved(from, b)) {
                all.push(b);
            }
        }
    }
    all
}

/// Whether `pick` was clicked on another of the bodies its weld goes on over ([`halves`], as `joined`) than the one it is on.
pub(super) fn on_another(joined: &[Vec<String>], pick: &WeldPick, parts: &[&ModelBody]) -> bool {
    let (Some(p), Some(on)) = (pick.edge.or(pick.face), pick.body.as_deref()) else { return false };
    let mut others = joined.iter().filter(|own| own.iter().any(|name| name == on)).flatten().filter(|name| *name != on);
    others.any(|name| parts.iter().any(|b| b.name == *name && kept::touches(b, Vec3::from(p))))
}

/// `part` and the bodies later cuts made of it that have its face or edge `name` too. A name that holds the cut
/// ([`name_half`]) was picked after it, and means the one half.
fn family<'a>(part: &'a ModelBody, name: &str, edge: bool, parts: &[&'a ModelBody]) -> Vec<&'a ModelBody> {
    let mut all = vec![part];
    let mut next = 0;
    while let Some(&from) = all.get(next) {
        next += 1;
        for &b in parts {
            if !all.iter().any(|had| had.name == b.name) && cut_between(from, b, part, name, edge).is_some_and(|cut| !name.contains(cut.as_str())) {
                all.push(b);
            }
        }
    }
    all
}

/// The half `pick` is on since `part`, which it was picked on, was cut in two: where `part` has nothing left of its
/// face or edge, the one that has; for a `place` (a spot's point), the one it lies on.
// shortcut: a weld edited while its part is cut keeps that half's name, so such a pick is lost when the cut is taken out
// again; find the whole part by the name then, when a design asks for it
pub(super) fn home<'a>(pick: &WeldPick, place: bool, part: &'a ModelBody, parts: &[&'a ModelBody]) -> Option<&'a ModelBody> {
    let name = pick.name.as_deref()?;
    if part.body.is_mesh() {
        return None;
    }
    let edge = pick.edge.is_some();
    let holds = |b: &ModelBody| named(b, name, edge).into_iter().any(|i| saved_point_on(b, pick, i));
    let left = match pick.edge {
        Some(at) => locate_edge(part, name, Vec3::from(at)).is_ok() || !edge_pieces(part, name).is_empty(),
        None => !faces_with_stem(part, name).is_empty(),
    };
    if left && (!place || holds(part)) {
        return None;
    }
    family(part, name, edge, parts).into_iter().skip(1).find(|b| !left || holds(b))
}

/// Names `pick`, just named on a part cut in two, as the half's it was made on, by the cut beside it, as a piece of a
/// split face is named: under the whole's name the weld would go on over the other half, which was there to be picked.
pub(super) fn name_half(pick: &mut WeldPick, parts: &[&ModelBody]) {
    let (Some(name), Some(on), Some(index)) = (pick.name.as_deref(), pick.body.as_deref(), pick.index) else { return };
    let Some(part) = parts.iter().copied().find(|b| b.name == on && !b.body.is_mesh()) else { return };
    let edge = pick.edge.is_some();
    let cuts: std::collections::BTreeSet<String> =
        parts.iter().filter(|b| b.name != on).filter_map(|b| cut_between(part, b, part, name, edge)).collect();
    if cuts.is_empty() {
        return;
    }
    let half = format!("#[{}]", cuts.into_iter().collect::<Vec<_>>().join(","));
    let names: Vec<String> = if edge {
        // (told on the first of its faces that the cut bounds)
        let faces: Vec<String> = EdgeName::parse(name).map(|e| e.faces.iter().map(ToString::to_string).collect()).unwrap_or_default();
        let told = |k: usize| {
            let one = |(n, f): (usize, &String)| if n == k { format!("{f}{half}") } else { f.clone() };
            faces.iter().enumerate().map(one).collect::<Vec<_>>().join("|")
        };
        (0..faces.len()).map(told).collect()
    } else {
        vec![format!("{name}{half}")]
    };
    if let Some(own) = names.into_iter().find(|own| named(part, own, edge) == [index]) {
        pick.name = Some(own);
    }
}

/// The parts of the weld `settings` that later cuts made bodies of ([`WeldSettings::halves`]): their names, the body
/// picked first. Only where its face or edge is one again over all of them, no metal gone between. A weld with a pick on
/// one of the others too (a plate cut and welded again) means the bodies as they are.
pub fn halves(settings: &WeldSettings, parts: &[&ModelBody]) -> Vec<Vec<String>> {
    let picks = || settings.picks.iter().filter(|(kind, _)| kind.as_str() != "start").flat_map(|(_, picks)| picks);
    let mut all: Vec<Vec<&ModelBody>> = Vec::new();
    let mut asked: Vec<(&str, &str)> = Vec::new();
    for pick in picks().filter(|p| p.point.is_none()) {
        let (Some(name), Some(on)) = (pick.name.as_deref(), pick.body.as_deref()) else { continue };
        let Some(part) = parts.iter().copied().find(|b| b.name == on && !b.body.is_mesh()) else { continue };
        if asked.contains(&(on, name)) {
            continue;
        }
        asked.push((on, name));
        let edge = pick.edge.is_some();
        let own = family(part, name, edge, parts);
        // (welded to another of them: a pick there that the first one could have as well)
        let other = |p: &WeldPick| p.body.as_deref() != Some(on) && own.iter().any(|b| p.body.as_deref() == Some(b.name.as_str()));
        let between = |p: &WeldPick| other(p) && p.name.as_deref().is_none_or(|n| !named(part, n, p.edge.is_some()).is_empty());
        if own.len() < 2 || picks().any(between) {
            continue;
        }
        let point = |b: &&ModelBody| {
            let [at] = named(b, name, edge)[..] else { return None };
            if edge { solidcraft_kernel::edge_middle(&b.body, at).ok().flatten() } else { inside(b, at) }
        };
        let points: Option<Vec<_>> = own.iter().map(|b| Some((&b.body, point(b)?))).collect();
        if !points.is_some_and(|points| one_in_halves(&points, edge)) {
            continue;
        }
        match all.iter_mut().find(|had| had.first().is_some_and(|b| b.name == on)) {
            Some(had) => {
                for b in own {
                    if !had.iter().any(|h| h.name == b.name) {
                        had.push(b);
                    }
                }
            }
            None => all.push(own),
        }
    }
    all.into_iter().map(|own| own.into_iter().map(|b| b.name.clone()).collect()).collect()
}
