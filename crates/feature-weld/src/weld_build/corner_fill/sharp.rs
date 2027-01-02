//! A cutout through three flat sheets that meet in sharp edges, as an imported box has them (#24180 W112): no bend tells of the
//! corner, so the sheets' own flat faces beside the cutout do. Each is carried on over it, up to the outsides of the other two, and
//! what of them the part lacks is the fill; the cutout's shape is not read.

use std::collections::BTreeSet;

use solidcraft_kernel::{Body, BoolOp};

use super::super::relief;
use super::bowed::prism;
use super::{
    ALIKE, BuiltWeld, Edges, GROUPS, P3, Picked, SAME, TOUCH, WeldNotice, WeldSettings, arr, cross, distance_within, dot, faces_picked, laid_in,
    picked, points_of, relief_face, vadd, vscale, vunit,
};

/// A flat sheet the cutout goes through: the way out of it on its outside, how far along that its outside lies, how thick it is.
#[derive(Clone, Copy)]
struct Sheet {
    out: P3,
    level: f64,
    thick: f64,
}

/// A cutout at a sharp corner of three sheets.
struct Cut {
    faces: BTreeSet<usize>,
    /// The points of its edges.
    points: Vec<P3>,
    sheets: [Sheet; 3],
    /// Where the sheets end beside it: each such face's way out, and how far along that it lies.
    rims: Vec<(P3, f64)>,
}

fn op(a: &Body, b: &Body, op: BoolOp) -> Option<Body> {
    solidcraft_kernel::boolean(a, b, op).ok().flatten()
}

/// How far out along `way` the farthest of `points` lies.
fn farthest(points: &[P3], way: P3) -> f64 {
    points.iter().map(|p| dot(*p, way)).fold(f64::NEG_INFINITY, f64::max)
}

/// The way out of a flat face; `None` for a curved one.
fn flat_way(body: &Body, face: usize) -> Option<P3> {
    body.face_plane_normal(face).ok().flatten().map(|n| n.value)
}

/// The cutout that `face` is a wall of. `None` where it does not go through three flat sheets alike that meet at one corner.
fn cut_at(body: &Body, edges: &Edges, face: usize) -> Option<Cut> {
    let beside = |f: usize| -> BTreeSet<usize> {
        let round = edges.iter().filter(|(fs, _)| fs.iter().any(|&g| g as usize == f));
        round.flat_map(|(fs, _)| fs.iter().map(|&g| g as usize)).filter(|&g| g != f).collect()
    };
    let curved = |f: usize| flat_way(body, f).is_none();
    let mut faces = BTreeSet::from([face]);
    loop {
        let points = points_of(edges, &faces.iter().copied().collect::<Vec<_>>());
        let near: BTreeSet<usize> = faces.iter().flat_map(|&f| beside(f)).filter(|f| !faces.contains(f)).collect();
        let flat = |f: usize| {
            let (out, on) = (flat_way(body, f)?, points_of(edges, &[f]));
            Some((f, out, dot(*on.first()?, out)))
        };
        let flats: Vec<(usize, P3, f64)> = near.iter().filter_map(|&f| flat(f)).collect();
        // (all of the cutout lies behind a sheet's outside and behind a rim, and on both sides of a sheet's inside)
        let behind = |out: P3, level: f64| farthest(&points, out) <= level + SAME;
        let mut sheets: Vec<Sheet> = Vec::new();
        for &(_, out, level) in flats.iter().filter(|flat| behind(flat.1, flat.2)) {
            let across = flats.iter().filter(|(_, n, at)| dot(*n, out) < ALIKE - 1.0 && !behind(*n, *at)).map(|flat| level + flat.2);
            let thick = across.filter(|thick| *thick > TOUCH).fold(f64::INFINITY, f64::min);
            if thick.is_finite() && !sheets.iter().any(|s| dot(s.out, out) > 1.0 - ALIKE) {
                sheets.push(Sheet { out, level, thick });
            }
        }
        // the faces that lie in a sheet's outside, or its inside
        let skin = |s: &Sheet, inner: bool| -> Vec<usize> {
            let (way, level) = if inner { (vscale(s.out, -1.0), s.thick - s.level) } else { (s.out, s.level) };
            flats.iter().filter(|(_, n, at)| dot(*n, way) > 1.0 - ALIKE && (at - level).abs() < SAME).map(|flat| flat.0).collect()
        };
        let skins: Vec<[Vec<usize>; 2]> = sheets.iter().map(|s| [skin(s, false), skin(s, true)]).collect();
        let in_a_skin = |f: usize| skins.iter().flatten().flatten().any(|&g| g == f);
        let ends = |f: usize| flats.iter().any(|&(g, out, level)| g == f && behind(out, level));
        // a wall of the cutout runs through a sheet, from its one skin to the other. (From a flat one that was not picked only to
        // curved ones: the end of a wall at an open seam over the cutout is no wall of it)
        let one_of_it = |f: usize| {
            let round = beside(f);
            let through = skins.iter().any(|two| two.iter().all(|skin| skin.iter().any(|g| round.contains(g))));
            through && round.iter().any(|&g| faces.contains(&g) && (g == face || curved(f) || curved(g)))
        };
        let more: Vec<usize> = near.iter().copied().filter(|&f| !in_a_skin(f) && !ends(f) && one_of_it(f)).collect();
        if !more.is_empty() {
            faces.extend(more);
            continue;
        }
        let rims = flats.iter().filter(|flat| !in_a_skin(flat.0) && ends(flat.0)).map(|&(_, out, level)| (out, level)).collect();
        let [a, b, c]: [Sheet; 3] = sheets.try_into().ok()?;
        let one_corner = dot(a.out, cross(b.out, c.out)).abs() > SAME;
        let alike = (a.thick - b.thick).abs() < SAME && (a.thick - c.thick).abs() < SAME;
        return if one_corner && alike { Some(Cut { faces, points, sheets: [a, b, c], rims }) } else { None };
    }
}

impl Cut {
    /// Where the three sheets' outsides meet.
    fn corner(&self) -> P3 {
        let [a, b, c] = &self.sheets;
        let part = |s: &Sheet, p: &Sheet, q: &Sheet| vscale(cross(p.out, q.out), s.level);
        vscale(vadd(vadd(part(a, b, c), part(b, c, a)), part(c, a, b)), 1.0 / dot(a.out, cross(b.out, c.out)))
    }

    /// How far into the corner the cutout goes from the outside of `sheet`.
    fn depth(&self, sheet: &Sheet) -> f64 {
        sheet.level + farthest(&self.points, vscale(sheet.out, -1.0))
    }

    /// All within `far` of the corner that lies behind the plane `level` along `out`.
    fn behind(&self, out: P3, level: f64, far: f64) -> Option<Body> {
        let x = self.sheets.iter().find_map(|s| vunit(cross(s.out, out)))?;
        let at = self.corner();
        let on = vadd(at, vscale(out, level - dot(at, out)));
        prism(on, [x, cross(out, x), out], &[[-far, -far], [far, -far], [far, far], [-far, far]], [-far, 0.0])
    }

    /// What `body` lacks here of the `layer` of the sheets as if they were not cut.
    fn filled(&self, body: &Body, layer: relief::Layer) -> Option<Body> {
        let [a, b, c] = self.sheets;
        let steep = dot(a.out, cross(b.out, c.out)).abs();
        let far = 4.0 * (self.sheets.iter().map(|s| self.depth(s)).fold(0.0, f64::max) + a.thick) / steep;
        // (all behind one skin of the layer, its inside 0 or its outside 1, in all three sheets)
        let within = |skin: usize| {
            let one = |s: &Sheet| self.behind(s.out, s.level - s.thick + layer.of([0.0, s.thick])[skin], far);
            op(&op(&one(&a)?, &one(&b)?, BoolOp::Intersect)?, &one(&c)?, BoolOp::Intersect)
        };
        let corner = op(&within(1)?, &within(0)?, BoolOp::Cut)?;
        let corner = self.rims.iter().try_fold(corner, |all, &(out, level)| op(&all, &self.behind(out, level, far)?, BoolOp::Intersect))?;
        let lacks = self.at_the_cutout(op(&corner, body, BoolOp::Cut)?)?;
        // (an open seam that runs on from the cutout is a weld of its own: only what is clicked, up to where the cutout ends)
        self.sheets.iter().try_fold(lacks, |all, sheet| {
            let (way, deep) = (vscale(sheet.out, -1.0), self.depth(sheet) - sheet.level);
            let on: Vec<P3> = all.edge_faces_and_points().iter().flat_map(|(_, ps)| ps.iter().copied().map(arr)).collect();
            if farthest(&on, way) <= deep + sheet.thick {
                return Some(all);
            }
            self.at_the_cutout(op(&all, &self.behind(way, deep, far)?, BoolOp::Intersect)?)
        })
    }

    /// The pieces of `fill` that lie on the cutout, in one body: a hole beside it stays open.
    fn at_the_cutout(&self, fill: Body) -> Option<Body> {
        let pieces = fill.lumps().ok()?;
        if pieces.len() < 2 {
            return Some(fill);
        }
        let mut kept = pieces.into_iter().filter(|piece| self.points.iter().any(|&p| distance_within(piece, p, SAME) < SAME));
        let first = kept.next()?;
        kept.try_fold(first, |all, piece| op(&all, &piece, BoolOp::Union))
    }

    /// Whether `at` lies nearer to the inside of its sheet than to its outside; `None` in the middle, and off the sheets.
    fn inner(&self, at: P3) -> Option<bool> {
        self.sheets.iter().find_map(|s| {
            let deep = s.level - dot(at, s.out);
            ((-SAME..=s.thick + SAME).contains(&deep) && (deep - s.thick / 2.0).abs() >= SAME).then_some(deep > s.thick / 2.0)
        })
    }
}

/// The weld picked on the cutout at a sharp corner of three sheets of one part, by any of its faces or edges: the corner filled as if
/// it were not cut. `None` for any other picks, and for two on a cutout of flat faces alone: its walls' ends are a seam's.
/// shortcut: flush, a raised or hollow face told as not laid; upgrade when such an import is welded with one.
pub(in crate::weld_build) fn sharp(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<BuiltWeld> {
    if s.picks.values().flatten().any(|p| p.point.is_some()) {
        return None;
    }
    let picks: Vec<Picked> = GROUPS.into_iter().filter_map(|group| picked(s, group, parts).ok()).flatten().collect();
    let part = picks.first()?.part;
    if picks.iter().any(|p| p.part != part) {
        return None;
    }
    let body = parts.get(part)?.1;
    let edges = body.edge_faces_and_points();
    let on: Vec<Vec<usize>> = picks.iter().map(|p| faces_picked(&edges, p)).collect();
    let cut = on.first()?.iter().find_map(|&f| cut_at(body, &edges, f))?;
    let round = cut.faces.iter().any(|&f| flat_way(body, f).is_none());
    if !(round || picks.len() == 1) || !on.iter().all(|faces| faces.iter().any(|f| cut.faces.contains(f))) {
        return None;
    }
    // (a fillet's one pick where another part touches it is that joint's)
    let touched = |at: P3| parts.iter().enumerate().any(|(k, (_, other))| k != part && distance_within(other, at, TOUCH) <= TOUCH);
    if s.weld_type == "fillet" && picks.len() == 1 && picks.first()?.at.is_some_and(touched) {
        return None;
    }
    let sheet = cut.sheets.first()?.thick;
    // (along the way the sheets end at the cutout it goes on into none)
    let ended = |s: &Sheet| cut.rims.iter().any(|(out, _)| dot(*out, s.out) < ALIKE - 1.0);
    let past = cut.sheets.iter().filter(|s| !ended(s)).map(|s| cut.depth(s) - s.thick).fold(0.0, f64::max);
    let asked = relief::layers(s, sheet, picks.iter().filter_map(|p| p.at).find_map(|at| cut.inner(at)), true);
    relief::in_layers(asked, |own, layer| {
        let mut notices = if past > sheet + SAME { vec![WeldNotice::WideCornerCut { past, sheet }] } else { Vec::new() };
        if relief_face(own).is_some() {
            notices.push(WeldNotice::CornerFaceFlush);
        }
        Some(laid_in(own, parts, part, cut.filled(body, layer)?, notices))
    })
}
