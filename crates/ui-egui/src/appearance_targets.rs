//! What the Appearance dialog gives a look to, its Apply To row: bodies, faces, features or
//! components. For features it also tells which faces show the look, so the view can light exactly
//! those before it is given.

use std::cell::OnceCell;
use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use solidcraft_engine::doc::{Document, ModelBody, ModelState};
use solidcraft_engine::{Sel, Session};

use crate::SolveApp;
use crate::selection::{Accept, BODIES, FACES, FEATURES, OCCURRENCES, SelInput};
use crate::viewport::Hit;

/// The kind of thing the dialog's look goes to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ApplyTo {
    #[default]
    Bodies,
    Faces,
    Features,
    Components,
}

impl ApplyTo {
    pub(crate) const ALL: [Self; 4] = [Self::Bodies, Self::Faces, Self::Features, Self::Components];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Bodies => "Bodies",
            Self::Faces => "Faces",
            Self::Features => "Features",
            Self::Components => "Components",
        }
    }

    fn accept(self) -> Accept {
        match self {
            Self::Bodies => BODIES,
            Self::Faces => FACES,
            Self::Features => FEATURES,
            Self::Components => OCCURRENCES,
        }
    }

    /// The Objects input that picks this kind.
    pub(crate) fn input(self) -> SelInput {
        let input = SelInput::new(self.label(), self.accept(), true);
        if self == Self::Features { input.tip("appearance.pick_features") } else { input }
    }

    /// What the dialog opens with for what is selected: a body before a face, and a face before a
    /// feature. A selected component opens it on bodies, as ever: its own menu opens it on components.
    pub(crate) fn of_selection(s: &Session) -> Self {
        let any = |kind: fn(&Session, &Sel) -> bool| s.selection.iter().any(|sel| kind(s, sel));
        if any(|_, sel| matches!(sel, Sel::Body { .. })) {
            Self::Bodies
        } else if any(|_, sel| matches!(sel, Sel::Face { .. })) {
            Self::Faces
        } else if any(|s, sel| matches!(sel, Sel::Feature { id } if makes_faces(&s.doc, *id))) {
            Self::Features
        } else {
            Self::Bodies
        }
    }
}

/// Whether a feature can have a look: one that makes or changes a body.
pub(crate) fn makes_faces(doc: &Document, id: u64) -> bool {
    doc.feature(id).is_some_and(|feature| feature.kind.can_supply_bodies())
}

/// The component a picked placement places; a look on it shows on all its placements.
pub(crate) fn component_at(doc: &Document, path: &[u64]) -> Option<u64> {
    let placed = path.last()?;
    doc.occurrences.iter().find(|o| o.id == *placed).map(|o| o.component)
}

/// How assignment is told a component: by its name, as a script would read best, or by its id where
/// the name could mean another component or a placement.
pub(crate) fn component_target(doc: &Document, id: u64) -> String {
    let name = doc.components.iter().find(|c| c.id == id).map(|c| c.name.as_str());
    let shared = |name: &&str| {
        name.parse::<u64>().is_ok() || doc.components.iter().any(|c| c.id != id && c.name == *name) || doc.occurrences.iter().any(|o| o.name == *name)
    };
    name.filter(|name| !shared(name)).map_or_else(|| id.to_string(), str::to_owned)
}

/// The feature whose look a face shows; `None` where the history does not tell for certain.
pub(crate) fn feature_on(s: &Session, body: &str, face: usize) -> Option<u64> {
    let world = crate::open_meshing::session_world(s);
    solidcraft_engine::doc::feature_faces::feature_of_face(world.body(body)?, face).filter(|id| makes_faces(&s.doc, *id))
}

/// The faces of one feature in the model.
#[derive(Debug, Default)]
struct Made {
    id: u64,
    /// Those that show its look, by body.
    on: Vec<OnBody>,
    /// How many keep a look of their own.
    covered: usize,
    /// How many may be another feature's too, so they take nothing.
    unsure: usize,
}

#[derive(Debug)]
struct OnBody {
    body: String,
    faces: HashSet<usize>,
    /// As the view lights them, worked out once the body is shown.
    items: OnceCell<Vec<Sel>>,
}

/// The faces of some features, worked out for one state of the design.
#[derive(Debug)]
struct Kept {
    document: Weak<Document>,
    model: Weak<ModelState>,
    features: Vec<Made>,
}

/// The faces of the features picked and of the one under the pointer, kept until the design or the
/// features change: the dialog and the view ask at every frame.
#[derive(Clone, Debug, Default)]
pub(crate) struct Lit(Arc<Mutex<[Option<Kept>; 2]>>);

impl Lit {
    /// Asks about `ids` in one of the two places. `None` while face names of the model are not
    /// known: working them out walks the history, which the window does not wait for
    /// ([`unnamed`]). What was told before the design or the features changed is never told again.
    fn ask<R>(&self, app: &SolveApp, hovered: bool, ids: &[u64], tell: impl FnOnce(&ModelState, &[Made]) -> R) -> Option<R> {
        let model = crate::open_meshing::session_world(&app.session);
        let doc = &app.session.doc;
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let slot = kept.get_mut(usize::from(hovered))?;
        let current = slot.as_ref().is_some_and(|kept| {
            std::ptr::eq(kept.document.as_ptr(), Arc::as_ptr(doc))
                && std::ptr::eq(kept.model.as_ptr(), Arc::as_ptr(&model))
                && kept.features.iter().map(|made| made.id).eq(ids.iter().copied())
        });
        if !current {
            *slot = None;
            if model.bodies.iter().any(|body| is_unnamed(app, body)) {
                return None;
            }
            #[cfg(test)]
            WORKED_OUT.with(|n| n.set(n.get() + 1));
            *slot = Some(Kept { document: Arc::downgrade(doc), model: Arc::downgrade(&model), features: work_out(doc, &model, ids) });
        }
        slot.as_ref().map(|kept| tell(&model, &kept.features))
    }
}

#[cfg(test)]
thread_local! {
    /// How many times the faces of features were worked out, for the tests.
    pub(crate) static WORKED_OUT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn work_out(doc: &Document, model: &ModelState, ids: &[u64]) -> Vec<Made> {
    let mut made = doc.faces_taking_one_look(model, ids);
    ids.iter()
        .map(|id| {
            let of = made.remove(id).unwrap_or_default();
            let on_body = |faces: &[(String, usize)]| {
                let body = faces.first()?.0.clone();
                Some(OnBody { body, faces: faces.iter().map(|(_, face)| *face).collect(), items: OnceCell::new() })
            };
            let on = of.faces.chunk_by(|a, b| a.0 == b.0).filter_map(on_body).collect();
            Made { id: *id, on, covered: of.covered.len(), unsure: of.unsure.len() }
        })
        .collect()
}

/// Whether the faces of `body` still have to be named before a feature's are known among them.
fn is_unnamed(app: &SolveApp, body: &ModelBody) -> bool {
    !body.body.is_mesh() && crate::timeline::names_missing(app, body)
}

/// The bodies whose face names the dialog waits for, from when it applies to features:
/// [`crate::timeline::name_followed`] has them worked out before the pointer is on a face.
pub(crate) fn unnamed(app: &SolveApp) -> Option<(Arc<ModelState>, Vec<String>)> {
    open_on_features(app)?;
    let model = crate::open_meshing::session_world(&app.session);
    let missing = model.bodies.iter().filter(|body| is_unnamed(app, body)).map(|body| body.name.clone()).collect::<Vec<_>>();
    (!missing.is_empty()).then_some((model, missing))
}

/// Whether the feature of the face `hit` is not known yet, while the dialog applies to features: a
/// click works it out, the pointer passing over the face never does.
pub(crate) fn waits_for_names(app: &SolveApp, hit: &Hit) -> bool {
    let Hit::Face { body, .. } = hit else { return false };
    takes_features(app) && crate::open_meshing::session_world(&app.session).body(body).is_some_and(|body| is_unnamed(app, body))
}

/// While the dialog applies to features: how many bodies have their face names, for the light on
/// them to be made again as they are worked out.
pub(crate) fn names_known(app: &SolveApp) -> Option<usize> {
    let known = |body: &&ModelBody| !is_unnamed(app, body);
    takes_features(app).then(|| crate::open_meshing::session_world(&app.session).bodies.iter().filter(known).count())
}

fn feature_ids(items: &[Sel]) -> Vec<u64> {
    items.iter().filter_map(|sel| if let Sel::Feature { id } = sel { Some(*id) } else { None }).collect()
}

/// The open Appearance dialog's kept faces and picked features, while it applies to features.
fn open_on_features(app: &SolveApp) -> Option<(&Lit, Vec<u64>)> {
    let dialog = app.dialog.as_ref()?;
    let crate::dialogs::Kind::Appearance(k) = &dialog.kind else { return None };
    (k.apply_to == ApplyTo::Features).then(|| (&k.lit, dialog.inputs.first().map(|i| feature_ids(&i.items)).unwrap_or_default()))
}

/// Whether the Appearance dialog is open and picks features.
pub(crate) fn takes_features(app: &SolveApp) -> bool {
    open_on_features(app).is_some()
}

/// While the Appearance dialog applies to features: the faces that show the look of feature `id`,
/// a picked one or the one under the pointer. `None` otherwise, where a feature is lit as anywhere.
pub(crate) fn faces_lit(app: &SolveApp, id: u64) -> Option<Vec<Sel>> {
    let (lit, picked) = open_on_features(app)?;
    let hovered = !picked.contains(&id);
    let ids = if hovered { vec![id] } else { picked };
    lit.ask(app, hovered, &ids, |model, made| {
        let on = made.iter().filter(|made| made.id == id).flat_map(|made| &made.on).filter(|on| app.body_visible(&on.body));
        let items = |on: &OnBody| -> Vec<Sel> {
            let work_out = || model.body(&on.body).map(|body| crate::viewport::face_items(body, &on.faces)).unwrap_or_default();
            on.items.get_or_init(work_out).clone()
        };
        on.flat_map(items).collect()
    })
    .or_else(|| Some(Vec::new()))
}

/// What the pointer over a face lights while the dialog applies to features: the faces of the
/// feature a click on it picks.
pub(crate) fn hovered(app: &SolveApp, hover: Option<&Hit>) -> Vec<Sel> {
    let Some(hit @ Hit::Face { body, index, .. }) = hover else { return Vec::new() };
    if !takes_features(app) || waits_for_names(app, hit) {
        return Vec::new();
    }
    feature_on(&app.session, body, *index).and_then(|id| faces_lit(app, id)).unwrap_or_default()
}

/// What the dialog says about its picks, by field id. Of features: how many faces show the look,
/// and which of their faces do not and why. Of components: that every placement shows it.
pub(crate) fn notes(app: &SolveApp, k: &crate::dialogs_appearance::Ap, items: &[Sel]) -> Vec<(&'static str, String)> {
    if k.apply_to == ApplyTo::Components && !items.is_empty() {
        return vec![("component_placements", tr!(app, "appearance.component_placements").to_owned())];
    }
    let ids = feature_ids(items);
    if ids.is_empty() {
        return Vec::new();
    }
    let told = k.lit.ask(app, false, &ids, |_, made| {
        let sum = |count: fn(&Made) -> usize| made.iter().map(count).fold(0, usize::saturating_add);
        (sum(|made| made.on.iter().map(|on| on.faces.len()).fold(0, usize::saturating_add)), sum(|made| made.covered), sum(|made| made.unsure))
    });
    let Some((shown, covered, unsure)) = told else {
        return vec![("features_faces", tr!(app, "appearance.features_wait").to_owned())];
    };
    let mut notes = vec![match shown {
        0 => ("features_no_faces", tr!(app, "appearance.features_no_faces").to_owned()),
        n => ("features_faces", tr!("appearance.features_faces", count = &n.to_string())),
    }];
    if covered > 0 {
        notes.push(("features_covered", tr!("appearance.features_covered", count = &covered.to_string())));
    }
    if unsure > 0 {
        notes.push(("features_unsure", tr!("appearance.features_unsure", count = &unsure.to_string())));
    }
    notes
}
