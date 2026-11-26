//! A drawing's revision tags on paper (#3874): one group for each tag, a point-up equilateral
//! triangle round what it shows at its place on the sheet, its place the triangle's centroid. Its
//! text is set in the drawing's lettering by the dimension's text rule ([`Text::set`]), as large as
//! fits a gap inside every edge and at most a dimension's cap height; a large tag centres it on its
//! place. A tag too small for its text keeps its triangle and says the side that holds it.
//!
//! A tag reads no model: the sheet sets it with its own notes, in paper coordinates.
//!
//! A revision cloud on paper (#13061) is its outline's arcs ([`cloud_arcs`]) in the thin line, with
//! no text: its tag says which revision it marks. It reads no model either, and its arcs are the
//! kernel's: each chord's 120° arc through the point it bulges out to.

use solidcore_record::{Seg2, Vec2};
use solidcraft_geom::paper::{Group, Item, ObjectKind};
use solidcraft_geom::revision::{self, Cloud, RevisionRecord, Tag, TagText};
use solidcraft_kernel::planar;
use solidcraft_sketch::{PaperFonts, TextStyle};

use crate::drawing_dimension_paper::{GAP_MM, Layout, OnPaper, TEXT_MM, Text, placed, text_box};

/// What `tag` of `record` shows: its row's revision, its own text, or, its row deleted, what it showed.
pub(crate) fn shows(record: &RevisionRecord, tag: &Tag) -> String {
    match record.tag_text(tag) {
        TagText::Revision(text) | TagText::Override(text) | TagText::Lost(text) => text,
    }
}

/// `tag` showing `shows`, in lines `line_mm` wide: its group.
pub fn tag_group(tag: &Tag, shows: &str, line_mm: f64, lettering: &PaperFonts) -> OnPaper {
    let (at, side) = (Vec2::new(tag.at[0], tag.at[1]), tag.size_mm);
    let root3 = 3f64.sqrt();
    let (height, base) = (side * root3 * 0.5, at.y - side / (2.0 * root3));
    let corners = [Vec2::new(at.x, base + height), Vec2::new(at.x - side * 0.5, base), Vec2::new(at.x + side * 0.5, base)];
    let outline = (0..3).map(|i| Seg2::Line { a: corners[i], b: corners[(i + 1) % 3] }).collect();
    let items = vec![Item::Stroke { path: outline, closed: true, width_mm: line_mm, pattern: None }];
    let group = Group { object: tag.id, kind: ObjectKind::RevisionTag, items };
    let measured = Text::set(Some(shows), TEXT_MM, lettering, &TextStyle::default());
    let mut on = OnPaper { group, fonts: Vec::new(), why: measured.why, pending: measured.pending, layout: Layout::default() };
    if measured.runs.is_empty() {
        return on;
    }
    // A text `wide` caps across, a gap over the base, stays a gap from the sloping edges while
    // cap (1 + √3 wide / 2) + 3 gaps <= the height: the largest cap that fits.
    let wide = measured.half.x / measured.half.y;
    let needs = |cap: f64| cap * (1.0 + root3 * wide * 0.5) + 3.0 * GAP_MM;
    let fit = (height - 3.0 * GAP_MM) / (1.0 + root3 * wide * 0.5);
    let least = *solidcraft_doc::drawing::note::CAP_MM.start();
    let cap = fit.min(TEXT_MM);
    if fit.is_nan() || cap < least {
        let holds = (needs(least) * 2.0 / root3 * 10.0).ceil() / 10.0;
        on.why = Some(format!("its side is too short for its text: it needs a side of at least {holds} mm"));
        return on;
    }
    let text = Text::set(Some(shows), cap, lettering, &TextStyle::default());
    // From a gap over the base to the highest the sloping edges allow, as near the centroid as it can.
    let lowest = base + GAP_MM + text.half.y;
    let highest = base + height - 2.0 * GAP_MM - root3 * text.half.x - text.half.y;
    let centre = Vec2::new(at.x, at.y.max(lowest).min(highest));
    on.layout.text_boxes.push(text_box(centre, Vec2::X, text.half));
    on.group.items.extend(placed(text.runs, text.half, cap, centre, Vec2::X));
    (on.fonts, on.why, on.pending) = (text.fonts, text.why, text.pending);
    on
}

/// The angle each of a cloud's arcs turns through.
const CLOUD_SWEEP: f64 = 2.0 * std::f64::consts::FRAC_PI_3;

/// `cloud` on paper, its points measured from `origin` (the sheet's corner, or its view's centre), in
/// lines `line_mm` wide: one closed stroke of its arcs.
pub fn cloud_group(cloud: &Cloud, origin: Vec2, line_mm: f64) -> OnPaper {
    let points: Vec<[f64; 2]> = cloud.points.iter().map(|[x, y]| [origin.x + x, origin.y + y]).collect();
    let outline = Item::Stroke { path: cloud_arcs(&points, cloud.arc_mm, cloud.anticlockwise()), closed: true, width_mm: line_mm, pattern: None };
    let group = Group { object: cloud.id, kind: ObjectKind::RevisionCloud, items: vec![outline] };
    OnPaper { group, fonts: Vec::new(), why: None, pending: false, layout: Layout::default() }
}

/// The arcs of a cloud round `points` (a simple outline, `anticlockwise` or not), with chords about
/// `arc_mm` long ([`revision::chords`]), in order round the outline. Each arc turns through 120° and
/// bulges away from the outline's inside, and starts on the corner or cut where the one before it
/// ends. A chord the kernel finds no arc for (its ends one point) draws none.
pub(crate) fn cloud_arcs(points: &[[f64; 2]], arc_mm: f64, anticlockwise: bool) -> Vec<Seg2> {
    // Anticlockwise, the inside is on the left of each side, so each arc turns anticlockwise round a
    // centre on that side and bulges out to the right; clockwise, the reverse.
    let (turn, out) = if anticlockwise { (1.0, -1.0) } else { (-1.0, 1.0) };
    let mut arcs = Vec::new();
    for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
        let count = revision::chords(planar::straight_length(*a, *b), arc_mm);
        let at = |k: usize| {
            let t = k as f64 / count as f64;
            [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
        };
        for k in 0..count {
            let (p, q) = (at(k), at(k + 1));
            let Some(left) = planar::left_normal_between(p, q) else { continue };
            // A cursor off the chord's middle on its outside: the arc whose middle is nearest it.
            let cursor = [(p[0] + q[0]) * 0.5 + left[0] * out * arc_mm, (p[1] + q[1]) * 0.5 + left[1] * out * arc_mm];
            let through = planar::arc_third_point(p, q, cursor, None, Some(CLOUD_SWEEP));
            let Some((centre, radius, _)) = through.and_then(|t| planar::three_point_circle(p, q, t)) else { continue };
            let start = planar::direction_angle(centre, p);
            arcs.push(Seg2::Arc { center: Vec2::from(centre), radius, start, sweep: CLOUD_SWEEP * turn });
        }
    }
    arcs
}

#[cfg(test)]
#[path = "drawing_revision_paper_tests.rs"]
mod tests;
