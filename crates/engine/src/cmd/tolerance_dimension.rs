//! What a dimension of a saved drawing gives a tolerance calculation: its size as the model has it
//! now and the tolerance written on it. For `inspect.tolerance_stack` and the tolerance studies.
//!
//! Both are read from the dimension's record and its geometry, never from the text on the sheet,
//! which can be typed over. What cannot be read as a lower and an upper limit is refused with the
//! reason and never taken for zero (#36591).

use solidcraft_doc::drawing::dimension::{Dimension, DimensionRole, DimensionTolerance, Status};
use solidcraft_feature_tolerance::study::Limits;

use crate::Session;
use crate::drawing_view::ViewSessions;
use crate::schema::parameters::FailedFeature;
use crate::schema::tolerance_stack::DrawingDimensionReference;
use crate::schema::tolerance_study::{StudyRange, StudyWrittenTolerance};

/// A drawing dimension as it reads now.
pub(super) struct Measured {
    /// Its size in model mm.
    pub size: f64,
    /// The tolerance written on it.
    pub written: StudyWrittenTolerance,
    /// Whether the sheet shows typed text that leaves the size out.
    pub text_overridden: bool,
}

/// Measures `source` in its view's configuration, or says why not. `row` is what the caller's
/// messages call a row that links to a dimension.
pub(super) fn measure(
    s: &Session,
    sessions: &mut ViewSessions<'_>,
    source: &DrawingDimensionReference,
    row: &str,
) -> std::result::Result<Measured, String> {
    let link = format!("drawing `{}`, dimension `{}`", solidcraft_doc::ids::encode(source.drawing), solidcraft_doc::ids::encode(source.dimension));
    let refused = |why: String| format!("{link}: {why}");
    let drawing = s.doc.drawing(source.drawing).ok_or_else(|| refused(format!("drawing not found; restore it or relink this {row}")))?;
    let dimension = drawing.dimension(source.dimension).ok_or_else(|| refused(format!("dimension not found; restore it or relink this {row}")))?;
    if dimension.kind.is_angle() {
        return Err(refused("an angular dimension cannot supply a length".into()));
    }
    let view = drawing.resolve_view(dimension.view).map_err(|why| refused(why.to_string()))?;
    let source_session = s.drawn(drawing, view.source).map_err(|why| refused(why.to_string()))?;
    // A view whose state cannot be built must not fall back to the currently placed model.
    let from = sessions.of(&view).map_err(|why| refused(format!("view cannot be evaluated: {why}")))?;
    // View copies only report failures added by the row. A placed model or a failed sketch
    // can still retain measurable geometry, so inspect the complete resolved rebuild.
    let failing: Vec<_> = FailedFeature::of(&from.model.results).into_iter().map(|f| f.feature).collect();
    if let Some(why) = crate::drawing_view::state_reason(source_session, &view, &failing) {
        return Err(refused(format!("repair the view's references: {why}")));
    }
    if let Some(name) = failing.first() {
        return Err(refused(format!("repair the failing feature `{name}` before measuring this view")));
    }
    let resolved = from
        .doc
        .resolve_dimensions(&from.model, drawing, &[source.dimension])
        .map_err(|why| refused(why.to_string()))?
        .into_iter()
        .next()
        .ok_or_else(|| refused("dimension could not be read".into()))?;
    let text_overridden = matches!(resolved.status, Status::Overridden);
    if !matches!(resolved.status, Status::Ok | Status::Overridden) {
        let (status, why, _) = super::drawing_dimension::status_words(resolved.status);
        return Err(refused(format!(
            "{status}{}. Inspect with drawing.dimension.inspect; repair lost geometry with drawing.dimension.repair",
            why.map(|why| format!(": {why}")).unwrap_or_default()
        )));
    }
    if !resolved.exact {
        return Err(refused(format!("unverified geometry reference. Restore an exact reference or add a new dimension and relink this {row}")));
    }
    let measured = match source.member {
        Some(member) => resolved.members.get(member).map(|member| member.measured).ok_or_else(|| refused(format!("member {member} not found")))?,
        None if resolved.members.is_empty() => resolved.measured.ok_or_else(|| refused("no current measurement".into()))?,
        None => return Err(refused("a chain, baseline or ordinate requires an explicit member".into())),
    };
    if !measured.value.is_finite() {
        return Err(refused("measurement is not finite".into()));
    }
    Ok(Measured { size: measured.value, written: written(dimension, source.member.is_some()), text_overridden })
}

/// The tolerance written on `dimension`, or on it as a whole when one `member` of it is read.
fn written(dimension: &Dimension, member: bool) -> StudyWrittenTolerance {
    if member {
        return StudyWrittenTolerance::Member;
    }
    match (dimension.role, &dimension.tolerance) {
        (DimensionRole::Auxiliary, _) => StudyWrittenTolerance::Auxiliary,
        (DimensionRole::Exact, _) => StudyWrittenTolerance::Exact,
        (DimensionRole::Normal, None) => StudyWrittenTolerance::None,
        (DimensionRole::Normal, Some(DimensionTolerance::PlusMinus { plus, minus })) => {
            StudyWrittenTolerance::Deviations(StudyRange { lower: 0.0 - minus, upper: *plus })
        }
        (DimensionRole::Normal, Some(DimensionTolerance::Limits { upper, lower })) => {
            StudyWrittenTolerance::Sizes(StudyRange { lower: *lower, upper: *upper })
        }
        (DimensionRole::Normal, Some(DimensionTolerance::Fit { fit })) => StudyWrittenTolerance::Fit(fit.clone()),
    }
}

impl Measured {
    /// The deviations from the size that the dimension allows, or why it gives none.
    pub fn limits(&self) -> std::result::Result<Limits, String> {
        Err(match &self.written {
            StudyWrittenTolerance::Deviations(StudyRange { lower, upper }) => return Ok(Limits { lower: *lower, upper: *upper }),
            StudyWrittenTolerance::Sizes(StudyRange { lower, upper }) => {
                return Ok(Limits { lower: lower - self.size, upper: upper - self.size });
            }
            StudyWrittenTolerance::Fit(fit) => {
                format!("the dimension has the fit `{fit}`, and SolidCraft does not know its limits yet. Enter them, or write them on the dimension")
            }
            StudyWrittenTolerance::None => {
                "no tolerance is written on the dimension. Write one there or enter the limits; a size that does not vary is \"exact\"".into()
            }
            StudyWrittenTolerance::Auxiliary => {
                "a reference dimension in parentheses has no tolerance of its own. Enter the limits, or link the dimension that has them".into()
            }
            StudyWrittenTolerance::Exact => {
                "an exact dimension in a box has no plus or minus: its tolerance is a geometric one. Enter the limits".into()
            }
            StudyWrittenTolerance::Member => {
                "a member of a chain, baseline or ordinate dimension has no tolerance of its own. Enter the limits".into()
            }
        })
    }

    /// Whether `limits` differ from the ones written on the dimension, `None` when it has none.
    pub fn differ(&self, limits: Limits) -> Option<bool> {
        let written = self.limits().ok()?;
        // Limits written as sizes are off by what subtracting and typing in decimals round.
        let same = |a: f64, b: f64| (a - b).abs() <= 4.0 * f64::EPSILON * (self.size.abs() + a.abs() + b.abs());
        Some(!(same(limits.lower, written.lower) && same(limits.upper, written.upper)))
    }
}
