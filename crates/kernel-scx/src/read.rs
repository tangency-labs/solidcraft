//! Another kernel's body read from the neutral model.
//!
//! The body read is the one given or it is refused: what scx would turn over, guess at or leave out of
//! the shape is an error with its name. A face or an edge that scx reads only from its net has its shape
//! but not what it was made as, and is named in [`HandedOver::not_kept`]. One that scx reads a little off
//! is taken within the tolerance the model states for it, and is named in [`HandedOver::moved`].

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use scx_brep::{Document, Entity};
use scx_cadir::{Gaps, Kind, LeftOut, NotKept as LeftOutOf, WhyLeftOut, key};
use scx_step::Note;
use solidcraft_kernel_api::neutral::{BodyKind, CurveCarrier, EdgeCarrier, Model, SurfaceCarrier};
use solidcraft_kernel_api::{BackendError, DefinitionKind, HandedOver, Item, Moved, MovedWhat, NeutralBody, NotKept, NotKeptReason};

use crate::body::ScxBody;
use crate::call::with_cx;
use crate::refusal::{not_asked, sorted};

const WHAT: &str = "read of the neutral model";

/// The body `given` holds: one solid or one sheet.
pub(crate) fn from_neutral(given: &NeutralBody) -> Result<HandedOver<ScxBody>, BackendError> {
    let model = &given.model;
    let kind = match model.bodies.as_slice() {
        [body] => body.kind,
        bodies => return Err(not_asked(WHAT, format_args!("{} bodies were given as one", bodies.len()))),
    };
    let read = with_cx(WHAT, &Document::default(), |cx| scx_cadir::read(model, Gaps::AsWritten, cx).map_err(|e| sorted(WHAT, e.kind(), e.name())))?;
    let body = only(read.bodies, "body")?.outcome.map_err(|e| sorted(WHAT, e.kind(), e.name()))?;
    if body.placement.is_some() {
        return Err(not_asked(WHAT, "the model places the body elsewhere"));
    }
    let region = only(body.regions, "region")?;
    if let Some(refused) = region.refused.first() {
        return Err(sorted(WHAT, refused.cause.kind(), format_args!("face {}: {}", refused.face, refused.cause.name())));
    }
    let read = region.outcome.map_err(|e| sorted(WHAT, e.kind(), e.name()))?;
    if let Some((kind, name)) = read.unread.first() {
        return Err(not_asked(WHAT, format_args!("a wire edge or free vertex lies beside the body's faces: {kind:?} {name}")));
    }
    let nets: HashSet<u64> = read.recognized.iter().filter(|r| matches!(r.built_on, scx_surface::Surface::Nurbs(_))).map(|r| r.face).collect();
    let moves = moves(&read.notes, model, &nets)?;
    if !read.findings.is_clean() {
        let first = read.findings.list.first().map(|f| format!("{f:?}")).or_else(|| read.findings.undecided.first().map(|u| format!("{u:?}")));
        return Err(BackendError::InvalidResult(format!("scx {WHAT}: the body read fails scx's check: {}", first.unwrap_or_default())));
    }
    if kind == BodyKind::Solid && !read.body.regions().any(|r| r.is_solid()) {
        return Err(BackendError::Invalid(format!("scx {WHAT}: a solid was given, and its faces don't close")));
    }

    let keys = read.key_map();
    let held = ScxBody::hold(read.body);
    let ids = held.ids();
    let became_faces = |i| {
        let read = keys.id_of(key::key(Kind::Face, i)).iter();
        read.filter_map(|e| if let Entity::Face(f) = e { Some(ids.face(*f)) } else { None }).collect::<Result<Vec<_>, _>>()
    };
    let became_edges = |i| {
        let read = keys.id_of(key::key(Kind::Edge, i)).iter();
        read.filter_map(|e| if let Entity::Edge(e) = e { Some(ids.edge(*e)) } else { None }).collect::<Result<Vec<_>, _>>()
    };
    let face_places: HashMap<&str, usize> = model.faces.iter().enumerate().map(|(i, f)| (f.id.as_str(), i)).collect();
    let edge_places: HashMap<&str, usize> = model.edges.iter().enumerate().map(|(i, e)| (e.id.as_str(), i)).collect();
    let faces = pairs(&given.faces, &face_places, became_faces)?;
    let edges = pairs(&given.edges, &edge_places, became_edges)?;
    let not_kept = not_kept(given, &region.left_out, |lost| {
        let place = |places: &HashMap<&str, usize>| places.get(lost.id.as_str()).copied();
        Ok(match lost.kind {
            Kind::Face => place(&face_places).map_or(Ok(Vec::new()), became_faces)?.into_iter().map(Item::MadeFace).collect(),
            _ => place(&edge_places).map_or(Ok(Vec::new()), became_edges)?.into_iter().map(Item::MadeEdge).collect(),
        })
    })?;
    let moved = moved(given, &moves, |kind, i| {
        Ok(match kind {
            Kind::Face => became_faces(i)?.into_iter().map(Item::MadeFace).collect(),
            _ => became_edges(i)?.into_iter().map(Item::MadeEdge).collect(),
        })
    })?;
    let (made_faces, made_edges) = (unnamed(ids.faces.len(), &faces), unnamed(ids.edges.len(), &edges));
    Ok(HandedOver { body: held, faces, edges, made_faces, made_edges, not_kept, moved })
}

/// A face or edge of the model, by its kind and place there, that scx read a little off.
pub(crate) struct Move {
    kind: Kind,
    place: usize,
    what: MovedWhat,
    distance: f64,
}

/// What scx read a little off by its `notes`, each within what the model allows there ([`allowed`]);
/// `nets` are the keys of the faces it built on a net.
///
/// # Errors
/// One is further off, isn't proved or is of something the model doesn't have; or there is any other
/// note: scx changed or guessed something, and the body isn't the one given.
pub(crate) fn moves(notes: &[Note], model: &Model, nets: &HashSet<u64>) -> Result<Vec<Move>, BackendError> {
    let taken = |note: &Note| {
        let (key, what, distance) = match *note {
            Note::Recognized { face, deviation } => (face, if nets.contains(&face) { MovedWhat::Net } else { MovedWhat::Surface }, deviation),
            // Without the proof the distance isn't one for the whole edge.
            Note::Fitted { edge, bound, proved: true, .. } => (edge, MovedWhat::TrimFitted, bound),
            // Proved wherever scx proves what it records, as it does here: `with_cx` keeps its default.
            Note::Projected { edge, bound, .. } => (edge, MovedWhat::TrimProjected, bound),
            _ => return None,
        };
        let (kind, place) = key::entity(key)?;
        let stated = match kind {
            Kind::Face => model.faces.get(place)?.tolerance,
            Kind::Edge => model.edges.get(place)?.tolerance,
            _ => return None,
        };
        (distance <= allowed(stated, model)).then_some(Move { kind, place, what, distance })
    };
    let said = |note| BackendError::Invalid(format!("scx {WHAT}: the body can't be read as it is written: {note:?}"));
    notes.iter().map(|note| taken(note).ok_or_else(|| said(note))).collect()
}

/// How far a face or edge that states `stated` may be read off where `model` has it, mm: what it
/// states, else what the model does, from the design's own tolerance to the most solidcore's reader
/// takes at its word.
pub(crate) fn allowed(stated: Option<f64>, model: &Model) -> f64 {
    const OWN: f64 = 1e-6;
    const MOST: f64 = 1e-3;
    stated.or(model.tolerance).map_or(OWN, |t| (t * model.units.millimetres()).clamp(OWN, MOST))
}

/// `moves` by the giver's ids; one the giver named no original for by `made`, its ids in the body
/// read. The greatest distance, where one is several times off in the same way.
fn moved(given: &NeutralBody, moves: &[Move], made: impl Fn(Kind, usize) -> Result<Vec<Item>, BackendError>) -> Result<Vec<Moved>, BackendError> {
    if moves.is_empty() {
        return Ok(Vec::new());
    }
    let (faces, edges) = (originals(&given.faces), originals(&given.edges));
    let mut most: BTreeMap<(Item, MovedWhat), f64> = BTreeMap::new();
    for m in moves {
        let own = match m.kind {
            Kind::Face => given.model.faces.get(m.place).and_then(|f| faces.get(f.id.as_str())).map(|id| Item::Face(*id)),
            _ => given.model.edges.get(m.place).and_then(|e| edges.get(e.id.as_str())).map(|id| Item::Edge(*id)),
        };
        for item in own.map_or_else(|| made(m.kind, m.place), |item| Ok(vec![item]))? {
            let most = most.entry((item, m.what)).or_insert(m.distance);
            *most = most.max(m.distance);
        }
    }
    Ok(most.into_iter().map(|((item, what), distance)| Moved { item, what, distance }).collect())
}

/// The giver's ids by the names of the model's faces or edges.
fn originals(pairs: &[(u64, String)]) -> HashMap<&str, u64> {
    pairs.iter().map(|(id, name)| (name.as_str(), *id)).collect()
}

/// The faces and edges scx read only from their nets (`left_out`), by the giver's ids; one the giver
/// named no original for by `made`, its ids in the body read. What the giver itself says it couldn't
/// write is not said again.
fn not_kept(
    given: &NeutralBody,
    left_out: &[LeftOut],
    made: impl Fn(&LeftOut) -> Result<Vec<Item>, BackendError>,
) -> Result<Vec<NotKept>, BackendError> {
    if left_out.is_empty() {
        return Ok(Vec::new());
    }
    let (faces, edges) = (originals(&given.faces), originals(&given.edges));
    let forms = Forms::of(&given.model);
    let said: HashSet<(Item, DefinitionKind)> = given.not_kept.iter().map(|lost| (lost.item, lost.kind)).collect();
    let mut all = Vec::with_capacity(left_out.len());
    for lost in left_out {
        let own = match lost.kind {
            Kind::Face => faces.get(lost.id.as_str()).map(|id| Item::Face(*id)),
            _ => edges.get(lost.id.as_str()).map(|id| Item::Edge(*id)),
        };
        let items = match own {
            Some(item) => vec![item],
            None => made(lost)?,
        };
        let kind = forms.kind(lost);
        all.extend(items.into_iter().filter(|item| !said.contains(&(*item, kind))).map(|item| NotKept { item, kind, reason: reason(lost) }));
    }
    Ok(all)
}

/// The model's curves and what lies on them, by id: what an edge, or the curve a face is swept from,
/// was before scx took its net.
struct Forms<'m> {
    curves: HashMap<&'m str, &'m CurveCarrier>,
    surfaces: HashMap<&'m str, &'m SurfaceCarrier>,
    /// The surface each face is on.
    faces: HashMap<&'m str, &'m str>,
    /// The curve each edge is on.
    edges: HashMap<&'m str, &'m str>,
}

impl<'m> Forms<'m> {
    fn of(model: &'m Model) -> Forms<'m> {
        let curve = |e: &'m EdgeCarrier| match e {
            EdgeCarrier::Curve(id) | EdgeCarrier::Bounded { curve: id, .. } => Some(id.as_str()),
            _ => None,
        };
        Forms {
            curves: model.curves.iter().map(|c| (c.id.as_str(), &c.carrier)).collect(),
            surfaces: model.surfaces.iter().map(|s| (s.id.as_str(), &s.carrier)).collect(),
            faces: model.faces.iter().map(|f| (f.id.as_str(), f.surface.as_str())).collect(),
            edges: model.edges.iter().filter_map(|e| Some((e.id.as_str(), curve(&e.carrier)?))).collect(),
        }
    }

    /// What the face or edge `lost` was.
    fn kind(&self, lost: &LeftOut) -> DefinitionKind {
        match lost.of {
            LeftOutOf::Blend => DefinitionKind::Blend,
            LeftOutOf::Offset => DefinitionKind::Offset,
            LeftOutOf::ScrewWall => DefinitionKind::ScrewWall,
            LeftOutOf::BallPatch => DefinitionKind::BallPatch,
            LeftOutOf::SurfaceForm => DefinitionKind::Form,
            LeftOutOf::CurveForm => {
                let id = if lost.kind == Kind::Face { self.swept_from(&lost.id) } else { self.edges.get(lost.id.as_str()).copied() };
                if id.is_some_and(|id| self.is_straight(id)) { DefinitionKind::Line } else { DefinitionKind::Conic }
            }
            // `Other`, and any kind scx adds later: `reason` names it.
            _ => DefinitionKind::Construction,
        }
    }

    /// The curve the surface of `face` is swept from.
    fn swept_from(&self, face: &str) -> Option<&'m str> {
        let mut id = self.faces.get(face).copied()?;
        // No surface is placed more often than there are surfaces, unless the placements go round.
        for _ in 0..=self.surfaces.len() {
            match *self.surfaces.get(id)? {
                SurfaceCarrier::Placed { basis, .. } => id = basis,
                SurfaceCarrier::Extrusion { profile, .. } | SurfaceCarrier::Revolution { profile, .. } => return Some(profile),
                _ => return None,
            }
        }
        None
    }

    /// Whether the curve `id`, placed or given by its net, is a straight line.
    fn is_straight(&self, mut id: &'m str) -> bool {
        for _ in 0..=self.curves.len() {
            match self.curves.get(id).copied() {
                Some(CurveCarrier::Placed { basis, .. }) => id = basis,
                Some(CurveCarrier::Form(form)) => id = &form.exact,
                Some(CurveCarrier::Line { .. }) => return true,
                _ => return false,
            }
        }
        false
    }
}

/// Why scx read `lost` only from its net.
fn reason(lost: &LeftOut) -> NotKeptReason {
    let why = match lost.why {
        WhyLeftOut::NotRead => "scx reads only its net".to_owned(),
        WhyLeftOut::Unusable => "its definition can't be used as it is written, so scx read only its net".to_owned(),
        WhyLeftOut::NotShown { bound: Some(off), limit } => {
            format!("its net may be {off:.1e} mm from its definition, where {limit:.1e} mm is allowed, so scx read only the net")
        }
        WhyLeftOut::NotShown { bound: None, limit } => {
            format!("its net isn't shown to be within {limit:.1e} mm of its definition, so scx read only the net")
        }
        other => format!("scx read only its net ({other:?})"),
    };
    NotKeptReason::Other(match lost.of {
        LeftOutOf::Other(name) => format!("{why} (the model calls it {name})"),
        _ => why,
    })
}

/// The one item of `items`.
fn only<T>(mut items: Vec<T>, what: &str) -> Result<T, BackendError> {
    match (items.pop(), items.len()) {
        (Some(item), 0) => Ok(item),
        (None, _) => Err(BackendError::Invalid(format!("scx {WHAT}: the body has no {what}"))),
        (Some(_), more) => Err(not_asked(WHAT, format_args!("the body has {} {what}s", more + 1))),
    }
}

/// The giver's id of each face or edge with the ids of what it became: `became` for the place in the
/// model (`places`) of the name it was written under.
fn pairs(
    named: &[(u64, String)],
    places: &HashMap<&str, usize>,
    became: impl Fn(usize) -> Result<Vec<u64>, BackendError>,
) -> Result<Vec<(u64, u64)>, BackendError> {
    let mut all = Vec::with_capacity(named.len());
    for (id, name) in named {
        let &place = places.get(name.as_str()).ok_or_else(|| BackendError::Invalid(format!("{WHAT}: nothing in it is named {name}")))?;
        all.extend(became(place)?.into_iter().map(|to| (*id, to)));
    }
    Ok(all)
}

/// The ids below `count` that no pair leads to.
fn unnamed(count: usize, pairs: &[(u64, u64)]) -> Vec<u64> {
    let named: BTreeSet<u64> = pairs.iter().map(|(_, to)| *to).collect();
    (0..).take(count).filter(|id| !named.contains(id)).collect()
}
