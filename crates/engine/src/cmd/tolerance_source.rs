//! Where the nominal values of tolerance analysis come from: a number, a design parameter or a
//! drawing dimension. `inspect.tolerance_stack` and the tolerance studies read them here, always as
//! the design is now: never overridden text, and never an earlier value.

use std::cell::OnceCell;
use std::collections::BTreeMap;

use solidcraft_doc::DocError;
use solidcraft_doc::drawing::dimension::Status;
use solidcraft_doc::drawing::view::ResolvedView;
use solidcraft_doc::drawing_view::Pose;
use solidcraft_doc::expr::{self, Kind, Value as ParameterValue};
use solidcraft_doc::tolerance_study::{DrawingDimensionSource, NominalSource};

use crate::Session;
use crate::drawing_view::ViewSessions;
use crate::schema::parameters::FailedFeature;
use crate::schema::tolerance_stack::DrawingDimensionReference;
use crate::schema::tolerance_study_saved::StudyLinkState;

/// Why a source gives no value: how the link stands, and what to do about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SourceError {
    pub(super) state: StudyLinkState,
    pub(super) why: String,
}

type Read<T> = std::result::Result<T, SourceError>;
type Parameters = (BTreeMap<String, ParameterValue>, BTreeMap<String, String>);

fn no<T>(state: StudyLinkState, why: impl Into<String>) -> Read<T> {
    Err(SourceError { state, why: why.into() })
}

fn unreadable<T>(why: impl Into<String>) -> Read<T> {
    no(StudyLinkState::Unreadable, why)
}

/// The sources of one call: the parameters are worked out once, and each state of the design that
/// drawing views show is built once.
pub(super) struct Sources<'a> {
    s: &'a Session,
    /// What messages call the row that holds the source.
    row: &'static str,
    /// What to do about a source that is gone.
    repair: &'static str,
    /// The position every row is read in. None: each drawing view is read in a state of its own.
    one_state: Option<Pose>,
    parameters: OnceCell<Parameters>,
    views: ViewSessions<'a>,
}

impl<'a> Sources<'a> {
    /// The contributors of `inspect.tolerance_stack`.
    pub(super) fn of_stack(s: &'a Session) -> Self {
        let repair = "restore it or relink this contributor";
        Self { s, row: "contributor", repair, one_state: None, parameters: OnceCell::new(), views: ViewSessions::new(s) }
    }

    /// The variables of a tolerance study on `s`, whose joints are in `pose`. All are read in that one
    /// state: a drawing view fixed to another configuration, position or exploded view is refused, as
    /// a sum over it would mix two assemblies.
    pub(super) fn of_study(s: &'a Session, pose: Pose) -> Self {
        let repair = "choose another source or enter a value with `tolerance.study.edit`";
        Self { s, row: "variable", repair, one_state: Some(pose), parameters: OnceCell::new(), views: ViewSessions::new(s) }
    }

    /// The value in mm.
    pub(super) fn nominal(&mut self, source: &NominalSource) -> Read<f64> {
        match source {
            NominalSource::Expression(text) => self.expression(text),
            NominalSource::DrawingDimension(at) => self.drawing_dimension(at),
        }
    }

    pub(super) fn drawing_dimension(&mut self, at: &DrawingDimensionSource) -> Read<f64> {
        self.dimension(at).map_err(|e| {
            let (drawing, dimension) = (solidcraft_doc::ids::encode(at.drawing), solidcraft_doc::ids::encode(at.dimension));
            SourceError { state: e.state, why: format!("drawing `{drawing}`, dimension `{dimension}`: {}", e.why) }
        })
    }

    /// A length: a typed value, a parameter or a formula. Every number in it needs its unit, so that it
    /// means the same whatever unit the design is in.
    fn expression(&self, text: &str) -> Read<f64> {
        let names = expr::references(text);
        if let [name] = names.as_slice()
            && name == text.trim()
        {
            return self.parameter(name);
        }
        let (values, _) = self.parameters();
        for name in &names {
            self.known(name)?;
        }
        let lookup = |name: &str| values.get(name).copied().ok_or_else(|| DocError::Expr(format!("unknown parameter `{name}`")));
        let shown = solidcraft_feature_tolerance::study::shown(text);
        if let Err(why) = expr::eval_with(text, &lookup) {
            return unreadable(format!("`{shown}` cannot be evaluated: {why}"));
        }
        let Some(value) = expr::eval_with_units_given(text, &lookup).filter(|v| !v.unitless()) else {
            return unreadable(format!("`{shown}` must be a length, with a unit on every length in it, such as `30 mm`"));
        };
        match value.to_kind(Kind::Length) {
            Ok(v) if v.is_finite() => Ok(v),
            Ok(_) => unreadable(format!("`{shown}` does not have a finite value")),
            Err(why) => unreadable(format!("`{shown}` must be a length: {why}")),
        }
    }

    fn parameters(&self) -> &Parameters {
        self.parameters.get_or_init(|| self.s.doc.param_values_with(Some(&self.s.model.state().driven_params())))
    }

    /// The parameter's value, or why it has none.
    fn known(&self, name: &str) -> Read<ParameterValue> {
        let (values, errors) = self.parameters();
        if let Some(why) = errors.get(name) {
            return unreadable(format!("parameter `{name}` cannot be evaluated: {why}"));
        }
        values.get(name).copied().map_or_else(|| no(StudyLinkState::Lost, format!("parameter `{name}` not found in design; {}", self.repair)), Ok)
    }

    pub(super) fn parameter(&self, name: &str) -> Read<f64> {
        match self.known(name)?.to_kind(Kind::Length) {
            Ok(v) if v.is_finite() => Ok(v),
            Ok(_) => unreadable(format!("parameter `{name}` does not have a finite numeric value")),
            Err(why) => unreadable(format!("parameter `{name}` must be a length: {why}")),
        }
    }

    /// Refuses a view that does not show the one state the rows are read in.
    fn check_state(&self, view: &ResolvedView) -> Read<()> {
        let Some(pose) = &self.one_state else { return Ok(()) };
        let shows = self.views.choice(view);
        if shows.is_placed() || shows == self.views.state(None, pose) {
            return Ok(());
        }
        no(
            StudyLinkState::OtherState,
            "its view is fixed to another configuration, position or exploded view than the study is read in; \
             dimension a view that follows the design, or enter a value",
        )
    }

    fn dimension(&mut self, at: &DrawingDimensionSource) -> Read<f64> {
        let (s, row) = (self.s, self.row);
        let Some(drawing) = s.doc.drawing(at.drawing) else { return no(StudyLinkState::Lost, format!("drawing not found; {}", self.repair)) };
        let Some(dimension) = drawing.dimension(at.dimension) else {
            return no(StudyLinkState::Lost, format!("dimension not found; {}", self.repair));
        };
        if dimension.kind.is_angle() {
            return unreadable("an angular dimension cannot supply a length".into());
        }
        let view = drawing.resolve_view(dimension.view).or_else(|why| unreadable(why.to_string()))?;
        self.check_state(&view)?;
        let source_session = s.drawn(drawing, view.source).or_else(|why| unreadable(why.to_string()))?;
        // A view whose state cannot be built must not fall back to the currently placed model.
        let from = self.views.of(&view).or_else(|why| unreadable(format!("view cannot be evaluated: {why}")))?;
        // View copies only report failures added by the row. A placed model or a failed sketch
        // can still retain measurable geometry, so inspect the complete resolved rebuild.
        let failing: Vec<_> = FailedFeature::of(&from.model.results).into_iter().map(|f| f.feature).collect();
        if let Some(why) = crate::drawing_view::state_reason(source_session, &view, &failing) {
            return unreadable(format!("repair the view's references: {why}"));
        }
        if let Some(name) = failing.first() {
            return unreadable(format!("repair the failing feature `{name}` before measuring this view"));
        }
        let resolved = from.doc.resolve_dimensions(&from.model, drawing, &[at.dimension]).or_else(|why| unreadable(why.to_string()))?;
        let Some(resolved) = resolved.into_iter().next() else { return unreadable("dimension could not be read".into()) };
        if !matches!(resolved.status, Status::Ok | Status::Overridden) {
            let state = match resolved.status {
                Status::Lost(..) => StudyLinkState::Lost,
                Status::Suppressed => StudyLinkState::Suppressed,
                Status::Ambiguous(_) => StudyLinkState::Ambiguous,
                _ => StudyLinkState::Unreadable,
            };
            let (status, why, _) = super::drawing_dimension::status_words(resolved.status);
            let why = format!(
                "{status}{}. Inspect with drawing.dimension.inspect; repair lost geometry with drawing.dimension.repair",
                why.map(|why| format!(": {why}")).unwrap_or_default()
            );
            return no(state, why);
        }
        if !resolved.exact {
            return no(
                StudyLinkState::Inexact,
                format!("unverified geometry reference. Restore an exact reference or add a new dimension and relink this {row}"),
            );
        }
        let measured = match at.member {
            Some(member) => match resolved.members.get(member) {
                Some(found) => found.measured,
                None => return no(StudyLinkState::Lost, format!("member {member} not found")),
            },
            None if resolved.members.is_empty() => match resolved.measured {
                Some(measured) => measured,
                None => return unreadable("no current measurement".into()),
            },
            None => return unreadable("a chain, baseline or ordinate requires an explicit member".into()),
        };
        if measured.value.is_finite() { Ok(measured.value) } else { unreadable("measurement is not finite".into()) }
    }
}

impl From<&DrawingDimensionReference> for DrawingDimensionSource {
    fn from(r: &DrawingDimensionReference) -> Self {
        Self { drawing: r.drawing, dimension: r.dimension, member: r.member }
    }
}

impl From<DrawingDimensionSource> for DrawingDimensionReference {
    fn from(s: DrawingDimensionSource) -> Self {
        Self { drawing: s.drawing, dimension: s.dimension, member: s.member }
    }
}
