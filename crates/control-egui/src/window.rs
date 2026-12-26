//! The window's own control requests over `egui::Context`, which any app answers the same way.

use serde_json::Value;

/// The window is minimised or fully covered (another macOS Space), so it presents no frames
/// (#1677). Unknown counts as shown: the screenshot deadline still ends a wait for a frame that
/// never comes.
pub fn hidden(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.viewport().visible()) == Some(false)
}

/// `ui.resize {width, height}`: the window's inner size in points at an interface scale of 100%,
/// so the scale changes what fits in the window and not the window. Kept within the app's `min`
/// (its window's minimum size) and 8192×8192.
pub fn resize(ctx: &egui::Context, params: &Value, min: [f32; 2]) -> Result<Value, String> {
    let f = |k: &str| params.get(k).and_then(Value::as_f64).filter(|x| x.is_finite());
    let (Some(w), Some(h)) = (f("width"), f("height")) else { return Err("missing width/height".into()) };
    // egui multiplies an inner size by the interface scale.
    let scale = ctx.zoom_factor();
    let side = |asked: f64, min: f32| (asked as f32).max(min).min(8192.0) / scale;
    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(side(w, min[0]), side(h, min[1]))));
    Ok(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The size asked for is the size the window gets, whatever the interface scale: at 200% a
    /// request for 3840×2160 made a window of 7680×4320.
    #[test]
    fn a_resize_gives_the_size_asked_for_at_every_interface_scale() {
        for scale in [0.5, 1.0, 2.0] {
            let ctx = egui::Context::default();
            ctx.set_zoom_factor(scale);
            let given = |width: f64, height: f64| {
                let mut asked = None;
                // The scale is taken up at the start of a frame.
                for _ in 0..2 {
                    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                        resize(ui.ctx(), &serde_json::json!({"width": width, "height": height}), [320.0, 240.0]).unwrap();
                    });
                    out.textures_delta.clear();
                    asked = out.viewport_output.get(&egui::ViewportId::ROOT).and_then(|v| {
                        v.commands.iter().rev().find_map(|c| if let egui::ViewportCommand::InnerSize(size) = c { Some(*size) } else { None })
                    });
                }
                // What the window backend makes of it.
                asked.unwrap() * ctx.zoom_factor()
            };
            assert_eq!(given(3840.0, 2160.0), egui::vec2(3840.0, 2160.0), "scale {scale}");
            assert_eq!(given(10.0, 1e9), egui::vec2(320.0, 8192.0), "scale {scale}: kept within the limits");
        }
    }
}
