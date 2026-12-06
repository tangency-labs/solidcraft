//! Optional `viewport@0.1` overlay & playback host bindings (RFC 0015 §3).
use super::*;
use craft_plugin::viewport as model;
use viewport_wit as wit;

pub(super) fn enabled(manifest: &Manifest) -> bool {
    manifest.granted_capabilities().iter().any(|capability| capability.starts_with("viewport@"))
}

pub(super) fn check_imports(engine: &Engine, component: &Component, manifest: &Manifest, runtime: &craft_plugin::RuntimeManifest) -> Result<()> {
    let package = craft_plugin::API.split_once('@').map(|(package, _)| package).unwrap_or(craft_plugin::API);
    let imports_viewport = component.component_type().imports(engine).any(|(name, _)| name.starts_with(&format!("{package}/viewport@")));
    if imports_viewport {
        if !enabled(manifest) {
            return Err(HostError::PermissionDenied { permission: "viewport@0.1 capability is not granted".into() });
        }
        if runtime.is_importer() || runtime.is_exporter() {
            return Err(HostError::PermissionDenied { permission: "viewport@0.1 overlays are only available to command and panel plugins".into() });
        }
    }
    Ok(())
}

fn color_role(value: wit::ColorRole) -> model::ColorRole {
    match value {
        wit::ColorRole::Accent => model::ColorRole::Accent,
        wit::ColorRole::AccentMuted => model::ColorRole::AccentMuted,
        wit::ColorRole::Ok => model::ColorRole::Ok,
        wit::ColorRole::Warn => model::ColorRole::Warn,
        wit::ColorRole::Danger => model::ColorRole::Danger,
        wit::ColorRole::Neutral => model::ColorRole::Neutral,
        wit::ColorRole::ScalarRamp => model::ColorRole::ScalarRamp,
    }
}

fn paint(value: wit::Paint) -> model::Paint {
    match value {
        wit::Paint::Role(role) => model::Paint::Role(color_role(role)),
        wit::Paint::Rgba(rgba) => model::Paint::Rgba(rgba),
    }
}

fn line_style(value: wit::LineStyle) -> model::LineStyle {
    match value {
        wit::LineStyle::Solid => model::LineStyle::Solid,
        wit::LineStyle::Dashed => model::LineStyle::Dashed,
        wit::LineStyle::Dotted => model::LineStyle::Dotted,
    }
}

fn primitive(value: wit::Primitive) -> model::Primitive {
    match value {
        wit::Primitive::Polyline(pl) => model::Primitive::Polyline(model::Polyline {
            id: pl.id,
            points: pl.points,
            times: pl.times,
            paint: paint(pl.paint),
            style: line_style(pl.style),
            width_px: pl.width_px,
            radius_mm: pl.radius_mm,
            depth_test: pl.depth_test,
        }),
        wit::Primitive::PolylineSequence(seq) => model::Primitive::PolylineSequence(model::PolylineSequence {
            id: seq.id,
            frame_times: seq.frame_times,
            point_count: seq.point_count,
            positions: seq.positions,
            scalars: seq.scalars,
            closed: seq.closed,
            paint: paint(seq.paint),
            radius_mm: seq.radius_mm,
            min_width_px: seq.min_width_px,
            depth_test: seq.depth_test,
        }),
        wit::Primitive::Points(ps) => model::Primitive::Points(model::PointSet {
            id: ps.id,
            points: ps.points,
            paint: paint(ps.paint),
            size_px: ps.size_px,
            depth_test: ps.depth_test,
        }),
        wit::Primitive::Label(lbl) => model::Primitive::Label(model::Label {
            id: lbl.id,
            at: model::Vec3::new(lbl.at.x, lbl.at.y, lbl.at.z),
            text: lbl.text,
            paint: paint(lbl.paint),
        }),
        wit::Primitive::Mesh(mesh) => model::Primitive::Mesh(model::MeshOverlay {
            id: mesh.id,
            positions: mesh.positions,
            normals: mesh.normals,
            indices: mesh.indices,
            paint: paint(mesh.paint),
            frame_times: mesh.frame_times,
            transforms: mesh.transforms,
            depth_test: mesh.depth_test,
        }),
    }
}

fn layer(value: wit::Layer) -> model::Layer {
    model::Layer {
        id: value.id,
        title: value.title,
        visible: value.visible,
        pickable: value.pickable,
        primitives: value.primitives.into_iter().map(primitive).collect(),
    }
}

fn timeline(value: wit::Timeline) -> model::Timeline {
    model::Timeline {
        duration: value.duration,
        unit: value.unit,
        looping: value.looping,
        default_speed: value.default_speed,
        markers: value.markers.into_iter().map(|m| model::TimelineMarker { time: m.time, label: m.label, role: color_role(m.role) }).collect(),
        motion_sync: value.motion_sync.map(|s| model::MotionStudySync { study_name: s.study_name, start_step: s.start_step, end_step: s.end_step }),
    }
}

impl<H: PluginHost> State<H> {
    fn viewport_check(&mut self) -> std::result::Result<(), PluginError> {
        self.check()?;
        if !self.viewport {
            return Err(self.fail(HostError::PermissionDenied { permission: "viewport@0.1 capability is not granted".into() }));
        }
        Ok(())
    }
}

impl<H: PluginHost> wit::Host for State<H> {
    fn set_layer(&mut self, value: wit::Layer) -> std::result::Result<(), PluginError> {
        self.viewport_check()?;
        let layer = layer(value);
        layer.validate().map_err(|error| self.fail(error))?;
        self.host.viewport_set_layer(&layer).map_err(|error| self.fail(error))
    }

    fn remove_layer(&mut self, id: String) -> std::result::Result<(), PluginError> {
        self.viewport_check()?;
        model::validate_id("viewport.layer.id", &id).map_err(|error| self.fail(error))?;
        self.host.viewport_remove_layer(&id).map_err(|error| self.fail(error))
    }

    fn clear_layers(&mut self) -> std::result::Result<(), PluginError> {
        self.viewport_check()?;
        self.host.viewport_clear_layers().map_err(|error| self.fail(error))
    }

    fn set_timeline(&mut self, value: Option<wit::Timeline>) -> std::result::Result<(), PluginError> {
        self.viewport_check()?;
        let timeline = value.map(timeline);
        if let Some(t) = &timeline {
            t.validate().map_err(|error| self.fail(error))?;
        }
        self.host.viewport_set_timeline(timeline.as_ref()).map_err(|error| self.fail(error))
    }
}
