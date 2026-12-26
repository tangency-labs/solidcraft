//! How often a kernel's full check of a result runs while a model is evaluated: the mode's value
//! and its words, and what recorded work left ([`Recorded`]), moved verbatim from solidcore's
//! adapter, which runs the checks (`solidcraft_kernel_solidcore::validation`). A value only: it checks nothing. And what one
//! body's validity checks found ([`Validity`]), which a kernel's [`BodyChecks`] answer with.

use serde::{Deserialize, Serialize};

/// When SMLib's full check of a result runs during a model evaluation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Validation {
    /// After every sweep, boolean and blend: a step whose result fails the check fails the
    /// feature there (how every evaluation checked before the mode existed).
    EachStep,
    /// Once per feature: the steps inside a feature are not checked, and each body the feature
    /// makes or changes is checked before it is kept, so a feature that makes a body the check
    /// refuses still fails, with the check's reason.
    #[default]
    EachFeature,
    /// Never (experimental): a body the check would refuse is kept.
    Off,
}

/// What work under a recording [`Validation::Off`] left (the kernel's `validating_recorded`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Recorded {
    /// A step left its check to the end of the feature: under [`Validation::EachFeature`] the
    /// bodies the feature keeps are checked (the kernel's `check_kept`).
    pub deferred: bool,
    /// The work is not what [`Validation::EachFeature`] would have done: a step skipped a check
    /// it makes at once under the other modes, or the caller said so (the kernel's
    /// `not_recordable`). Its bodies are not [`Validation::EachFeature`]'s, checked or not.
    pub diverged: bool,
}

impl Validation {
    pub const ALL: [Validation; 3] = [Validation::EachStep, Validation::EachFeature, Validation::Off];

    /// The mode's name: `each_step`, `each_feature` or `off` (as it is saved and sent).
    pub fn id(self) -> &'static str {
        match self {
            Validation::EachStep => "each_step",
            Validation::EachFeature => "each_feature",
            Validation::Off => "off",
        }
    }

    /// The mode named `id` ([`Validation::id`]), `None` for anything else.
    pub fn parse(id: &str) -> Option<Validation> {
        Validation::ALL.into_iter().find(|v| v.id() == id)
    }
}
/// What the validity checks found for one body ([`BodyChecks::validity`]). `Err` holds why a
/// check failed.
#[derive(Clone, Debug)]
pub struct Validity {
    /// The record: structure, then geometry against topology within tolerances.
    pub record: Result<(), String>,
    /// SMLib's `check(All)` of the record.
    pub smlib: Option<SmlibCheck>,
}

/// SMLib's verdict on a body.
#[derive(Clone, Debug)]
pub enum SmlibCheck {
    Valid,
    Invalid(String),
    /// The record can't be built in SMLib yet (a geometry kind the conversion doesn't take): no
    /// verdict, and no fault of the body's.
    NotSupported(String),
}

impl Validity {
    /// Every check that ran passed (SMLib's having no verdict does not fail it).
    #[must_use]
    pub fn ok(&self) -> bool {
        self.record.is_ok() && !matches!(self.smlib, Some(SmlibCheck::Invalid(_)))
    }
}

/// The validity checks of one kernel's bodies ([`crate::OpKind::Query`]).
pub trait BodyChecks: crate::Backend {
    /// Runs every validity check this kernel has on `body`.
    fn validity(&self, body: &Self::Form) -> Validity;
    /// The largest distance the record check measures between points of `body`'s record that
    /// should coincide, in mm. `Ok(None)` for a record with nothing to measure.
    ///
    /// # Errors
    /// The record cannot be made, or the check refuses it other than by a gap.
    fn largest_gap(&self, body: &Self::Form) -> Result<Option<f64>, String>;
    /// The first edge of `body` that runs through the inside of one of its faces: two of its faces
    /// cross. Not part of [`BodyChecks::validity`], the check a feature's result gets: asked for
    /// on its own (a check on request, a certified export), as it costs a solve for each edge that
    /// lies against a face it does not bound. A kernel without the test answers `Ok(None)`.
    ///
    /// # Errors
    /// The record cannot be made, or the test could not run.
    fn crossing(&self, body: &Self::Form) -> Result<Option<Crossing>, String> {
        let _ = body;
        Ok(None)
    }
}

/// An edge of a body that runs through the inside of one of its faces ([`BodyChecks::crossing`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Crossing {
    /// The edge's index in the body's record (`None` where the record does not name it).
    pub edge: Option<usize>,
    /// The face's index in the body's record (`None` where the record does not name it).
    pub face: Option<usize>,
    /// A point where the edge passes through the face, in mm.
    pub at: [f64; 3],
}

impl std::fmt::Display for Crossing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let index = |i: Option<usize>| i.map_or_else(|| "?".to_owned(), |i| i.to_string());
        let [x, y, z] = self.at;
        write!(f, "edge {} runs through face {} at ({x:.6}, {y:.6}, {z:.6})", index(self.edge), index(self.face))
    }
}
