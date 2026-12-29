//! Document RGB and optional separate opacity editing. Interface paint uses tokens; gradients are colour data.
use super::recent_colors::{MAX_RECENT_COLORS, recent_colors, remember_color};
use super::{layout::label, metrics::dimension};
use crate::BackingTooltipExt as _;
use crate::{Container, Surface};
use egui::{Color32, Response, Sense, Ui, ecolor::HsvaGamma, pos2, vec2};
use solidcraft_theme::Tokens;

fn publish(key: &str, response: &Response) {
    solidcraft_ui_registry::publish_rect(key, response.rect);
    solidcraft_ui_registry::publish_handle(key, response.rect.center());
}

/// Linear RGB swatch and precise channel fields. The preview is clipped to display gamut;
/// HDR values and sub-byte precision stay intact until a control is edited.
/// Tokens: control_height, space_4, control_fill/border and the shared colour popover.
pub fn linear_color_field(ui: &mut Ui, rgb: &mut [f64; 3], maximum: f64) -> Response {
    let maximum = if maximum.is_finite() { maximum.clamp(1.0, 1e6) } else { 1e6 };
    let mut changed = false;
    let output = ui.horizontal(|ui| {
        let preview = rgb.map(|v| if v.is_finite() { v.clamp(0.0, 1.0) as f32 } else { 0.0 });
        let color = Color32::from(egui::Rgba::from_rgb(preview[0], preview[1], preview[2]));
        let mut bytes = [color.r(), color.g(), color.b()];
        if color_field(ui, &mut bytes).changed() {
            let linear = egui::Rgba::from(solidcraft_theme::srgb(bytes.map(|c| f32::from(c) / 255.0))).to_array();
            for (channel, value) in rgb.iter_mut().zip(linear) {
                *channel = f64::from(value);
            }
            changed = true;
        }
        let width = ((ui.available_width() - Tokens::get().space_4 * 2.0) / 3.0).max(Tokens::get().space_16);
        for (index, value) in rgb.iter_mut().enumerate() {
            ui.push_id(index, |ui| {
                ui.set_width(width);
                changed |= super::number_field(ui, value, 0.0..=maximum, 0.01, "").changed();
            });
        }
    });
    let mut response = output.response;
    if changed {
        response.mark_changed();
    }
    response
}

/// Shared colour button and outside-click-dismissed popover. Retains the enclosing row handle.
pub fn color_field(ui: &mut Ui, rgb: &mut [u8; 3]) -> Response {
    color_field_inner(ui, rgb, None, false)
}

/// The same picker, editing the caller's exact opacity without premultiplying RGB.
/// Call the opaque `color_field` instead when transparency is prohibited (including PBR).
pub fn color_field_with_opacity(ui: &mut Ui, rgb: &mut [u8; 3], opacity: &mut f64) -> Response {
    color_field_inner(ui, rgb, Some(opacity), false)
}

/// The same picker with a non-editable mixed-value label. Pass no opacity for opaque/PBR callers.
/// Explicitly accepting the first colour still reports an edit when targets have mixed colours.
/// An empty label draws no text: for a field without a colour yet, where picking the one shown counts.
pub fn mixed_color_field(ui: &mut Ui, rgb: &mut [u8; 3], opacity: Option<&mut f64>, mixed: Option<&str>) -> Response {
    let response = color_field_inner(ui, rgb, opacity, mixed.is_some());
    if let Some(mixed) = mixed.filter(|label| !label.is_empty()) {
        super::text(ui, mixed, super::Text::Note("color:mixed"));
    }
    response
}

/// The same picker drawn as a sample of a [`super::centred_swatch_grid`]: the colour of the
/// user's own beside the listed ones, ringed as they are when it is the one in use.
pub fn color_field_swatch(ui: &mut Ui, rgb: &mut [u8; 3], selected: bool, tip: &str) -> Response {
    let t = Tokens::get();
    let side = t.control_height + t.space_6;
    let (allocation, response) = ui.allocate_exact_size(vec2(side, side), Sense::click());
    let rect = allocation.shrink(t.space_2);
    if selected {
        ui.painter().rect_stroke(allocation, t.radius_lg, egui::Stroke::new(t.space_2, t.form_primary), egui::StrokeKind::Inside);
    }
    let color = solidcraft_theme::srgb(rgb.map(|c| f32::from(c) / 255.0));
    ui.painter().rect(rect, t.control_radius, color, t.control_border_stroke(t.border), egui::StrokeKind::Inside);
    // a plus tells it from a listed colour, in the theme's ink that reads on it
    let ink = super::layout::ink_on(&t, color, t.form_ink, 3.0);
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "+", egui::FontId::proportional(t.font_subtitle), ink);
    color_popup(ui, response, rgb, None, false).backing_on_hover_text(tip)
}

fn color_field_inner(ui: &mut Ui, rgb: &mut [u8; 3], opacity: Option<&mut f64>, mixed: bool) -> Response {
    let t = Tokens::get();
    let (rect, response) = ui.allocate_exact_size(vec2(t.control_height + t.space_6, t.control_height), Sense::click());
    ui.painter().rect(
        rect,
        t.control_radius,
        solidcraft_theme::srgb(rgb.map(|c| f32::from(c) / 255.0)),
        t.control_border_stroke(t.control_border),
        egui::StrokeKind::Inside,
    );
    let response = color_popup(ui, response, rgb, opacity, mixed);
    if ui.style().explanation_tooltips { response.backing_on_hover_text(solidcraft_ui_text::tr_by_id("color.edit")) } else { response }
}

/// The picker's popover, opened by a click on `response`.
fn color_popup(ui: &mut Ui, mut response: Response, rgb: &mut [u8; 3], opacity: Option<&mut f64>, mixed: bool) -> Response {
    let t = Tokens::get();
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ColorWell, ui.is_enabled(), solidcraft_ui_text::tr_by_id("color.edit")));
    publish(&format!("dialog:color:{}", label(ui)), &response);
    let mut edited = false;
    let popup = Container::new(ui.ctx(), Surface::Popup)
        .menu(&response)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .width(t.form_card_width)
        .frame(
            Container::popup_frame(ui.style())
                .fill(t.control_fill)
                .stroke(t.control_border_stroke(t.border))
                .corner_radius(t.radius_xl)
                .inner_margin(t.space_12),
        )
        .show(|ui| {
            super::scope(ui, |ui| {
                edited = if opacity.is_some() || mixed { color_popover_with_opacity(ui, rgb, opacity, mixed) } else { color_popover(ui, rgb) };
            });
        });
    if popup.is_some() && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        response.request_focus();
    }
    if edited {
        response.mark_changed();
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A wheel button for an opaque picker with a single copyable hex field.
pub fn color_wheel_field(ui: &mut Ui, size: egui::Vec2, rgb: &mut [u8; 3], label: &str) -> Response {
    let t = Tokens::get();
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ColorWell, ui.is_enabled(), label));
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, t.control_radius, t.hover);
    }
    let center = rect.center();
    let radius = rect.width().min(rect.height()) * 0.39;
    let mut wheel = egui::Mesh::default();
    const SECTORS: u32 = 24;
    for i in 0..=SECTORS {
        let h = i as f32 / SECTORS as f32;
        let direction = egui::Vec2::angled(h * std::f32::consts::TAU);
        let color = Color32::from(HsvaGamma { h, s: 1.0, v: 1.0, a: 1.0 });
        wheel.colored_vertex(center + direction * radius, color);
        wheel.colored_vertex(center + direction * (radius * 0.63), color);
        if i < SECTORS {
            let j = i * 2;
            wheel.add_triangle(j, j + 1, j + 2);
            wheel.add_triangle(j + 1, j + 2, j + 3);
        }
    }
    ui.painter().add(egui::Shape::mesh(wheel));
    ui.painter().circle_filled(center, radius * 0.45, Color32::from_rgb(rgb[0], rgb[1], rgb[2]));
    let before = *rgb;
    let popup = Container::new(ui.ctx(), Surface::Popup)
        .menu(&response)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .width(t.control_height * 7.5)
        .show(|ui| super::scope(ui, |ui| compact_color_popover(ui, rgb)));
    if popup.is_some() && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        response.request_focus();
    }
    if *rgb != before {
        response.mark_changed();
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand).backing_on_hover_text(label)
}

fn compact_color_popover(ui: &mut Ui, rgb: &mut [u8; 3]) {
    let t = Tokens::get();
    let id = ui.scope_id().with("compact_color");
    let color = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
    let (saved, mut hsv, mut hex) =
        ui.ctx().data(|d| d.get_temp::<([u8; 3], HsvaGamma, HexEdit)>(id)).unwrap_or_else(|| (*rgb, color.into(), HexEdit::new(*rgb, None)));
    if saved != *rgb {
        hsv = color.into();
    }
    hex.sync(*rgb, None);
    if color_gradients(ui, &mut hsv, dimension(ui.available_width()), t.control_height * 4.5) {
        let color = Color32::from(hsv);
        *rgb = [color.r(), color.g(), color.b()];
        hex.set(*rgb, None);
    }
    ui.horizontal(|ui| {
        let label = ui.label(solidcraft_ui_text::tr_by_id("color.hex"));
        let response = ui
            .allocate_ui(vec2(t.control_height * 4.0, t.control_height), |ui| {
                super::cell_editor(ui, id.with("hex"), &mut hex.draft, solidcraft_ui_text::tr_by_id("color.hex_hint"), false).labelled_by(label.id)
            })
            .inner;
        publish("color:hex", &response);
        if response.changed()
            && let Some((value, None)) = solidcraft_color::hex::parse_digits(hex.draft.trim().strip_prefix('#').unwrap_or(hex.draft.trim()))
        {
            *rgb = value;
            hex.set(*rgb, None);
            hsv = Color32::from_rgb(rgb[0], rgb[1], rgb[2]).into();
        }
        let (_, rect) = ui.allocate_space(egui::Vec2::splat(t.control_height));
        let copy = super::icon_button_at(ui, rect, "copy", solidcraft_ui_text::tr_by_id("color.copy"));
        publish("color:copy", &copy);
        if copy.clicked() {
            ui.ctx().copy_text(hex.accepted.clone());
        }
    });
    ui.ctx().data_mut(|d| d.insert_temp(id, (*rgb, hsv, hex)));
}

/// Popover body, also rendered independently by the gallery. Format is global, alpha is opaque.
/// Tokens: form_card_width, control_*, form_*, on_accent, border, radius_xl, font_small, space_*.
pub fn color_popover(ui: &mut Ui, rgb: &mut [u8; 3]) -> bool {
    color_popover_with_opacity(ui, rgb, None, false)
}

fn color_popover_with_opacity(ui: &mut Ui, rgb: &mut [u8; 3], mut opacity: Option<&mut f64>, mixed: bool) -> bool {
    let t = Tokens::get();
    ui.style_mut().drag_value_text_style = egui::TextStyle::Monospace;
    let id = ui.scope_id().with("color_hsv");
    let color = solidcraft_theme::srgb(rgb.map(|c| f32::from(c) / 255.0));
    // Retain hue for black/grey, and sub-byte precision while dragging.
    let (saved, hsv) = ui.ctx().data(|d| d.get_temp::<([u8; 3], HsvaGamma)>(id)).unwrap_or((*rgb, color.into()));
    let mut hsv = if saved == *rgb { hsv } else { color.into() };
    let before = hsv;
    let before_rgb = *rgb;
    let before_opacity = opacity.as_deref().copied();
    let hex_id = ui.scope_id().with("color_hex");
    let mut hex = ui.ctx().data(|d| d.get_temp::<HexEdit>(hex_id)).unwrap_or_else(|| HexEdit::new(*rgb, before_opacity));
    hex.sync(*rgb, before_opacity);
    let format_id = egui::Id::unique("color_hex_format");
    let mut hexadecimal = ui.ctx().data(|d| d.get_temp::<bool>(format_id)).unwrap_or(false);
    let mut linear = ui.global_style().visuals.numeric_color_space == egui::style::NumericColorSpace::Linear;
    let mut accepted_mixed = false;
    let mut picked_recent = false;
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = t.space_10;
        ui.horizontal(|ui| {
            let mut selected = if hexadecimal { 2 } else { usize::from(linear) };
            ui.allocate_ui(vec2(t.control_height * 4.0 + t.space_12, t.control_height), |ui| {
                super::segmented(
                    ui,
                    &mut selected,
                    &["U8", "F", solidcraft_ui_text::tr_by_id("color.hex")],
                    super::Segments { compact: true, primary: true, ..Default::default() },
                );
                let rect = ui.min_rect();
                for (index, (key, name)) in [("color.gamma", "U8"), ("color.linear", "F"), ("color.hex_help", "Hex")].iter().enumerate() {
                    let rect =
                        egui::Rect::from_min_size(rect.min + vec2(index as f32 * rect.width() / 3.0, 0.0), vec2(rect.width() / 3.0, rect.height()));
                    ui.interact(rect, ui.scope_id().with(("format_tip", index)), Sense::hover())
                        .backing_on_hover_text(solidcraft_ui_text::tr_by_id(key));
                    solidcraft_ui_registry::publish_handle(&format!("color:format:{name}"), rect.center());
                }
            });
            hexadecimal = selected == 2;
            if !hexadecimal && (selected == 1) != linear {
                linear = selected == 1;
                ui.ctx().all_styles_mut(|s| {
                    s.visuals.numeric_color_space =
                        if linear { egui::style::NumericColorSpace::Linear } else { egui::style::NumericColorSpace::GammaByte }
                });
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(t.form_close_size, t.form_close_size), Sense::hover());
                let copy = super::icon_button_at(ui, rect, "copy", solidcraft_ui_text::tr_by_id("color.copy"));
                publish("color:copy", &copy);
                if copy.clicked() {
                    let [r, g, b] = *rgb;
                    let [lr, lg, lb, _] = egui::Rgba::from(color).to_array();
                    ui.ctx().copy_text(if hexadecimal {
                        hex.accepted.clone()
                    } else if linear {
                        format!("{lr:.03}, {lg:.03}, {lb:.03}")
                    } else {
                        format!("{r}, {g}, {b}")
                    });
                }
            });
        });
        let mut channels = if linear {
            let [r, g, b, _] = egui::Rgba::from(color).to_array();
            [r as f64, g as f64, b as f64]
        } else {
            rgb.map(f64::from)
        };
        let mut edited = false;
        if hexadecimal {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = t.space_3;
                ui.add(egui::Label::new(egui::RichText::new(solidcraft_ui_text::tr_by_id("color.hex")).size(t.font_small).color(t.form_dim)));
                let response = super::cell_editor(ui, hex_id.with("input"), &mut hex.draft, solidcraft_ui_text::tr_by_id("color.hex_hint"), false)
                    .backing_on_hover_text(solidcraft_ui_text::tr_by_id("color.hex_help"));
                publish("color:hex", &response);
                if response.changed()
                    && let Some((value, alpha)) = solidcraft_color::hex::parse(&hex.draft)
                    && (opacity.is_some() || alpha.is_none_or(|a| a == 255))
                {
                    accepted_mixed = mixed;
                    *rgb = value;
                    if let (Some(opacity), Some(alpha)) = (opacity.as_deref_mut(), alpha) {
                        *opacity = f64::from(alpha) / 255.0;
                    }
                    hex.alpha = alpha.is_some();
                    hex.set(*rgb, opacity.as_deref().copied());
                    if *rgb != before_rgb {
                        hsv = solidcraft_theme::srgb(rgb.map(|c| f32::from(c) / 255.0)).into();
                    }
                }
            });
        } else {
            let spin = Spin::channel(linear);
            ui.columns(3, |columns| {
                // Named like H, S and V: "R" alone doesn't say red in every language (#10201).
                for ((ui, channel), (name, tip)) in
                    columns.iter_mut().zip(channels.iter_mut()).zip([("R", "color.red"), ("G", "color.green"), ("B", "color.blue")])
                {
                    edited |= spin_channel(ui, name, Some(solidcraft_ui_text::tr_by_id(tip)), channel, spin);
                }
            });
        }
        if edited {
            let [r, g, b] = channels;
            *rgb = if linear {
                let color = Color32::from(egui::Rgba::from_rgb(r as f32, g as f32, b as f32));
                [color.r(), color.g(), color.b()]
            } else {
                channels.map(|v| v.round() as u8)
            };
            hsv = solidcraft_theme::srgb(rgb.map(|c| f32::from(c) / 255.0)).into();
        }
        // Only graphical edits convert HSV back to RGB. Typed byte values stay exact.
        let mut graphical_edit = false;
        // The same gamma HSV the square shows, scaled for the active number format.
        let hsv_spins = Spin::hsv(hexadecimal, linear);
        let mut hsv_fields = [hsv.h, hsv.s, hsv.v].iter().zip(hsv_spins).map(|(v, (_, _, spin))| f64::from(*v) * spin.max).collect::<Vec<_>>();
        let mut hsv_edited = false;
        ui.columns(3, |columns| {
            for ((ui, value), (name, tip, spin)) in columns.iter_mut().zip(hsv_fields.iter_mut()).zip(hsv_spins) {
                hsv_edited |= spin_channel(ui, name, Some(solidcraft_ui_text::tr_by_id(tip)), value, spin);
            }
        });
        if hsv_edited {
            let unit = |at: usize| {
                let (value, max) = (hsv_fields.get(at).copied().unwrap_or(0.0), hsv_spins.get(at).map_or(1.0, |h| h.2.max));
                if value.is_finite() { (value / max).clamp(0.0, 1.0) as f32 } else { 0.0 }
            };
            (hsv.h, hsv.s, hsv.v) = (unit(0), unit(1), unit(2));
            graphical_edit = true;
        }
        let width = dimension(ui.available_width());
        graphical_edit |= color_gradients(ui, &mut hsv, width, t.control_height * 5.0 + t.space_4);
        if graphical_edit {
            let c = Color32::from(hsv);
            *rgb = [c.r(), c.g(), c.b()];
            hex.set(*rgb, opacity.as_deref().copied());
        }
        let (strip, response) = ui.allocate_exact_size(vec2(width, t.form_close_size), Sense::hover());
        ui.painter().rect(
            strip,
            t.control_radius,
            solidcraft_theme::srgb(rgb.map(|c| f32::from(c) / 255.0)),
            t.control_border_stroke(t.control_border),
            egui::StrokeKind::Inside,
        );
        publish("color:current", &response);
        response.backing_on_hover_text(solidcraft_ui_text::tr_by_id("color.selected"));
        if let Some(picked) = recent_row(ui, width) {
            *rgb = picked;
            picked_recent = true;
            accepted_mixed = mixed;
            hsv = solidcraft_theme::srgb(rgb.map(|c| f32::from(c) / 255.0)).into();
            hex.set(*rgb, opacity.as_deref().copied());
        }
    });
    // A colour joins the recent list once an edit is finished: a drag or a held step button is
    // released, a typed value is entered. Every picker shares the list (`super::recent_colors`).
    // While the popover stays open, fine-tuning replaces the colour it added rather than filling
    // the list with each step; a colour taken from the list starts a new entry.
    let session_id = id.with("recent_session");
    let pass = ui.ctx().cumulative_pass_nr();
    let mut session = ui.ctx().data(|d| d.get_temp::<RecentSession>(session_id)).unwrap_or_default();
    if session.pass.saturating_add(1) < pass {
        session = RecentSession::default();
    }
    session.pass = pass;
    session.pending |= *rgb != before_rgb;
    if session.pending && !ui.input(|i| i.pointer.any_down()) {
        let replacing = if picked_recent { None } else { session.entry };
        remember_color(ui.ctx(), *rgb, replacing);
        session.entry = if picked_recent { None } else { Some(*rgb) };
        session.pending = false;
    }
    ui.ctx().data_mut(|d| d.insert_temp(session_id, session));
    hex.sync(*rgb, opacity.as_deref().copied());
    ui.ctx().data_mut(|d| d.insert_temp(id, (*rgb, hsv)));
    ui.ctx().data_mut(|d| {
        d.insert_temp(hex_id, hex);
        d.insert_temp(format_id, hexadecimal);
    });
    solidcraft_ui_registry::publish_rect("color:popover", ui.min_rect());
    *rgb != before_rgb || opacity.as_deref().copied() != before_opacity || hsv != before || accepted_mixed
}

/// Text drafts are independent of model values. Copy retains the last accepted representation,
/// even while an incomplete/invalid draft is visible. Never round-trip opacity through its byte.
#[derive(Clone)]
struct HexEdit {
    draft: String,
    accepted: String,
    rgb: [u8; 3],
    opacity: Option<f64>,
    alpha: bool,
}

impl HexEdit {
    fn new(rgb: [u8; 3], opacity: Option<f64>) -> Self {
        let mut edit = Self { draft: String::new(), accepted: String::new(), rgb, opacity, alpha: opacity.is_some_and(|a| a != 1.0) };
        edit.set(rgb, opacity);
        edit
    }

    fn set(&mut self, rgb: [u8; 3], opacity: Option<f64>) {
        self.accepted = if self.alpha {
            let a = (opacity.unwrap_or(1.0).clamp(0.0, 1.0) * 255.0).round() as u8;
            solidcraft_color::hex::format_alpha(rgb, a)
        } else {
            solidcraft_color::hex::format(rgb)
        };
        self.draft.clone_from(&self.accepted);
        self.rgb = rgb;
        self.opacity = opacity;
    }

    fn sync(&mut self, rgb: [u8; 3], opacity: Option<f64>) {
        if self.rgb != rgb || self.opacity != opacity {
            // An external opacity edit must be visible, including after six-digit input.
            if opacity.is_some() && self.opacity != opacity {
                self.alpha = true;
            }
            self.set(rgb, opacity);
        }
    }
}

/// How a channel number edits: its range `0..=max`, the step of its step buttons, the drag
/// speed and the decimals shown.
#[derive(Clone, Copy)]
struct Spin {
    max: f64,
    step: f64,
    speed: f64,
    decimals: usize,
}

impl Spin {
    const BYTE: Self = Self { max: 255.0, step: 1.0, speed: 0.5, decimals: 0 };
    const UNIT: Self = Self { max: 1.0, step: 0.01, speed: 0.003, decimals: 3 };
    const PERCENT: Self = Self { max: 100.0, step: 1.0, speed: 0.5, decimals: 0 };
    const DEGREES: Self = Self { max: 360.0, step: 1.0, speed: 0.5, decimals: 0 };

    /// R, G and B: bytes in U8, 0 to 1 in F.
    fn channel(linear: bool) -> Self {
        if linear { Self::UNIT } else { Self::BYTE }
    }

    /// H, S and V with their tooltip keys. H is in degrees in every format. S and V follow R, G
    /// and B; Hex shows no R, G and B numbers, so there S and V are in percent (#10201).
    fn hsv(hexadecimal: bool, linear: bool) -> [(&'static str, &'static str, Self); 3] {
        let sv = if hexadecimal { Self::PERCENT } else { Self::channel(linear) };
        [("H", "color.hue", Self::DEGREES), ("S", "color.saturation", sv), ("V", "color.value", sv)]
    }
}

/// One channel of the popover: its name above a drag field (drag, or click and type) and a pair
/// of step buttons for fine adjustment. Returns whether the value changed.
/// Tokens: space_2/3/14, control_height, font_small, form_dim.
fn spin_channel(ui: &mut Ui, name: &str, tip: Option<&str>, value: &mut f64, spin: Spin) -> bool {
    let t = Tokens::get();
    let Spin { max, step, speed, decimals } = spin;
    let mut changed = false;
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = t.space_3;
        let label = ui.add(egui::Label::new(egui::RichText::new(name).size(t.font_small).color(t.form_dim)));
        if let Some(tip) = tip {
            label.backing_on_hover_text(tip);
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = t.space_2;
            let width = dimension(ui.available_width() - t.space_14 - t.space_2);
            let response = ui.add_sized(vec2(width, t.control_height), |ui: &mut Ui| {
                let step_changed = super::step_f64(ui, value, Some(0.0..=max), step);
                let drag = egui::DragValue::new(&mut *value).range(0.0..=max).speed(speed);
                let mut resp = super::add_number(ui, drag, move |v, _| format!("{v:.decimals$}"), super::parse_number);
                if step_changed {
                    resp.mark_changed();
                }
                resp
            });
            response.widget_info(|| {
                let mut info = egui::WidgetInfo::drag_value(ui.is_enabled(), *value);
                info.label = Some(tip.unwrap_or(name).into());
                info
            });
            publish(&format!("color:channel:{name}"), &response);
            let response = match tip {
                Some(tip) => response.backing_on_hover_text(tip),
                None => response,
            };
            changed |= response.changed();
            let steps = spin_buttons(ui, name, t.control_height);
            if steps != 0 {
                let current = if value.is_finite() { *value } else { 0.0 };
                *value = (current + f64::from(steps) * step).clamp(0.0, max);
                changed = true;
            }
        });
    });
    changed
}

/// Seconds a step button is held before it repeats, then between repeats.
const REPEAT_DELAY: f64 = 0.4;
const REPEAT_EVERY: f64 = 0.05;

/// Step buttons stacked beside a number: a press steps once, holding repeats. Returns this
/// frame's steps (+ up, − down). Tokens: space_14, control_radius, hover, form_ink, form_dim.
fn spin_buttons(ui: &mut Ui, key: &str, height: f32) -> i32 {
    let t = Tokens::get();
    let (rect, _) = ui.allocate_exact_size(vec2(t.space_14, height), Sense::hover());
    let (top, bottom) = rect.split_top_bottom_at_fraction(0.5);
    let mut steps = 0;
    for (direction, half, label, end) in [(1, top, "color.step_up", "up"), (-1, bottom, "color.step_down", "down")] {
        let id = ui.scope_id().with(("color_spin", key, end));
        // Sensing drags too keeps a long press down on the button: a press that senses clicks
        // only stops counting once it outlasts egui's longest click (0.8 s), and the repeat with
        // it, after 8 steps (#10201).
        let response = ui.interact(half, id, Sense::click_and_drag());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), solidcraft_ui_text::tr_by_id(label)));
        publish(&format!("color:spin:{key}:{end}"), &response);
        let held = response.is_pointer_button_down_on();
        if response.hovered() || held {
            ui.painter().rect_filled(half, t.control_radius, t.hover);
        }
        let ink = if response.hovered() || held { t.form_ink } else { t.form_dim };
        let side = half.height().min(half.width());
        let icon = egui::Rect::from_center_size(half.center(), vec2(side, side));
        if direction > 0 {
            crate::icons::paint_ink_flipped(ui.painter(), icon, "chevron", ink);
        } else {
            crate::icons::paint_ink(ui.painter(), icon, "chevron", ink);
        }
        let repeat = id.with("repeat");
        if held {
            let now = ui.input(|i| i.time);
            let next = ui.ctx().data(|d| d.get_temp::<f64>(repeat));
            let due = match next {
                None => Some(now + REPEAT_DELAY),
                Some(next) if now >= next => Some(now + REPEAT_EVERY),
                Some(_) => None,
            };
            if let Some(due) = due {
                steps += direction;
                ui.ctx().data_mut(|d| d.insert_temp(repeat, due));
            }
            ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(REPEAT_EVERY));
        } else {
            ui.ctx().data_mut(|d| d.remove::<f64>(repeat));
        }
        response.backing_on_hover_text(solidcraft_ui_text::tr_by_id(label));
    }
    steps
}

/// One popover's part in the recent list while it stays open (drawn on consecutive passes).
#[derive(Clone, Copy, Default)]
struct RecentSession {
    /// The pass the popover was last drawn on; a gap means it was closed and opened again.
    pass: u64,
    /// The colour changed and the edit is not finished yet (a button is still down).
    pending: bool,
    /// The colour this opening added, replaced by the next finished edit.
    entry: Option<[u8; 3]>,
}

/// The recent colours as a row of samples (empty slots outlined); returns the one clicked.
/// Tokens: space_3/4/8, font_small, form_dim, control_radius/border, border, form_ink.
fn recent_row(ui: &mut Ui, width: f32) -> Option<[u8; 3]> {
    let t = Tokens::get();
    let colors = recent_colors(ui.ctx());
    let mut picked = None;
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = t.space_3;
        ui.add(egui::Label::new(egui::RichText::new(solidcraft_ui_text::tr_by_id("color.recent")).size(t.font_small).color(t.form_dim)));
        let gap = t.space_4;
        let slots = MAX_RECENT_COLORS as f32;
        let side = ((width - gap * (slots - 1.0)) / slots).max(t.space_8);
        let (row, response) = ui.allocate_exact_size(vec2(width, side), Sense::hover());
        publish("color:recent", &response);
        if colors.is_empty() {
            response.backing_on_hover_text(solidcraft_ui_text::tr_by_id("color.recent_help"));
        }
        for slot in 0..MAX_RECENT_COLORS {
            let rect = egui::Rect::from_min_size(row.min + vec2(slot as f32 * (side + gap), 0.0), vec2(side, side));
            let Some(&[r, g, b]) = colors.get(slot) else {
                ui.painter().rect_stroke(rect, t.control_radius, t.control_border_stroke(t.border), egui::StrokeKind::Inside);
                continue;
            };
            let response = ui.interact(rect, ui.scope_id().with(("color_recent", slot)), Sense::click());
            let stroke = if response.hovered() { t.control_border_stroke(t.form_ink) } else { t.control_border_stroke(t.control_border) };
            ui.painter().rect(
                rect,
                t.control_radius,
                solidcraft_theme::srgb([r, g, b].map(|c| f32::from(c) / 255.0)),
                stroke,
                egui::StrokeKind::Inside,
            );
            let hex = solidcraft_color::hex::format([r, g, b]);
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &hex));
            publish(&format!("color:recent:{slot}"), &response);
            let response = response.on_hover_cursor(egui::CursorIcon::PointingHand).backing_on_hover_text(&hex);
            if response.clicked() {
                picked = Some([r, g, b]);
            }
        }
    });
    picked
}

fn color_gradients(ui: &mut Ui, hsv: &mut HsvaGamma, width: f32, height: f32) -> bool {
    let t = Tokens::get();
    let mut graphical_edit = false;
    let (square, response) = ui.allocate_exact_size(vec2(width, height), Sense::click_and_drag());
    if (response.clicked() || response.dragged())
        && let Some(pos) = response.interact_pointer_pos()
    {
        hsv.s = ((pos.x - square.left()) / square.width()).clamp(0.0, 1.0);
        hsv.v = (1.0 - (pos.y - square.top()) / square.height()).clamp(0.0, 1.0);
        graphical_edit = true;
    }
    gradient(ui, square, |x, y| Color32::from(HsvaGamma { h: hsv.h, s: x, v: 1.0 - y, a: 1.0 }));
    marker(ui, pos2(square.left() + hsv.s * square.width(), square.bottom() - hsv.v * square.height()), t.space_6);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Unknown, ui.is_enabled(), solidcraft_ui_text::tr_by_id("color.saturation_value")));
    publish("color:sv", &response);
    response.backing_on_hover_text(solidcraft_ui_text::tr_by_id("color.saturation_value"));
    graphical_edit |= gradient_strip(
        ui,
        width,
        &mut hsv.h,
        |x| Color32::from(HsvaGamma { h: x, s: 1.0, v: 1.0, a: 1.0 }),
        solidcraft_ui_text::tr_by_id("color.hue"),
        "color:hue",
    );
    graphical_edit
}

/// A draggable gradient strip with a marker: `value` is 0..=1 along it and `color` the colour at each position.
/// The general colour picker's hue strip and the accent popover's strips are this one.
pub(crate) fn gradient_strip(ui: &mut Ui, width: f32, value: &mut f32, color: impl Fn(f32) -> Color32, name: &str, key: &str) -> bool {
    let t = Tokens::get();
    let (rect, response) = ui.allocate_exact_size(vec2(width, t.space_14), Sense::click_and_drag());
    let mut edited = false;
    if (response.clicked() || response.dragged())
        && let Some(pos) = response.interact_pointer_pos()
    {
        *value = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
        edited = true;
    }
    gradient(ui, rect, |x, _| color(x));
    marker(ui, pos2(rect.left() + *value * rect.width(), rect.center().y), t.space_8);
    response.widget_info(|| egui::WidgetInfo::slider(ui.is_enabled(), f64::from(*value), name));
    publish(key, &response);
    response.backing_on_hover_text(name);
    edited
}

fn marker(ui: &Ui, at: egui::Pos2, radius: f32) {
    let t = Tokens::get();
    ui.painter().circle_stroke(at, radius, egui::Stroke::new(t.space_3, t.border));
    ui.painter().circle_stroke(at, radius, egui::Stroke::new(1.0, t.on_accent));
}

fn gradient(ui: &Ui, rect: egui::Rect, color: impl Fn(f32, f32) -> Color32) {
    let mut mesh = egui::Mesh::default();
    // Bounded tessellation gives perceptually even HSV gamma gradients.
    const STEPS: u32 = 32;
    let radius = f32::from(Tokens::get().control_radius).min(rect.width() / 2.0).min(rect.height() / 2.0);
    let mut rows: Vec<f32> = (0..=STEPS).map(|y| rect.height() * y as f32 / STEPS as f32).collect();
    // Extra samples follow each corner arc even on the tall SV square. Each row spans only
    // the rounded silhouette; colours use actual coordinates, preserving the HSV mapping.
    for step in 0..=8 {
        let y = radius * (1.0 - (step as f32 * std::f32::consts::FRAC_PI_2 / 8.0).cos());
        rows.extend([y, rect.height() - y]);
    }
    rows.sort_by(f32::total_cmp);
    rows.dedup();
    for (row, y) in rows.iter().copied().enumerate() {
        let dy = (radius - y.min(rect.height() - y)).max(0.0);
        let inset = radius - (radius * radius - dy * dy).max(0.0).sqrt();
        for x in 0..=STEPS {
            let px = inset + (rect.width() - 2.0 * inset) * x as f32 / STEPS as f32;
            mesh.colored_vertex(rect.min + vec2(px, y), color(px / rect.width(), y / rect.height()));
            if row > 0 && x < STEPS {
                let i = (row as u32 - 1) * (STEPS + 1) + x;
                mesh.add_triangle(i, i + 1, i + STEPS + 1);
                mesh.add_triangle(i + 1, i + STEPS + 2, i + STEPS + 1);
            }
        }
    }
    ui.painter().add(egui::Shape::mesh(mesh));
    ui.painter().rect_stroke(
        rect,
        Tokens::get().control_radius,
        Tokens::get().control_border_stroke(Tokens::get().control_border),
        egui::StrokeKind::Inside,
    );
}

#[cfg(test)]
#[path = "color_tests.rs"]
mod tests;
