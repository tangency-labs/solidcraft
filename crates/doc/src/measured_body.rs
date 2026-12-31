//! What becomes of a measured body along the timeline (#39287).
//!
//! A kept measurement names its body as the feature that made it does, and keeps the point picked
//! where that feature put the body. The steps after it that move the body (a move to another
//! component, a Move in place) or make it anew as a sheet are followed here, as the design has them
//! now. So the point is on the same place of the body whether such a step is there, edited,
//! suppressed, past the history marker or deleted.

use std::collections::HashMap;
use std::sync::Arc;

use crate::{Document, FeatureKind, IDENTITY, Mat, Model, ModelBody, ModelState};
use solidcraft_kernel::api::record::Vec3;

/// A body, by its name and the feature that made it (0: not known).
type Named<'a> = (&'a str, u64);

/// A step of the timeline that moves bodies in place or converts one, with the model just before
/// it and just after.
struct Step {
    /// Its place among the features.
    at: usize,
    feature: u64,
    /// The body Convert to Sheet Metal takes (`None`: the step moves bodies).
    converts: Option<String>,
    before: Arc<ModelState>,
    after: Arc<ModelState>,
}

/// The model after each feature with its place among them, and the steps that move bodies or
/// convert one.
pub struct Timeline {
    made: HashMap<u64, (usize, Arc<ModelState>)>,
    steps: Vec<Step>,
}

/// A measured body as the timeline leaves it.
pub struct BodyNow {
    pub name: String,
    pub maker: u64,
    /// From where the feature that made it put it to where it is now.
    pub frame: Mat,
}

impl BodyNow {
    pub fn is(&self, b: &ModelBody) -> bool {
        b.name == self.name && b.feature == self.maker
    }
}

impl Timeline {
    pub fn of(doc: &Document, model: &Model) -> Timeline {
        let steps = model.results.iter().filter(|r| !r.skipped).map(|r| (r.id, &r.state));
        Self::through(doc, steps)
    }

    /// The timeline of the features `results` of `doc`, each with the model just after it.
    pub fn through<'a>(doc: &Document, results: impl Iterator<Item = (u64, &'a Arc<ModelState>)>) -> Timeline {
        let (mut made, mut steps) = (HashMap::new(), Vec::new());
        let mut before: Option<&Arc<ModelState>> = None;
        for (at, (id, state)) in results.enumerate() {
            let converts = match doc.feature(id).map(|f| &f.kind) {
                Some(FeatureKind::BodyTransfer { .. } | FeatureKind::Move { copy: false, .. }) => Some(None),
                Some(FeatureKind::SheetConvert { body, .. } | FeatureKind::SheetSurfaceConvert { body, .. }) => Some(Some(body.to_string())),
                _ => None,
            };
            if let (Some(converts), Some(before)) = (converts, before) {
                steps.push(Step { at, feature: id, converts, before: before.clone(), after: state.clone() });
            }
            made.insert(id, (at, state.clone()));
            before = Some(state);
        }
        Timeline { made, steps }
    }

    /// The body `maker` made under `name`, as the timeline leaves it.
    pub fn now(&self, name: &str, maker: u64) -> BodyNow {
        self.follow((name, maker), moved)
    }

    /// From where `maker` put its body `name` to where that is on `other`, which has the part of it
    /// measured now (`has`): the two were joined, or `other` was split off. Each step moves that part
    /// with the body it is on just then: the body itself, `other` once it has the part, or another
    /// one between them.
    pub fn onto(&self, name: &str, maker: u64, other: &ModelBody, has: &dyn Fn(&ModelBody) -> bool) -> Mat {
        let other = (other.name.as_str(), other.feature);
        let on = |st: &ModelState, body: Named| find(st, body).is_some_and(has);
        // What the body was copied from has the same names from the start: they tell nothing then.
        let copied = |b: Named| self.made.get(&maker).is_some_and(|(_, st)| on(st, b));
        let motion = |step: &Step, body: Named| {
            let own = on(&step.before, body);
            if on(&step.before, other) && !(own && copied(other)) {
                return moved(step, other);
            }
            if !own {
                let named = step.before.bodies.iter().filter(|b| has(b)).map(|b| (b.name.as_str(), b.feature));
                let mut between = named.filter(|b| !copied(*b));
                if let (Some(b), None) = (between.next(), between.next()) {
                    return moved(step, b);
                }
            }
            moved(step, body).or_else(|| moved(step, other))
        };
        self.follow((name, maker), motion).frame
    }

    /// Where `maker` put the point `at` of its body `name`, which lies there now.
    pub fn made_at(&self, name: &str, maker: u64, at: Vec3) -> Option<Vec3> {
        crate::mat_inverse(&self.now(name, maker).frame).map(|back| crate::apply_point(&back, at))
    }

    /// `body` through the steps after the one that made it: what moved before is no motion of it.
    fn follow(&self, body: Named, motion: impl Fn(&Step, Named) -> Option<Mat>) -> BodyNow {
        let made = self.made.get(&body.1);
        let frame = made.and_then(|(_, st)| find(st, body)).map_or(IDENTITY, ModelBody::support_frame);
        let mut now = BodyNow { name: body.0.to_string(), maker: body.1, frame };
        for step in self.steps.iter().filter(|step| made.is_none_or(|(at, _)| step.at > *at)) {
            let body = (now.name.as_str(), now.maker);
            let Some(source) = &step.converts else {
                if let Some(motion) = motion(step, body) {
                    now.frame = crate::mat_mul(&motion, &now.frame);
                }
                continue;
            };
            // The body the step itself read, not another one that was given its name since. The sheet
            // stands first of the bodies the step made: a copy of the body kept beside it is last.
            if *source == now.name
                && find(&step.before, body).is_some()
                && let Some(sheet) = step.after.bodies.iter().find(|b| b.feature == step.feature)
            {
                (now.name, now.maker) = (sheet.name.clone(), step.feature);
            }
        }
        now
    }
}

/// How `step` moved `body` (`None`: it is not there before and after it).
fn moved(step: &Step, body: Named) -> Option<Mat> {
    let (was, is) = (find(&step.before, body)?.support_frame(), find(&step.after, body)?.support_frame());
    if was == is {
        return Some(IDENTITY);
    }
    Some(crate::mat_mul(&is, &crate::mat_inverse(&was)?))
}

fn find<'a>(st: &'a ModelState, (name, maker): Named) -> Option<&'a ModelBody> {
    st.body(name).filter(|b| maker == 0 || b.feature == maker)
}
