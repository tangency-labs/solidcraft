//! The schema choice when exporting a design to IFC. The import options are asked by
//! `import_options`, from the format table.

use crate::SolveApp;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExportSchema {
    Ifc2x3,
    #[default]
    Ifc4,
    Ifc4x3,
}

impl ExportSchema {
    fn format(self) -> &'static str {
        match self {
            Self::Ifc2x3 => "ifc2x3",
            Self::Ifc4 => "ifc",
            Self::Ifc4x3 => "ifc4x3",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExportDialog {
    pub schema: ExportSchema,
}

pub fn open_export(app: &mut SolveApp) {
    app.ifc_export = Some(ExportDialog::default());
}

pub fn show_export(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut dialog) = app.ifc_export.take() else { return };
    let (closed, action) = crate::ui_kit::Window::new(egui::Id::unique("sc_ifc_export"), "export", tr!("ifc.export.title"))
        .cards(2.0)
        .fields()
        .actions(tr!("ui.export"), tr!("ui.cancel"), None)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, true, |ui| {
            ui.label(tr!("ifc.export.description"));
            ui.add_space(6.0);
            ui.label(tr!("ifc.export.schema"));
            for (schema, label) in [(ExportSchema::Ifc4, "IFC4"), (ExportSchema::Ifc2x3, "IFC2X3"), (ExportSchema::Ifc4x3, "IFC4X3")] {
                let response = crate::ui_kit::radio(ui, label, &mut dialog.schema, schema);
                crate::scenario::publish_handle(&format!("ifc:export:{}", schema.format()), response.rect.center());
            }
        });

    match action {
        crate::ui_kit::Action::Ok => crate::toolbar::export_with_format(app, "ifc", dialog.schema.format()),
        crate::ui_kit::Action::None if !closed => app.ifc_export = Some(dialog),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_schema_defaults_to_ifc4_and_maps_all_supported_versions() {
        let dialog = ExportDialog::default();
        assert_eq!(dialog.schema.format(), "ifc");
        assert_eq!(ExportSchema::Ifc2x3.format(), "ifc2x3");
        assert_eq!(ExportSchema::Ifc4x3.format(), "ifc4x3");
    }
}
