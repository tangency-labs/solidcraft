//! Explicit contracts for the two pre-existing DXF producers. These are not
//! looser limits on the generic owned-file writer. Each file retains its immutable
//! producer plan, and serialization charges the actual stored geometry to it.
//! The compatibility route deliberately retains legacy geometry/text admission;
//! the ordinary DxfFile constructor keeps the strict owned-file admission.
//! Numbers follow the writer's one rule on both routes.

use super::{
    ARC_EXTENT_SAMPLES, DxfExportProfile, DxfFile, DxfLinetype, DxfShape, EntityView, LayerView, extend_extents, path, shape_work,
    write_drawing_views,
};
use crate::{IoError, Result};
use solidcore_record::Vec2;
use std::collections::{HashMap, hash_map::Entry};

#[derive(Clone, Copy, Debug)]
enum Producer {
    FlatPattern,
    CurrentView,
    CurrentViewArcs,
    #[cfg(any(test, feature = "dxf-legacy-baseline-tests"))]
    LegacyBaseline,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Budget {
    producer: Producer,
    pub(super) layers: usize,
    pub(super) entities: usize,
    values: usize,
    text_bytes: usize,
    bytes: usize,
}

fn invalid(message: &str) -> IoError {
    IoError::Invalid(format!("DXF producer compatibility: {message}"))
}

fn add(a: usize, b: usize) -> Result<usize> {
    a.checked_add(b).ok_or_else(|| invalid("producer plan count overflow"))
}

fn mul(a: usize, b: usize) -> Result<usize> {
    a.checked_mul(b).ok_or_else(|| invalid("producer plan count overflow"))
}

impl Budget {
    #[cfg(any(test, feature = "dxf-legacy-baseline-tests"))]
    pub(super) fn is_legacy_baseline(self) -> bool {
        matches!(self.producer, Producer::LegacyBaseline)
    }

    fn new(producer: Producer, layers: usize, entities: usize, values: usize, text_bytes: usize) -> Result<Self> {
        // A finite f64 in the retained fixed twelve-decimal spelling needs at
        // most 323 bytes. 2048 bytes per work value covers its coordinate tuple,
        // group codes and delimiters. Entity/layer allowances include handles,
        // subclasses, bounded generated names and TEXT's 250*7 encoded bytes.
        // This is an input-derived output ceiling, not a new 64MiB restriction
        // on producers that previously admitted larger output.
        let bytes = (values as u128)
            .checked_mul(2048)
            .and_then(|n| (entities as u128).checked_mul(4096).and_then(|v| n.checked_add(v)))
            .and_then(|n| (layers as u128).checked_mul(8192).and_then(|v| n.checked_add(v)))
            .and_then(|n| n.checked_add(16_384))
            .ok_or_else(|| invalid("producer byte-bound arithmetic overflow"))?;
        // String cannot represent a larger allocation on this target anyway.
        // Clamp only the conservative upper estimate to that intrinsic ceiling;
        // do not reject a valid 32-bit producer because its loose bound exceeds it.
        let addressable = isize::MAX as u128;
        let bytes = usize::try_from(bytes.min(addressable)).map_err(|_| invalid("producer byte bound is not addressable"))?;
        Ok(Self { producer, layers, entities, values, text_bytes, bytes })
    }

    pub(super) fn layer_name(self, name: &str, color: i16, linetype: DxfLinetype, weighted: bool) -> Result<()> {
        if weighted || name.len() > 700 {
            return Err(invalid("layer does not belong to the declared producer"));
        }
        #[cfg(any(test, feature = "dxf-legacy-baseline-tests"))]
        if self.is_legacy_baseline() {
            return if (1..=255).contains(&color) { Ok(()) } else { Err(invalid("legacy fixture layer color must be an index from 1 to 255")) };
        }
        if !name.is_ascii() {
            return Err(invalid("layer does not belong to the declared producer"));
        }
        let expected = match (self.producer, name) {
            (_, "0") => Some((7, DxfLinetype::Continuous)),
            (Producer::CurrentView | Producer::CurrentViewArcs, "VISIBLE") => Some((7, DxfLinetype::Continuous)),
            (Producer::CurrentView | Producer::CurrentViewArcs, "HIDDEN") => Some((8, DxfLinetype::Hidden)),
            (Producer::CurrentView | Producer::CurrentViewArcs, "SKETCH") => Some((5, DxfLinetype::Continuous)),
            (Producer::FlatPattern, "OUTLINE") => Some((7, DxfLinetype::Continuous)),
            (Producer::FlatPattern, "CUT") => Some((4, DxfLinetype::Continuous)),
            (Producer::FlatPattern, "TEXT") => Some((2, DxfLinetype::Continuous)),
            (Producer::FlatPattern, "ETCH") => Some((6, DxfLinetype::Continuous)),
            (Producer::FlatPattern, "BEND_UP") => Some((1, DxfLinetype::Dashed)),
            (Producer::FlatPattern, "BEND_DOWN") => Some((5, DxfLinetype::Dashed)),
            (Producer::FlatPattern, "BEND_NOTES") => Some((8, DxfLinetype::Continuous)),
            // The note beside each press-in hardware hole (`M3 nut`).
            (Producer::FlatPattern, "HARDWARE") => Some((8, DxfLinetype::Continuous)),
            (Producer::FlatPattern, "PERFORATION") => Some((3, DxfLinetype::Continuous)),
            // A roll's lines (where it starts and ends, and its middle), on a layer of their own so
            // a reader of the bend layers doesn't take a roll for bends.
            (Producer::FlatPattern, "ROLL") => Some((3, DxfLinetype::Continuous)),
            // A formed bead's centreline and footprint, by the side it stands out of.
            (Producer::FlatPattern, "FORM_UP") => Some((1, DxfLinetype::Dashed)),
            (Producer::FlatPattern, "FORM_DOWN") => Some((5, DxfLinetype::Dashed)),
            (Producer::FlatPattern, value) if pocket_name(value) => Some((3, DxfLinetype::Continuous)),
            _ => None,
        };
        if expected != Some((color, linetype)) {
            return Err(invalid("layer/style does not belong to the declared producer"));
        }
        Ok(())
    }

    fn shape(self, layer: &str, shape: &DxfShape) -> Result<()> {
        let admitted = match self.producer {
            Producer::CurrentView => matches!(shape, DxfShape::Line(..) | DxfShape::Polyline { .. }),
            Producer::CurrentViewArcs => {
                matches!(shape, DxfShape::Line(..) | DxfShape::Polyline { .. })
                    || (matches!(layer, "VISIBLE" | "SKETCH") && matches!(shape, DxfShape::Circle { .. } | DxfShape::Arc { .. }))
            }
            Producer::FlatPattern => match layer {
                "BEND_UP" | "BEND_DOWN" | "ROLL" | "FORM_UP" | "FORM_DOWN" => matches!(shape, DxfShape::Line(..)),
                "BEND_NOTES" | "HARDWARE" => matches!(shape, DxfShape::Text { .. }),
                "PERFORATION" => matches!(shape, DxfShape::Circle { .. }),
                _ => matches!(
                    shape,
                    DxfShape::Line(..)
                        | DxfShape::Polyline { .. }
                        | DxfShape::BulgedPolyline { .. }
                        | DxfShape::Circle { .. }
                        | DxfShape::Arc { .. }
                        | DxfShape::Ellipse { .. }
                        | DxfShape::Spline { .. }
                        | DxfShape::Text { .. }
                ),
            },
            #[cfg(any(test, feature = "dxf-legacy-baseline-tests"))]
            Producer::LegacyBaseline => matches!(
                shape,
                DxfShape::Point(_)
                    | DxfShape::Line(..)
                    | DxfShape::Polyline { .. }
                    | DxfShape::LwPolyline { .. }
                    | DxfShape::BulgedPolyline { .. }
                    | DxfShape::Circle { .. }
                    | DxfShape::Arc { .. }
                    | DxfShape::Ellipse { .. }
                    | DxfShape::Spline { .. }
                    | DxfShape::Text { .. }
            ),
        };
        if !admitted {
            return Err(invalid("geometry does not belong to the declared producer"));
        }
        Ok(())
    }
}

#[cfg(any(test, feature = "dxf-legacy-baseline-tests"))]
pub(super) fn baseline_file() -> Result<DxfFile<DxfShape>> {
    // The original 53 include the whole-text non-BMP witness after 10,000 BMP
    // scalars. The adapter admits no larger text work and is not production API.
    let mut budget = Budget::new(Producer::LegacyBaseline, 1024, 1_000_000, 1_000_000, 40_004)?;
    budget.bytes = crate::MAX_DRAWING_BYTES;
    DxfFile::with_export_budget(budget)
}

fn pocket_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("POCKET_") else { return false };
    let rest = ["TOP_Z", "BOTTOM_Z", "INTERNAL_Z"].into_iter().find_map(|prefix| rest.strip_prefix(prefix));
    // The depth unit in the name is the file's: `_MM` in a millimetre file, `_IN` in an inch one.
    let Some(rest) = rest.and_then(|value| value.strip_suffix("_MM").or_else(|| value.strip_suffix("_IN"))) else { return false };
    let Some((low, high)) = rest.split_once("_TO_") else { return false };
    let number = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit() || matches!(c, b'-' | b'.'));
    number(low) && number(high)
}

impl DxfFile<DxfShape> {
    /// Compatibility contract for the existing flat-pattern producer after its
    /// source geometry is admitted. Counts name contours supplied to path_shapes,
    /// bend records (a roll's line and a junction cut's two lines are planned as
    /// bend records) and already generated perforation holes. Actual consumption
    /// is checked again by the one writer; a smaller forged plan cannot extend it.
    pub fn for_flat_pattern_export(contours: usize, bends: usize, perforations: usize) -> Result<Self> {
        let path_entities = mul(contours, path::MAX_PATH_ITEMS)?;
        let entities = add(add(path_entities, mul(bends, 2)?)?, perforations)?;
        // An exact path item has at most 129 sampled extent points (ELLIPSE),
        // or <= 40 SPLINE values; bulged path vertices also fit this ceiling.
        // These are conservative ceilings, not allocated or consumed counts.
        // A modest contour count can exceed usize on wasm32 because every path
        // reserves the maximum curve complexity. Actual work stays checked.
        let values = (path_entities as u128) * 129 + (bends as u128) * 6 + (perforations as u128) * 2;
        let values = usize::try_from(values).unwrap_or(usize::MAX);
        let text_bytes = usize::try_from((bends as u128) * 2048).unwrap_or(usize::MAX);
        // Layer 0 and the twelve named roles, and at most one pocket layer per contour.
        let budget = Budget::new(Producer::FlatPattern, add(contours, 13)?, entities, values, text_bytes)?;
        Self::with_export_budget(budget)
    }

    /// Compatibility contract for the existing view producer's actual admitted
    /// projected lines and sketch paths. The shared upstream output counter
    /// already limits lines+paths to 1,000,000; connecting hidden lines reduces it.
    /// Sketch point counts may exceed the generic writer's 1,000,000-value cap.
    pub fn for_current_view_export(lines: usize, sketch_paths: usize, sketch_points: usize) -> Result<Self> {
        Self::current_view_export_plan(lines, sketch_paths, sketch_points, false, &[])
    }

    /// The current view's optional recognized-circle/arc output, with unchanged source limits.
    /// Each source line can contribute at most one ARC's 65 legacy extent samples;
    /// recognition only reduces the source entity count. Generic owned limits are unchanged.
    pub fn for_current_view_arc_export(lines: usize, sketch_paths: usize, sketch_points: usize) -> Result<Self> {
        Self::for_current_view_arc_export_with_sketch_arcs(lines, sketch_paths, sketch_points, &[])
    }

    /// The same source plan with the original point count of each visible sketch path that
    /// became one ARC. CIRCLEs use two extent values and already fit the path's point budget.
    /// Other sketch paths keep their original point work; no generic owned-file cap is added.
    pub fn for_current_view_arc_export_with_sketch_arcs(
        lines: usize,
        sketch_paths: usize,
        sketch_points: usize,
        arc_source_points: &[usize],
    ) -> Result<Self> {
        Self::current_view_export_plan(lines, sketch_paths, sketch_points, true, arc_source_points)
    }

    fn current_view_export_plan(lines: usize, sketch_paths: usize, sketch_points: usize, arcs: bool, arc_source_points: &[usize]) -> Result<Self> {
        let entities = add(lines, sketch_paths)?;
        if entities > 1_000_000 || sketch_points < mul(sketch_paths, 2)? {
            return Err(invalid("view plan does not match admitted output counts"));
        }
        if arc_source_points.len() > sketch_paths {
            return Err(invalid("view arc plan has more arcs than source paths"));
        }
        let mut arc_points = 0;
        let mut arc_top_up = 0;
        for &points in arc_source_points {
            if points < 2 {
                return Err(invalid("view arc source path requires at least two points"));
            }
            arc_points = add(arc_points, points)?;
            arc_top_up = add(arc_top_up, ARC_EXTENT_SAMPLES.saturating_sub(points))?;
        }
        let other_points = mul(sketch_paths - arc_source_points.len(), 2)?;
        if add(arc_points, other_points)? > sketch_points {
            return Err(invalid("view arc source counts exceed the sketch point plan"));
        }
        let producer = if arcs { Producer::CurrentViewArcs } else { Producer::CurrentView };
        let values_per_line = if arcs { ARC_EXTENT_SAMPLES } else { 2 };
        let values = add(add(mul(lines, values_per_line)?, sketch_points)?, arc_top_up)?;
        let budget = Budget::new(producer, 4, entities, values, 0)?;
        Self::with_export_budget(budget)
    }
}

/// A planned file in another unit: each shape with its lengths times `k` ([`DxfShape::scaled`]),
/// on the same layers in the same order. Its plan checks the copy as [`write`] checks a millimetre
/// file, so the unit never changes what is accepted. The copy is no larger than the file, whose
/// layers and entities the plan already caps.
pub(super) fn scaled(file: &DxfFile<DxfShape>, budget: Budget, k: f64) -> Result<DxfFile<DxfShape>> {
    let mut copy = DxfFile::with_export_budget(budget)?;
    let mut layers = Vec::new();
    layers.try_reserve_exact(file.layers().len()).map_err(|_| invalid("layer remap allocation failed"))?;
    for layer in file.layers() {
        layers.push(copy.declare_layer(layer.name(), layer.color(), layer.linetype(), layer.weight())?);
    }
    for entity in file.entities() {
        let layer = layers.get(file.layer_index(entity.layer())?).copied().ok_or_else(|| invalid("missing layer remap"))?;
        let source_text = entity.source_text().map(|source| source.transformed(Vec2::ZERO, k)).transpose()?;
        copy.push_with_source(layer, entity.geometry().scaled(k), entity.weight(), source_text)?;
    }
    Ok(copy)
}

/// Write a producer's file. The file is checked under its contract as it stands, with its
/// standard layers; a flat pattern's `profile` then says what each of those layers is written as
/// (nothing for a role that is off, whose entities are left out too). Without a profile every
/// layer and entity is written as it is. Lengths are already in `units`, which the header names.
pub(super) fn write(file: &DxfFile<DxfShape>, budget: Budget, profile: Option<&DxfExportProfile>, units: super::DxfUnits) -> Result<String> {
    if file.layers().len() > budget.layers || file.entities().len() > budget.entities {
        return Err(invalid("stored metadata exceeds the immutable producer plan"));
    }
    if profile.is_some() && !matches!(budget.producer, Producer::FlatPattern) {
        return Err(invalid("a DXF profile styles the flat pattern's roles only"));
    }
    for layer in file.layers() {
        budget.layer_name(layer.name(), layer.color(), layer.linetype(), layer.weight().is_some())?;
    }
    // With a profile: one entry per layer of the file, in its order.
    let written = match profile {
        None => None,
        Some(profile) => {
            let mut written = Vec::new();
            written.try_reserve_exact(file.layers().len()).map_err(|_| invalid("layer-view allocation failed"))?;
            written.extend(file.layers().iter().map(|l| profile.written(l.name(), l.color(), l.linetype())));
            Some(written)
        }
    };
    let written = written.as_deref();
    let mut values = 0usize;
    let mut text_bytes = 0usize;
    let mut samples = Vec::new();
    let mut extents = None;
    for (index, entity) in file.entities().iter().enumerate() {
        let layer = file.layer(entity.layer())?;
        if entity.weight().is_some() {
            return Err(invalid("producer entities do not have weight overrides"));
        }
        budget.shape(layer.name(), entity.geometry())?;
        if let Some(written) = written
            && written.get(file.layer_index(entity.layer())?).is_none_or(Option::is_none)
        {
            // Its role is off: checked as the producer's, but not written or measured.
            continue;
        }
        let count = shape_work(entity.geometry())?;
        values = add(values, count)?;
        if values > budget.values {
            return Err(invalid("stored geometry exceeds the immutable producer plan"));
        }
        if let DxfShape::Text { text, .. } = entity.geometry() {
            text_bytes = add(text_bytes, text.len())?;
            if text_bytes > budget.text_bytes {
                return Err(invalid("stored note text exceeds the immutable producer plan"));
            }
        }
        samples.clear();
        samples.try_reserve(count).map_err(|_| invalid("extent allocation failed"))?;
        entity.geometry().sample(&mut samples).map_err(|e| IoError::Invalid(format!("DXF entity {} on layer {:?}: {e}", index + 1, layer.name())))?;
        // Identical legacy sampled points/order and finite filtering. Storing
        // just the running min/max avoids the old global sample allocation.
        for point in samples.iter().copied().filter(|point| point.is_finite()) {
            extents = Some(extend_extents(extents, point));
        }
    }
    let mut layer_views = Vec::new();
    layer_views.try_reserve_exact(file.layers().len()).map_err(|_| invalid("layer-view allocation failed"))?;
    match written {
        None => {
            layer_views.extend(file.layers().iter().map(|l| LayerView {
                name: l.name(),
                color: l.color(),
                linetype: l.linetype(),
                weight: l.weight(),
            }));
            if matches!(budget.producer, Producer::FlatPattern) {
                // Legacy flat files put 0 first, then role/depth names in lexical order.
                // Sort borrowed metadata once, without rewriting in-memory handles.
                layer_views.sort_by(|a, b| a.name.cmp(b.name));
            }
        }
        Some(written) => {
            layer_views.extend(written.iter().flatten().map(|(name, color, linetype)| LayerView {
                name,
                color: *color,
                linetype: *linetype,
                weight: None,
            }));
            // The same order: 0 first, whatever a profile's names start with, then by name.
            layer_views.sort_by(|a, b| (a.name != "0", a.name).cmp(&(b.name != "0", b.name)));
            // Roles may share a layer: it is in the table once. DXF layer names ignore case, and
            // a layer has one colour and linetype.
            let mut seen: HashMap<String, (i16, DxfLinetype)> = HashMap::new();
            let mut agree = true;
            layer_views.retain(|view| match seen.entry(view.name.to_ascii_lowercase()) {
                Entry::Occupied(first) => {
                    agree &= *first.get() == (view.color, view.linetype);
                    false
                }
                Entry::Vacant(first) => {
                    first.insert((view.color, view.linetype));
                    true
                }
            });
            if !agree {
                return Err(IoError::Invalid("DXF profile: two roles share a layer but give it different colours or linetypes".into()));
            }
        }
    }
    let layers = layer_views.into_iter();
    let entities = file.entities().iter().filter_map(|e| {
        let layer = match written {
            None => file.layer(e.layer()).map(|layer| Some(layer.name())),
            Some(written) => file.layer_index(e.layer()).map(|index| written.get(index).and_then(Option::as_ref).map(|(name, ..)| name.as_ref())),
        };
        match layer {
            Ok(Some(layer)) => Some(Ok(EntityView { layer, shape: e.geometry(), weight: e.weight(), source_text: e.source_text() })),
            Ok(None) => None,
            Err(error) => Some(Err(error)),
        }
    });
    write_drawing_views(layers, entities, Some(budget.bytes), extents.unwrap_or((Vec2::ZERO, Vec2::ZERO)), units)
}
