//! Where the nominal values of tolerance analysis come from: a number, a design parameter or a
//! drawing dimension. `inspect.tolerance_stack` and the tolerance studies read them here, always as
//! the design is now: never overridden text, and never an earlier value.

use std::cell::OnceCell;
use std::collections::BTreeMap;

use solidcraft_doc::drawing::dimension::Status;
use solidcraft_doc::expr::{Kind, Value as ParameterValue};
use solidcraft_doc::tolerance_study::{DrawingDimensionSource, NominalSource};

use crate::Session;
use crate::drawing_view::ViewSessions;
use crate::schema::parameters::FailedFeature;
use crate::schema::tolerance_stack::DrawingDimensionReference;

/// Why a source gives no value. Each says what to do about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum SourceError {
    /// The design no longer has it.
    Lost(String),
    /// The design has it, and it gives no length now.
    Unreadable(String),
}

impl SourceError {
    pub(super) fn why(&self) -> &str {
        match self {
            Self::Lost(why) | Self::Unreadable(why) => why,
        }
    }
}

type Read<T> = std::result::Result<T, SourceError>;
type Parameters = (BTreeMap<String, ParameterValue>, BTreeMap<String, String>);

fn lost<T>(why: String) -> Read<T> {
    Err(SourceError::Lost(why))
}

fn unreadable<T>(why: String) -> Read<T> {
    Err(SourceError::Unreadable(why))
}

/// The sources of one call: the parameters are worked out once, and each state of the design that
/// drawing views show is built once.
pub(super) struct Sources<'a> {
    s: &'a Session,
    /// What messages call the row that holds the source.
    row: &'static str,
    parameters: OnceCell<Parameters>,
    views: ViewSessions<'a>,
}

impl<'a> Sources<'a> {
    pub(super) fn new(s: &'a Session, row: &'static str) -> Self {
        Self { s, row, parameters: OnceCell::new(), views: ViewSessions::new(s) }
    }

    /// The value in mm.
    pub(super) fn nominal(&mut self, source: &NominalSource) -> Read<f64> {
        match source {
            NominalSource::Value(value) => Ok(*value),
            NominalSource::Parameter(name) => self.parameter(name),
            NominalSource::DrawingDimension(at) => {
                let (drawing, dimension) = (solidcraft_doc::ids::encode(at.drawing), solidcraft_doc::ids::encode(at.dimension));
                let at_dimension = |why: String| format!("drawing `{drawing}`, dimension `{dimension}`: {why}");
                self.dimension(at).map_err(|e| match e {
                    SourceError::Lost(why) => SourceError::Lost(at_dimension(why)),
                    SourceError::Unreadable(why) => SourceError::Unreadable(at_dimension(why)),
                })
            }
        }
    }

    /// Whether the design still has the source, without measuring anything.
    pub(super) fn exists(&self, source: &NominalSource) -> bool {
        match source {
            NominalSource::Value(_) => true,
            NominalSource::Parameter(name) => {
                let (values, errors) = self.parameters();
                values.contains_key(name) || errors.contains_key(name)
            }
            NominalSource::DrawingDimension(at) => self.s.doc.drawing(at.drawing).is_some_and(|d| d.dimension(at.dimension).is_some()),
        }
    }

    fn parameters(&self) -> &Parameters {
        self.parameters.get_or_init(|| self.s.doc.param_values_with(Some(&self.s.model.state().driven_params())))
    }

    fn parameter(&self, name: &str) -> Read<f64> {
        let (values, errors) = self.parameters();
        if let Some(why) = errors.get(name) {
            return unreadable(format!("parameter `{name}` cannot be evaluated: {why}"));
        }
        let Some(value) = values.get(name) else {
            return lost(format!("parameter `{name}` not found in design; restore it or relink this {}", self.row));
        };
        match value.to_kind(Kind::Length) {
            Ok(v) if v.is_finite() => Ok(v),
            Ok(_) => unreadable(format!("parameter `{name}` does not have a finite numeric value")),
            Err(why) => unreadable(format!("parameter `{name}` must be a length: {why}")),
        }
    }

    fn dimension(&mut self, at: &DrawingDimensionSource) -> Read<f64> {
        let (s, row) = (self.s, self.row);
        let Some(drawing) = s.doc.drawing(at.drawing) else { return lost(format!("drawing not found; restore it or relink this {row}")) };
        let Some(dimension) = drawing.dimension(at.dimension) else {
            return lost(format!("dimension not found; restore it or relink this {row}"));
        };
        if dimension.kind.is_angle() {
            return unreadable("an angular dimension cannot supply a length".into());
        }
        let view = drawing.resolve_view(dimension.view).or_else(|why| unreadable(why.to_string()))?;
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
            let geometry_lost = matches!(resolved.status, Status::Lost(..));
            let (status, why, _) = super::drawing_dimension::status_words(resolved.status);
            let why = format!(
                "{status}{}. Inspect with drawing.dimension.inspect; repair lost geometry with drawing.dimension.repair",
                why.map(|why| format!(": {why}")).unwrap_or_default()
            );
            return if geometry_lost { lost(why) } else { unreadable(why) };
        }
        if !resolved.exact {
            return unreadable(format!("unverified geometry reference. Restore an exact reference or add a new dimension and relink this {row}"));
        }
        let measured = match at.member {
            Some(member) => match resolved.members.get(member) {
                Some(found) => found.measured,
                None => return lost(format!("member {member} not found")),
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
