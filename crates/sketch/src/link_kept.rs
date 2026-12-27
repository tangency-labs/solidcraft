//! Dimensions on projected geometry the model doesn't have now. When a face's outline is read again
//! without a hole that was suppressed, a dimension on the hole's rim has nothing left to hold on to
//! and [`Sketch::update_link`] drops it. An annotation plane keeps such a dimension until somebody
//! deletes it: what it measures stays as it last was, in a link of its own beside the projection
//! ([`Link::kept_from`]), and the dimension goes back to the projection once that has it again.

use std::collections::{BTreeMap, BTreeSet};
use std::mem::discriminant;

use cad_geom::edge_ends::{EndsNow, ends_now};
use cad_values::Vec2;

use super::rebuild::{needs_arc_ends, only};
use super::{Link, LinkKind, LinkSource, SAME_TOL, near_point, radii_apart, same_curve};
use crate::model::{Constraint, Curve, CurveKind, Result, SPoint, Sketch, SketchError};

/// How the id of a link that keeps geometry ends, after the id of the projection it comes from.
const KEPT: &str = ".kept";

/// What the name saved with a kept curve finds on the model now, by the names that has there: the name
/// of the edge the curve was projected from, or of the face a section was cut from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NameNow {
    /// The one edge or face it is: the same one, named otherwise since, or the piece left of it.
    One(String),
    /// Those that may each be it or a piece of it, which the name alone doesn't tell.
    Pieces(Vec<String>),
}

/// Whether one of two curves is a whole circle and the other an arc: what the rim of a hole is before
/// and after a slot is cut into it.
fn circle_and_arc(a: &Curve, b: &Curve) -> bool {
    matches!((&a.kind, &b.kind), (CurveKind::Circle { .. }, CurveKind::Arc { .. }) | (CurveKind::Arc { .. }, CurveKind::Circle { .. }))
}

/// What became of the points and curves of a saved sketch that were kept, by index: here, in the
/// sketch they are kept in.
#[derive(Default)]
struct Kept {
    points: BTreeMap<usize, usize>,
    curves: BTreeMap<usize, usize>,
}

impl Link {
    /// The id of the projection this link keeps geometry of, for a dimension whose geometry is gone
    /// ([`Sketch::keep_dimensions`]). `None` for any other link.
    pub fn kept_from(&self) -> Option<&str> {
        self.id.strip_suffix(KEPT).filter(|_| self.frozen)
    }
}

impl Sketch {
    /// Bring back the dimensions of `saved`, this sketch before its links were read again, that went
    /// with geometry the reading doesn't have. All a dimension measures on a projection is copied as
    /// it was then, so it goes on reading what it last did, into a frozen and hidden link beside that
    /// projection. A sketch with no room for the copies is left as it is.
    pub fn keep_dimensions(&mut self, saved: &Sketch) {
        let here: BTreeSet<&str> = self.constraints.iter().map(|c| c.id.as_str()).collect();
        let gone: Vec<&Constraint> = saved.constraints.iter().filter(|c| c.kind.is_dimension() && !here.contains(c.id.as_str())).collect();
        if gone.is_empty() {
            return;
        }
        let before = self.clone();
        if self.keep_all(saved, &gone).is_err() {
            *self = before;
        }
    }

    fn keep_all(&mut self, saved: &Sketch, gone: &[&Constraint]) -> Result<()> {
        let mut kept = Kept::default();
        for dimension in gone {
            let (points, curves) = dimension.kind.indices();
            for p in &points {
                self.keep_point(saved, *p, &mut kept)?;
            }
            for c in &curves {
                self.keep_curve(saved, *c, &mut kept)?;
            }
            // What is drawn on the sketch itself is still there.
            let own_point = |p: usize| saved.points.get(p).filter(|q| q.link.is_none()).and_then(|q| self.point_index(&q.id));
            let own_curve = |c: usize| saved.curves.get(c).filter(|k| k.link.is_none()).and_then(|k| self.curve_index(&k.id));
            let to_point = |p: usize| kept.points.get(&p).copied().or_else(|| own_point(p));
            let to_curve = |c: usize| kept.curves.get(&c).copied().or_else(|| own_curve(c));
            let mut dimension = (*dimension).clone();
            let held = dimension.kind.remap(&to_point, &to_curve);
            if held && !(points.is_empty() && curves.is_empty()) {
                self.constraints.push(dimension);
            }
        }
        // In the order they were saved in, those that are new last.
        let order: BTreeMap<&str, usize> = saved.constraints.iter().enumerate().map(|(i, c)| (c.id.as_str(), i)).collect();
        self.constraints.sort_by_key(|c| order.get(c.id.as_str()).copied().unwrap_or(usize::MAX));
        Ok(())
    }

    /// Copy projected point `p` of `saved`, with every curve of its projection that runs through it: a
    /// corner is found again where those meet.
    fn keep_point(&mut self, saved: &Sketch, p: usize, kept: &mut Kept) -> Result<()> {
        let Some(link) = saved.points.get(p).and_then(|q| q.link.as_deref()) else { return Ok(()) };
        for c in saved.link_curves(link) {
            if saved.curves.get(c).is_some_and(|c| c.kind.uses(p)) {
                self.keep_curve(saved, c, kept)?;
            }
        }
        let to = self.keeping_link(saved, link)?;
        self.copy_point(saved, p, &to, kept)
    }

    /// Copy projected curve `c` of `saved`, with its points and the name of the edge it stands for.
    fn keep_curve(&mut self, saved: &Sketch, c: usize, kept: &mut Kept) -> Result<()> {
        let Some(was) = saved.curves.get(c) else { return Ok(()) };
        let Some(link) = was.link.as_deref() else { return Ok(()) };
        if kept.curves.contains_key(&c) {
            return Ok(());
        }
        let to = self.keeping_link(saved, link)?;
        for p in was.kind.point_ids() {
            self.copy_point(saved, p, &to, kept)?;
        }
        let mut kind = was.kind.clone();
        kind.map_points(&|p| kept.points.get(&p).copied().unwrap_or(p));
        let free = !self.id_taken(&was.id);
        let at = self.add_curve(kind, free.then_some(was.id.as_str()))?;
        if let Some(copy) = self.curves.get_mut(at) {
            *copy = Curve { id: copy.id.clone(), kind: copy.kind.clone(), link: Some(to.clone()), ..was.clone() };
        }
        kept.curves.insert(c, at);
        // One name for each curve, in the order of the curves, empty where none is known.
        let along = saved.link_curves(link);
        let names = saved.link(link).map(|l| l.curve_edges.as_slice()).filter(|names| names.len() == along.len()).unwrap_or_default();
        let name = names.iter().zip(&along).find(|(_, k)| **k == c).map(|(name, _)| name.clone()).unwrap_or_default();
        if let Some(l) = self.links.iter_mut().find(|l| l.id == to) {
            l.curve_edges.push(name);
        }
        Ok(())
    }

    fn copy_point(&mut self, saved: &Sketch, p: usize, to: &str, kept: &mut Kept) -> Result<()> {
        if kept.points.contains_key(&p) {
            return Ok(());
        }
        let was = saved.points.get(p).ok_or_else(|| SketchError::Invalid("a projected curve without its point".into()))?;
        let free = !self.id_taken(&was.id);
        let at = self.add_point(was.pos, free.then_some(was.id.as_str()))?;
        if let Some(copy) = self.points.get_mut(at) {
            *copy = SPoint { id: copy.id.clone(), link: Some(to.to_owned()), ..was.clone() };
        }
        kept.points.insert(p, at);
        Ok(())
    }

    /// The link that keeps geometry of link `id` of `saved`, by id, made when there is none. What was
    /// kept before stays in the link it was in.
    fn keeping_link(&mut self, saved: &Sketch, id: &str) -> Result<String> {
        let was = saved.link(id).ok_or_else(|| SketchError::Unknown(id.into()))?;
        let id = format!("{}{KEPT}", was.kept_from().unwrap_or(id));
        match self.link(&id) {
            Some(l) if l.kept_from().is_some() => {}
            Some(_) => return Err(SketchError::Duplicate(id)),
            None => self.links.push(Link {
                id: id.clone(),
                frozen: true,
                hidden: true,
                lost: true,
                auto_face: false,
                curve_edges: Vec::new(),
                omit_edges: Vec::new(),
                profile_boundary: Vec::new(),
                earlier_curves: BTreeMap::new(),
                ..was.clone()
            }),
        }
        Ok(id)
    }

    /// Put what [`Sketch::keep_dimensions`] kept back on the projections it comes from, as they were
    /// just read: a dimension goes back when all it measures is there again, and one that isn't
    /// found goes, with everything that was kept. One that depends on the ends of an arc, as its length
    /// does, isn't found on a whole circle. A curve of the sketch's own that ends on a kept point moves
    /// with it, or ends where it did. `name_now` looks up on the model, for a projection and a name saved
    /// with one of its curves, what has that name's edge now ([`NameNow`]): it is asked for the names the
    /// projection doesn't have.
    pub fn find_kept_dimensions(&mut self, name_now: impl Fn(&Link, &str) -> Option<NameNow>) {
        let links: Vec<Link> = self.links.iter().filter(|l| l.kept_from().is_some()).cloned().collect();
        if links.is_empty() {
            return;
        }
        let (mut points, mut curves) = (BTreeMap::new(), BTreeMap::new());
        for link in &links {
            let kept = self.link_curves(&link.id);
            let found = self.kept_curves_now(link, &kept, &name_now);
            points.extend(self.link_points(&link.id).into_iter().map(|p| (p, self.kept_point_now(p, link, &kept, &found))));
            curves.extend(kept.iter().map(|c| (*c, found.get(c).copied())));
        }
        let to_point = |p: usize| points.get(&p).copied().unwrap_or(Some(p));
        let to_curve = |c: usize| curves.get(&c).copied().unwrap_or(Some(c));
        let turned = |(was, now): (&usize, &Option<usize>)| circle_and_arc(self.curves.get(*was)?, self.curves.get((*now)?)?).then_some(*was);
        let turned: BTreeSet<usize> = curves.iter().filter_map(turned).collect();
        self.constraints.retain_mut(|k| !turned.iter().any(|c| needs_arc_ends(&k.kind, *c)) && k.kind.remap(&to_point, &to_curve));
        let mut own: BTreeSet<usize> = BTreeSet::new();
        for (_, curve) in self.curves.iter_mut().enumerate().filter(|(i, _)| !curves.contains_key(i)) {
            curve.kind.map_points(&|p| to_point(p).unwrap_or(p));
            own.extend(curve.kind.point_ids().into_iter().filter(|p| points.contains_key(p)));
        }
        for p in &own {
            if let Some(point) = self.points.get_mut(*p) {
                (point.link, point.fixed) = (None, false);
            }
        }
        // Nothing refers to the rest any more.
        let rest: BTreeSet<String> = points.keys().filter(|p| !own.contains(*p)).filter_map(|p| Some(self.points.get(*p)?.id.clone())).collect();
        let kept: Vec<usize> = curves.keys().copied().collect();
        self.remove_curves(&kept);
        let rest: Vec<usize> = self.points.iter().enumerate().filter(|(_, p)| rest.contains(&p.id)).map(|(i, _)| i).collect();
        self.remove_points(&rest);
        self.links.retain(|l| l.kept_from().is_none());
    }

    /// Which curve of its projection each of the `kept` curves of `link` is now: the one on the edge
    /// of its name, of the same kind, or on the edge `name_now` says that is. A circle can be an arc
    /// now, and an arc a circle ([`circle_and_arc`]). Of several it is the one that lies just where it
    /// did, else one on the circle it was on. What only lies there, on an edge of another name, isn't
    /// it: a hole can come to lie where another one went. A curve is looked for by its place alone
    /// where there is no name to go by, its own or the projection's: in a design saved before curves
    /// had them, and on edges without an exact one.
    fn kept_curves_now(&self, link: &Link, kept: &[usize], name_now: &impl Fn(&Link, &str) -> Option<NameNow>) -> BTreeMap<usize, usize> {
        let mut out = BTreeMap::new();
        let Some(from) = link.kept_from().and_then(|from| self.link(from)) else { return out };
        let now = self.link_curves(&from.id);
        let names = Some(from.curve_edges.as_slice()).filter(|names| names.len() == now.len()).unwrap_or_default();
        let has_names = names.iter().any(|name| !name.is_empty());
        let on = |wanted: &[String]| -> Vec<usize> {
            names.iter().zip(&now).filter(|(name, _)| !name.is_empty() && wanted.contains(*name)).map(|(_, k)| *k).collect()
        };
        let read: Vec<_> = now.iter().filter_map(|c| Some((*c, self.curve_reading(*c)?))).collect();
        for (i, c) in kept.iter().enumerate() {
            let (Some(curve), Some(was)) = (self.curves.get(*c), self.curve_reading(*c)) else { continue };
            let in_place = |among: &[usize]| {
                let there = read.iter().find(|(k, fresh)| among.contains(k) && same_curve(&was, fresh)).map(|(k, _)| *k);
                there.or_else(|| among.iter().copied().find(|k| self.shares_its_circle(*c, *k)))
            };
            let found = match link.curve_edges.get(i).filter(|name| has_names && !name.is_empty()) {
                None => in_place(&now),
                Some(name) => {
                    let (mut those, mut told) = (on(std::slice::from_ref(name)), true);
                    if those.is_empty() {
                        (those, told) = match name_now(from, name) {
                            Some(NameNow::One(name)) => (on(&[name]), true),
                            Some(NameNow::Pieces(pieces)) => (on(&pieces), false),
                            None => continue,
                        };
                    }
                    only(those.iter().copied()).filter(|_| told).or_else(|| in_place(&those))
                }
            };
            let same_kind =
                |k: &usize| self.curves.get(*k).is_some_and(|k| discriminant(&k.kind) == discriminant(&curve.kind) || circle_and_arc(curve, k));
            if let Some(k) = found.filter(same_kind) {
                out.insert(*c, k);
            }
        }
        out
    }

    /// Whether curves `a` and `b` are a whole circle and an arc of that circle.
    fn shares_its_circle(&self, a: usize, b: usize) -> bool {
        self.curves.get(a).zip(self.curves.get(b)).is_some_and(|(a, b)| circle_and_arc(a, b))
            && self.center(a).zip(self.center(b)).is_some_and(|(p, q)| near_point(p, q))
            && self.radius(a).zip(self.radius(b)).is_some_and(|(r, s)| !radii_apart(r, s))
    }

    /// The point of its projection kept point `p` of `link` is now, by what the `kept` curves through
    /// it are now (`found`): the centre of any of them about it, and for a corner the point where all
    /// of them still end. Of two such points, as for an edge projected alone, it is the one
    /// [`Sketch::same_end`] tells. When that can't be told the point isn't found: a dimension stays
    /// lost rather than go to the other end.
    fn kept_point_now(&self, p: usize, link: &Link, kept: &[usize], found: &BTreeMap<usize, usize>) -> Option<usize> {
        let at = self.point(p)?;
        if !kept.iter().any(|c| self.curves.get(*c).is_some_and(|c| c.kind.uses(p))) {
            return self.kept_lone_point_now(link, at);
        }
        let ends = |c: &Curve| c.kind.ends().map(|(a, b)| vec![a, b]).unwrap_or_default();
        let (mut places, mut told): (Option<Vec<usize>>, BTreeSet<usize>) = (None, BTreeSet::new());
        for c in kept {
            let Some(was) = self.curves.get(*c).filter(|c| c.kind.uses(p)) else { continue };
            let role = ["center", "major", "apex"].into_iter().find(|role| Self::curve_point(was, role) == Some(p));
            let here: Vec<usize> = match (role, found.get(c).and_then(|k| self.curves.get(*k))) {
                (Some(role), Some(now)) => Self::curve_point(now, role).into_iter().collect(),
                (Some("center"), None) => continue,
                (None, Some(now)) if ends(was).contains(&p) => {
                    told.extend(self.same_end(was, now, p));
                    ends(now)
                }
                _ => return None,
            };
            places = Some(match places {
                Some(before) => before.into_iter().filter(|q| here.contains(q)).collect(),
                None => here,
            });
        }
        let places: BTreeSet<usize> = places?.into_iter().collect();
        only(places.iter().copied()).or_else(|| only(told.into_iter()).filter(|q| places.contains(q)))
    }

    /// The end of `now` that end `p` of `was`, the same edge as it was, is. The order of its ends says
    /// so where their places agree ([`ends_now`]). An edge that went and came back can be read from its
    /// other end, though, and one turned half way round then looks like one that only moved: that isn't
    /// told, but for a line that lies just where it did.
    fn same_end(&self, was: &Curve, now: &Curve, p: usize) -> Option<usize> {
        let ((from, to), (start, end)) = (was.kind.ends()?, now.kind.ends()?);
        let (before, after) = ([self.point(from)?, self.point(to)?], [self.point(start)?, self.point(end)?]);
        match ends_now(before, after, SAME_TOL)? {
            EndsNow::InOrder => Some(if p == from { start } else { end }),
            EndsNow::Swapped if matches!(now.kind, CurveKind::Line { .. }) => Some(if p == from { end } else { start }),
            EndsNow::Swapped => None,
        }
    }

    /// The point of its projection a point of `link` on no curve, kept at `at`, is now. A projection of
    /// one thing alone, as a vertex or an edge seen end-on, is that point wherever it went. A point has
    /// no name of its own, so of a face's or a body's it is the one that lies just where it did.
    fn kept_lone_point_now(&self, link: &Link, at: Vec2) -> Option<usize> {
        let from = link.kept_from()?;
        let ends: BTreeSet<usize> = self.link_curves(from).into_iter().filter_map(|c| self.curves.get(c)).flat_map(|c| c.kind.point_ids()).collect();
        let lone: Vec<usize> = self.link_points(from).into_iter().filter(|p| !ends.contains(p)).collect();
        let alone = link.kind != LinkKind::Intersect && !matches!(link.source, LinkSource::Face { .. } | LinkSource::Body { .. });
        let all = only(lone.iter().copied()).filter(|_| alone && ends.is_empty());
        all.or_else(|| lone.into_iter().find(|p| self.point(*p).is_some_and(|q| near_point(q, at))))
    }
}
