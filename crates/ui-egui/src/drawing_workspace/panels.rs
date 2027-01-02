use std::sync::LazyLock;

use serde_json::{Value, json};
use solidcraft_engine::doc::display_units::{AlternatePlacement, AlternateUnit};
use solidcraft_engine::doc::drawing::auto_marks::AutoKinds;
use solidcraft_engine::doc::drawing::view::{MAX_VIEW_NAME_BYTES, SetBy, ViewKind};
use solidcraft_engine::doc::drawing::{
    Drawing, MAX_DPI, MAX_NAME_BYTES, MIN_DPI, Sheet,
    cutting_line::SectionKind,
    dimension::{Annotated, DimensionKind, DimensionRole, DimensionTolerance, SecondUnit, TextDirection},
    gost,
    length_format::{DEFAULT_DENOMINATOR, DENOMINATORS, LengthFormat},
    measure::{LinearDirection, Reading},
    template,
};
use solidcraft_engine::doc::drawing_view::{Exploded, Shows, TangentEdges, ViewDirection};
use solidcraft_engine::drawing_view::not_cut_yet_kind;

use super::view_bodies::{self, Bodies, ReadFrom, Row};
use solidcraft_engine::doc::ids;
use solidcraft_engine::geom::{
    drawing_sheet::{DrawingBorderProfile, Orientation, PaperSize, Sheet as Paper, SheetSize},
    drawing_view::{NamedView, Scale},
    paper::annotate::EndStyle,
    title_block::TitleBlock,
};
use solidcraft_engine::render::VisualStyle;
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::drawing_sheet_page::{active_sheet, select_sheet};
use crate::ui_kit::{self, BackingTooltipExt as _, Button, parse_number};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tool {
    Base,
    Projected,
    Edit(Option<u64>),
    Dimension(Option<u64>),
    Note(Option<u64>),
    /// A feature control frame: the tool, or the editor of a placed one.
    Gdt(Option<u64>),
    /// A datum feature: the tool, or the editor of a placed one.
    Datum(Option<u64>),
    PartsList(Option<u64>),
    Balloon(Option<u64>),
    RevisionTag(Option<u64>),
    /// The card of a placed symbol.
    PlacedSymbol(u64),
    CentreMark,
    CentreLine,
    Image,
    Export,
    /// The Detail View tool, or the card of a placed detail view.
    Detail(Option<u64>),
    Section,
    Break,
}

impl Tool {
    /// Drawn as its own tool card ([`crate::drawing_tool_panel`]), not in the drawing's docked panel. Each
    /// tool moved to a card is listed here.
    pub(super) fn carded(self, app: &SolveApp) -> bool {
        if self == Self::Dimension(None) {
            return app.preferences.drawing_dimension_card;
        }
        matches!(
            self,
            Self::PartsList(_)
                | Self::Detail(_)
                | Self::Balloon(_)
                | Self::RevisionTag(_)
                | Self::PlacedSymbol(_)
                | Self::CentreMark
                | Self::CentreLine
                | Self::Image
        )
    }

    /// The placed object whose options these are, if they are one's.
    pub(super) fn object(self) -> Option<u64> {
        match self {
            Self::Base | Self::Projected | Self::CentreMark | Self::CentreLine | Self::Image | Self::Export | Self::Section | Self::Break => None,
            Self::Edit(object)
            | Self::Dimension(object)
            | Self::Note(object)
            | Self::Gdt(object)
            | Self::Datum(object)
            | Self::PartsList(object)
            | Self::Balloon(object)
            | Self::RevisionTag(object)
            | Self::Detail(object) => object,
            Self::PlacedSymbol(object) => Some(object),
        }
    }

    pub(super) fn for_command(id: &str) -> Option<Self> {
        match id {
            // Pictorial View is Base View's placement, looking isometric (#18995).
            "drawing.view.base" | "drawing.view.base.planned" | "drawing.view.pictorial" => Some(Self::Base),
            "drawing.view.projected" | "drawing.view.projected.planned" => Some(Self::Projected),
            "drawing.view.edit" => Some(Self::Edit(None)),
            "drawing.dimension" => Some(Self::Dimension(None)),
            "drawing.note" => Some(Self::Note(None)),
            "drawing.gdt" => Some(Self::Gdt(None)),
            "drawing.datum" => Some(Self::Datum(None)),
            "drawing.parts_list" => Some(Self::PartsList(None)),
            "drawing.balloon" => Some(Self::Balloon(None)),
            "drawing.revision.tag.add.planned" => Some(Self::RevisionTag(None)),
            "drawing.centre_mark" => Some(Self::CentreMark),
            "drawing.centre_line" => Some(Self::CentreLine),
            "drawing.image" => Some(Self::Image),
            "drawing.export" => Some(Self::Export),
            "drawing.view.detail" | "drawing.view.detail.planned" => Some(Self::Detail(None)),
            "drawing.view.section" | "drawing.view.section.planned" => Some(Self::Section),
            "drawing.view.break" => Some(Self::Break),
            _ => None,
        }
    }

    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Base => tr!("ui.drawing_panel.base"),
            Self::Projected => tr!("ui.drawing_panel.projected"),
            Self::Edit(_) => tr!("ui.drawing_panel.edit"),
            Self::Dimension(_) => tr!("ui.drawing_panel.dimension"),
            Self::Note(_) => tr!("ui.drawing_panel.note"),
            Self::Gdt(_) => tr!("ui.drawing_gdt.frame_title"),
            Self::Datum(_) => tr!("ui.drawing_gdt.datum_title"),
            Self::PartsList(_) => tr!("ui.drawing_panel.parts_list"),
            Self::Balloon(_) => tr!("ui.drawing_panel.balloon"),
            Self::RevisionTag(_) => tr!("ui.drawing_panel.revision_tag"),
            Self::PlacedSymbol(_) => tr!("ui.drawing_panel.placed_symbol"),
            Self::CentreMark => tr!("ui.drawing_panel.center_mark"),
            Self::CentreLine => tr!("ui.drawing_panel.center_line"),
            Self::Image => tr!("ui.drawing_panel.image"),
            Self::Export => tr!("ui.drawing_export.title"),
            Self::Detail(None) => tr!("ui.drawing_detail.title"),
            Self::Detail(Some(_)) => tr!("ui.drawing_detail.edit_title"),
            Self::Section => tr!("ui.drawing_section.title"),
            Self::Break => tr!("cmd.drawing.view.break"),
        }
    }
}

fn tr(id: &'static str) -> &'static str {
    solidcraft_ui_text::tr_by_id(id)
}

fn text(ui: &mut egui::Ui, label: &str, value: &str) {
    ui_kit::text_row(ui, label, &mut value.to_owned(), "");
}

fn choice(ui: &mut egui::Ui, label: &str, mut selected: usize, options: &[&str]) {
    ui_kit::choice_row(ui, label, label, &mut selected, options);
}

fn segments(ui: &mut egui::Ui, label: &str, mut selected: usize, options: &[&str]) {
    ui_kit::row(ui, label, |ui| {
        ui_kit::segmented(ui, &mut selected, options, ui_kit::Segments::default());
    });
}

pub(super) fn pending(ui: &mut egui::Ui, label: &str) {
    ui_kit::button(ui, label, ui_kit::Button::Enabled(false)).backing_on_disabled_hover_text(tr!("ui.drawing_panel.planned"));
}

fn caption(ui: &mut egui::Ui, id: &'static str) {
    ui_kit::text(ui, tr(id), ui_kit::Text::Note(id));
}

pub(super) fn finish_placement(ui: &mut egui::Ui) -> bool {
    ui.separator();
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui_kit::button(ui, tr!("ui.drawing_panel.finish"), Button::Normal).clicked()
        })
        .inner
    })
    .inner
}

pub(super) fn footer(ui: &mut egui::Ui, tool: Tool) -> bool {
    let mut close = false;
    ui.separator();
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if matches!(tool, Tool::Base | Tool::Projected) {
                pending(ui, tr!("ui.drawing_panel.finish"));
            } else {
                pending(ui, tr!("ui.heading_ok"));
                pending(ui, tr!("ui.apply"));
                close = ui_kit::button(ui, tr!("ui.cancel"), Button::Normal).clicked();
            }
        });
    });
    close
}

/// The tool's panel. A control that already works returns its command, which the caller runs
/// (the panel only reads the app).
pub(super) fn tool_body(app: &SolveApp, ui: &mut egui::Ui, tool: Tool) {
    let drawing = app.session.drawing("drawing.inspect").ok().map(|drawing| drawing.as_ref());
    let sheet = active_sheet(app);
    caption(ui, "ui.drawing_panel.planned");
    ui.add_space(Tokens::get().space_8);
    match tool {
        Tool::Base | Tool::Projected => base_view(ui, &app.session.doc.name, tool == Tool::Projected),
        Tool::Edit(_) => {}
        Tool::Dimension(selected) => dimension(ui, drawing, sheet, selected),
        Tool::Note(_)
        | Tool::Gdt(_)
        | Tool::Datum(_)
        | Tool::Balloon(_)
        | Tool::RevisionTag(_)
        | Tool::PlacedSymbol(_)
        | Tool::CentreMark
        | Tool::CentreLine
        | Tool::Image
        | Tool::PartsList(_)
        | Tool::Export
        | Tool::Detail(_)
        | Tool::Section
        | Tool::Break => {}
    }
}

fn base_view(ui: &mut egui::Ui, source: &str, projected: bool) {
    ui_kit::section_heading(ui, tr!("ui.drawing_panel.orientation"));
    ui.add_enabled_ui(false, |ui| {
        if projected {
            choice(ui, tr!("ui.drawing_panel.parent"), 0, &[tr!("ui.drawing_panel.none")]);
            choice(ui, tr!("ui.drawing_panel.direction"), 0, &[tr!("ui.right"), tr!("ui.top"), tr!("ui.drawing_panel.left"), tr!("ui.bottom")]);
        } else {
            caption(ui, "ui.drawing_panel.face_pick");
            ui.horizontal_wrapped(|ui| {
                for (index, &(_, _, label)) in super::placement::PRINCIPAL_ORIENTATIONS.iter().enumerate() {
                    ui_kit::button(ui, tr(label), if index == 0 { Button::SmallSelected } else { Button::Small });
                }
            });
            ui.horizontal_wrapped(|ui| {
                for &(_, _, label) in &super::placement::ISOMETRIC_ORIENTATIONS {
                    ui_kit::button(ui, tr(label), Button::Small);
                }
            });
            choice(ui, tr!("ui.drawing_panel.saved_view"), 0, &[tr!("ui.drawing_panel.none")]);
        }
        ui_kit::section_heading(ui, tr!("ui.drawing_panel.view"));
        choice(ui, tr!("ui.drawing_panel.model"), 0, &[source]);
        scale(ui, None);
        visual_style(ui, tr!("ui.drawing_panel.visual_style"), VisualStyle::VisibleHidden);
    });
    if !projected {
        pending(ui, tr!("ui.drawing_panel.standard_views"));
    }
}

fn scale(ui: &mut egui::Ui, scale: Option<String>) {
    let auto = tr!("ui.drawing_panel.auto_fit");
    let presets = [auto, "1:4", "1:2", "1:1", "2:1", "4:1"];
    let shown = scale.as_deref().unwrap_or(auto);
    if let Some(index) = presets.iter().position(|preset| *preset == shown) {
        choice(ui, tr!("ui.scale"), index, &presets);
    } else {
        choice(ui, tr!("ui.scale"), 0, &[shown]);
    }
}

fn visual_style_labels() -> [&'static str; VisualStyle::ALL.len()] {
    VisualStyle::ALL.map(|style| match style {
        VisualStyle::Visible => tr!("ui.drawing_panel.visible"),
        VisualStyle::VisibleHidden => tr!("ui.drawing_panel.hidden"),
        VisualStyle::Shaded => tr!("ui.drawing_panel.shaded"),
        VisualStyle::ShadedVisible => tr!("ui.drawing_panel.shaded_visible"),
        VisualStyle::ShadedVisibleHidden => tr!("ui.drawing_panel.shaded_hidden"),
        VisualStyle::UnlitVisible => tr!("ui.drawing_panel.unlit_visible"),
    })
}

fn visual_style(ui: &mut egui::Ui, label: &str, style: VisualStyle) {
    let selected = VisualStyle::ALL.iter().position(|candidate| *candidate == style).unwrap_or_default();
    choice(ui, label, selected, &visual_style_labels());
}

/// A view's scale as Edit View reads it: what it draws at, whether that is its own, and the scale of
/// its sheet a base or flat pattern view follows when it has none of its own.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ViewScale {
    drawn: Scale,
    own: bool,
    sheet: Option<Scale>,
}

impl ViewScale {
    /// What the Scale field shows: nothing, with the sheet's scale greyed out, while the view follows it.
    fn text(self) -> String {
        if self.sheet.is_some() && !self.own { String::new() } else { self.drawn.to_string() }
    }

    /// The field's text as `drawing.view.edit` takes it: none when it can't be read, `Some(None)` when
    /// it changes nothing, and null to follow the sheet.
    fn change(self, text: &str) -> Option<Option<Value>> {
        let follows = self.sheet.is_some() && !self.own;
        if text.trim().is_empty() && self.sheet.is_some() {
            return Some((!follows).then_some(Value::Null));
        }
        let typed = typed_scale(text)?;
        Some((follows || typed != self.drawn).then(|| json!(typed)))
    }
}

pub(super) struct ViewEdit {
    view: u64,
    /// Chosen named orientation for a base view (`None` for non-base views or an unreplaced custom direction).
    orientation: Option<NamedView>,
    /// In-plane rotation angle in degrees for a base view's orientation.
    angle: String,
    scale: String,
    style: VisualStyle,
    /// Whether it draws tangent edges, as the Tangent edges tick shows it (#26524).
    tangent: TangentEdges,
    /// Whether it draws modeled threads as thread symbols (#30710).
    thread_symbols: bool,
    /// Whether it leaves out the lines of the bodies whose edge lines the design hides (#37057).
    follow_edge_lines: bool,
    hatch_thin_faces: Option<bool>,
    /// The state of its assembly it sets itself; none: its parent's.
    exploded: Option<Exploded>,
    /// The scale, style, tangent edges (and whether threads are symbols and hidden edge lines are followed), assembly state,
    /// base orientation, name, thin-face hatching, centre marks and flat's body the fields were read
    /// from. When an Apply, an undo or another command changes them, the
    /// fields are read again, so OK never writes back a value the view no longer has.
    read: (
        ViewScale,
        VisualStyle,
        (TangentEdges, bool, bool),
        Option<Exploded>,
        Option<ViewDirection>,
        String,
        Option<bool>,
        Option<MarksRead>,
        Option<String>,
    ),
    /// What the person named the view, as the Name field shows it; empty: the name the app gives it.
    name: String,
    /// The sheet metal body whose flat it shows, as chosen in the Body list; none for any other view.
    flat_body: Option<String>,
    /// Its automatic centre marks as their fields show them (#32487); none on a view whose marks
    /// can't be read (another design or configuration, a flat pattern, a broken view).
    marks: Option<MarksEdit>,
    /// The components and bodies the view's source places, each ticked when the view draws it
    /// (#22107). Read once as the panel opens, and again when what it was read from changes.
    bodies: Option<Bodies>,
    /// The view's lists are its parent's, not its own.
    inherited: bool,
    /// What the view draws, as Shows offers it: all bodies, as shown in the design, or the bodies
    /// chosen in the list ([`ShowsChoice`]).
    shows: ShowsChoice,
    /// What the list was read from: the model's revision and the view's source, `hide`,
    /// `hide_bodies` and `shows`. Hide in This View, Undo or a model change under the open panel
    /// reads it again.
    read_from: Option<ReadFrom>,
}

/// Edit View's Shows (#22107). As shown in the design is `shows: "design"`; All bodies and Chosen
/// are both `shows: "all"`, Chosen with the view's own list of what it leaves out. The list also
/// applies as shown in the design, on top of what the Browser hides.
#[derive(Clone, Copy, Debug, PartialEq)]
enum ShowsChoice {
    All,
    Design,
    Chosen,
}

impl ShowsChoice {
    const ALL: [ShowsChoice; 3] = [ShowsChoice::All, ShowsChoice::Design, ShowsChoice::Chosen];

    /// What a view's settings show: following the design, or else Chosen when its lists leave
    /// something out.
    fn of(shows: Shows, list: Option<&Bodies>) -> ShowsChoice {
        match shows {
            Shows::Design => ShowsChoice::Design,
            Shows::All if list.is_some_and(Bodies::leaves_out) => ShowsChoice::Chosen,
            Shows::All => ShowsChoice::All,
        }
    }

    fn shows(self) -> Shows {
        if self == ShowsChoice::Design { Shows::Design } else { Shows::All }
    }
}

/// The list for view `view`: the bodies `drawing.view.inspect` says its design places, those its
/// source keeps, ticked as its `hide` and `hide_bodies` leave them. A component is named as the
/// Browser names its occurrence.
fn read_bodies(app: &mut SolveApp, view: u64, from: &ReadFrom) -> Option<Bodies> {
    let listed = view_bodies::listed(app, view, from.source.as_deref())?;
    Some(view_bodies::bodies(app, &listed, from.hide.as_deref().unwrap_or_default(), from.hide_bodies.as_deref().unwrap_or_default()))
}

/// Edit View's "Bodies in this view": a tick for each component and body of the view's source,
/// indented under its component. A long list scrolls in about eight rows, so Apply and OK stay in
/// a small window; only the rows in sight are laid out.
fn bodies_list(ui: &mut egui::Ui, view: u64, list: &mut Bodies, inherited: bool, design: bool) {
    let t = Tokens::get();
    if inherited {
        caption(ui, "ui.drawing_panel.from_parent");
    }
    let hint = if design { "ui.drawing_panel.bodies_in_view_hint_design" } else { "ui.drawing_panel.bodies_in_view_hint" };
    ui_kit::text(ui, tr(hint), ui_kit::Text::Hint(hint));
    let height = t.control_height;
    let rows = list.rows.clone();
    egui::ScrollArea::vertical().id_salt(("drawing:edit:bodies", view)).max_height(height * 8.0).show_rows(ui, height, rows.len(), |ui, range| {
        for row in rows.get(range).unwrap_or_default() {
            ui.horizontal(|ui| {
                ui.set_height(height);
                match row {
                    Row::Component { path, label, depth } => {
                        ui.add_space(t.space_12 * *depth as f32);
                        let (all, any) = list.component(path);
                        let mut drawn = all;
                        if ui_kit::checkbox_indeterminate(ui, label, &mut drawn, any && !all).changed() {
                            list.set_component(path, drawn);
                        }
                    }
                    Row::Body { index, depth } => {
                        ui.add_space(t.space_12 * *depth as f32);
                        if let Some(body) = list.bodies.get_mut(*index) {
                            ui_kit::checkbox(ui, &body.body, &mut body.drawn);
                        }
                    }
                }
            });
        }
    });
    for gone in &list.unmatched {
        let text = tr!("ui.drawing_panel.not_found", body = &gone.body);
        ui_kit::text(ui, &format!("⚠ {text}"), ui_kit::Text::Note("ui.drawing_panel.not_found"));
    }
}

/// The states of its assembly a view can draw, with their labels: its parent's (a view with a
/// parent only), assembled, then the design's exploded views by name. A view's choice the design no
/// longer has stays listed, as missing, so the panel shows what the view saves; picking another
/// replaces it.
fn exploded_choices(app: &SolveApp, has_parent: bool, current: Option<Exploded>) -> Vec<(Option<Exploded>, String)> {
    let mut choices = Vec::new();
    if has_parent {
        choices.push((None, tr!("ui.drawing_panel.same_as_parent").to_string()));
    }
    choices.push((Some(Exploded::Assembled), tr!("ui.drawing_panel.assembled").to_string()));
    choices.extend(app.session.doc.assembly.exploded.iter().map(|view| (Some(Exploded::View(view.id)), view.name.clone())));
    if !choices.iter().any(|(choice, _)| *choice == current) {
        choices.push((current, tr!("ui.drawing_panel.exploded_missing").to_string()));
    }
    choices
}

/// A view's automatic centre marks as Edit View reads them (#32487): whether they are on, whether
/// it sets kinds of its own, the kinds it draws, and those it would follow without its own.
type MarksRead = (bool, bool, AutoKinds, AutoKinds);

/// [`MarksRead`] of `view`; none when its marks can't be read: another design or configuration, a
/// flat pattern, a broken view.
fn marks_read(drawing: &Drawing, view: &solidcraft_engine::doc::drawing::view::View) -> Option<MarksRead> {
    use solidcraft_engine::drawing_view::{no_model_edges, unsupported_centre_view};
    let readable = view.breaks.is_none() && no_model_edges(drawing, view.id).is_none() && unsupported_centre_view(drawing, view.id).is_none();
    let followed = view.kind.parent().map_or(drawing.auto_centres().kinds, |parent| drawing.auto_kinds(parent));
    let own = view.centre_marks.as_ref().is_some_and(|rule| rule.kinds.is_some());
    readable.then(|| (view.centre_marks.is_some(), own, drawing.auto_kinds(view.id), followed))
}

/// Edit View's automatic centre mark fields (#32487).
#[derive(Clone, Debug, PartialEq)]
struct MarksEdit {
    on: bool,
    holes: bool,
    rounds: bool,
    axes: bool,
    bolt_circles: bool,
    patterns: bool,
    min_radius: String,
    /// Empty: no upper limit.
    max_radius: String,
    min_arc: String,
    /// The view sets kinds of its own, which the Follow button drops.
    own: bool,
    /// The Follow button was pressed: the view is to follow its parent's or the drawing's kinds.
    inherit: bool,
    /// The kinds it follows without its own, which the Follow button puts in the fields.
    followed: AutoKinds,
}

impl MarksEdit {
    fn of((on, own, kinds, followed): MarksRead) -> Self {
        let mut fields = Self {
            on,
            holes: false,
            rounds: false,
            axes: false,
            bolt_circles: false,
            patterns: false,
            min_radius: String::new(),
            max_radius: String::new(),
            min_arc: String::new(),
            own,
            inherit: false,
            followed,
        };
        fields.show(&kinds);
        fields
    }

    /// The fields set to `kinds`; no largest radius is an empty field.
    fn show(&mut self, kinds: &AutoKinds) {
        self.holes = kinds.holes;
        self.rounds = kinds.rounds;
        self.axes = kinds.axes;
        self.bolt_circles = kinds.bolt_circles;
        self.patterns = kinds.patterns;
        self.min_radius = kinds.min_radius_mm.to_string();
        self.max_radius = kinds.max_radius_mm.map(|max| max.to_string()).unwrap_or_default();
        self.min_arc = kinds.min_arc_deg.to_string();
    }

    /// The kinds the fields give; none while a number doesn't read or a limit is out of range.
    fn kinds(&self) -> Option<AutoKinds> {
        let max_radius_mm = match self.max_radius.trim() {
            "" => None,
            text => Some(mark_limit(text)?),
        };
        let kinds = AutoKinds {
            holes: self.holes,
            rounds: self.rounds,
            axes: self.axes,
            bolt_circles: self.bolt_circles,
            patterns: self.patterns,
            min_radius_mm: mark_limit(&self.min_radius)?,
            max_radius_mm,
            min_arc_deg: mark_limit(&self.min_arc)?,
        };
        kinds.check().ok().map(|()| kinds)
    }

    /// The `drawing.auto_center_mark.set` that makes view `view`'s marks what the fields say, from
    /// what they were (`was`); none when nothing changes. The kinds become the view's own only when
    /// they differ from what it drew.
    fn change(&self, view: u64, was: &MarksRead) -> Option<Value> {
        let (on, _, kinds, _) = *was;
        let view = ids::encode(view);
        if !self.on {
            return on.then(|| json!({"view": view, "enabled": false}));
        }
        let now = self.kinds()?;
        if self.inherit && now == self.followed {
            return Some(json!({"view": view, "enabled": true, "inherit": true}));
        }
        if now != kinds {
            let given = json!({
                "holes": now.holes,
                "rounds": now.rounds,
                "axes": now.axes,
                "bolt_circles": now.bolt_circles,
                "patterns": now.patterns,
                "min_radius_mm": now.min_radius_mm,
                "max_radius_mm": now.max_radius_mm.unwrap_or(0.0),
                "min_arc_deg": now.min_arc_deg,
            });
            return Some(json!({"view": view, "enabled": true, "kinds": given}));
        }
        (!on).then(|| json!({"view": view, "enabled": true}))
    }
}

/// Edit View's automatic centre mark rows (#32487): on or off, and while on, the kinds and limits,
/// and whether they are the view's own or followed. Whether the fields read.
fn marks_rows(ui: &mut egui::Ui, marks: &mut MarksEdit) -> bool {
    ui_kit::checkbox(ui, tr!("ui.drawing_panel.auto_marks"), &mut marks.on);
    if !marks.on {
        return true;
    }
    ui_kit::checkbox(ui, tr!("ui.drawing_panel.auto_holes"), &mut marks.holes);
    ui_kit::checkbox(ui, tr!("ui.drawing_panel.auto_rounds"), &mut marks.rounds);
    ui_kit::checkbox(ui, tr!("ui.drawing_panel.auto_axes"), &mut marks.axes);
    ui_kit::checkbox(ui, tr!("ui.drawing_panel.auto_bolt_circles"), &mut marks.bolt_circles);
    ui_kit::checkbox(ui, tr!("ui.drawing_panel.auto_patterns"), &mut marks.patterns);
    ui_kit::text_row(ui, tr!("ui.drawing_panel.auto_min_radius"), &mut marks.min_radius, "0");
    ui_kit::text_row(ui, tr!("ui.drawing_panel.auto_max_radius"), &mut marks.max_radius, "");
    ui_kit::text_row(ui, tr!("ui.drawing_panel.auto_min_arc"), &mut marks.min_arc, "360");
    let kinds = marks.kinds();
    if kinds.is_none() {
        ui_kit::text(ui, tr!("ui.drawing_panel.auto_limits_unread"), ui_kit::Text::Error("ui.drawing_panel.auto_limits_unread"));
    }
    if marks.own {
        if ui_kit::button(ui, tr!("ui.drawing_panel.auto_follow"), Button::Normal).clicked() {
            let followed = marks.followed;
            marks.show(&followed);
            marks.own = false;
            marks.inherit = true;
        }
    } else if kinds == Some(marks.followed) {
        ui_kit::text(ui, &format!("ⓘ {}", tr!("ui.drawing_panel.auto_follows")), ui_kit::Text::Note("ui.drawing_panel.auto_follows"));
    }
    kinds.is_some()
}

pub(super) fn view_editor(app: &mut SolveApp, ui: &mut egui::Ui, selected: Option<u64>) -> bool {
    let sheet = active_sheet(app);
    let drawing = app.session.drawing("drawing.inspect").ok();
    let available: Vec<_> =
        drawing.into_iter().flat_map(|drawing| drawing.views.iter()).filter(|view| Some(view.sheet) == sheet).map(|view| view.id).collect();
    let mut index = selected
        .or_else(|| app.drawing_workspace.view_edit.as_ref().map(|edit| edit.view))
        .and_then(|id| available.iter().position(|view| *view == id))
        .unwrap_or_default();
    if selected.is_none() && available.len() > 1 {
        let labels: Vec<_> = (1..=available.len()).map(|number| tr!("ui.drawing_browser_view", number = &number.to_string())).collect();
        let labels: Vec<_> = labels.iter().map(String::as_str).collect();
        ui_kit::choice_row(ui, tr!("ui.drawing_panel.view"), "drawing:edit:view", &mut index, &labels);
    }
    let selected = selected.or_else(|| available.get(index).copied());
    let resolved = drawing.and_then(|drawing| {
        let view = match selected {
            Some(id) => drawing.view(id).filter(|view| Some(view.sheet) == sheet),
            None => drawing.views.iter().find(|view| Some(view.sheet) == sheet).map(|view| view.as_ref()),
        }?;
        let has_parent = view.kind.parent().is_some();
        let base_direction = match &view.kind {
            ViewKind::Base { view: direction, .. } => Some(*direction),
            _ => None,
        };
        // A base view that sets nothing draws the assembly: there's no parent to follow.
        let exploded = if has_parent { view.settings.exploded } else { Some(view.settings.exploded.unwrap_or_default()) };
        drawing.resolve_view(view.id).ok().map(|settings| {
            // A list the view takes from its parent says so, but one the drawing's default gives (none) doesn't.
            let inherited = [settings.hide.set_by, settings.hide_bodies.set_by].iter().any(|by| matches!(by, SetBy::Parent(_)));
            let from = ReadFrom {
                revision: app.session.revision,
                source: settings.occurrences.value,
                hide: settings.hide.value,
                hide_bodies: settings.hide_bodies.value,
                shows: settings.shows.value,
            };
            let has_threads = solidcraft_engine::drawing_view::has_modelled_threads(&app.session, drawing, settings.source);
            // Only the design the drawing is in can say which bodies hide their edge lines.
            let has_edgeless = !app.session.doc.edgeless_bodies.is_empty()
                && drawing.sources.iter().any(|source| source.id == settings.source && source.path.is_none());
            let edges = (settings.tangent_edges.value, settings.thread_symbols.value, settings.follow_edge_lines.value);
            let display = (settings.visual_style.value, (edges, has_threads, has_edgeless), drawing.hatch_thin_faces(view.id));
            let number = drawing.views.iter().filter(|other| other.sheet == view.sheet).position(|other| other.id == view.id).unwrap_or_default() + 1;
            let names = (view.name.clone(), super::browser::given_view_name(app, drawing, view, number));
            let scale = ViewScale {
                drawn: settings.scale.value,
                own: view.settings.scale.is_some(),
                sheet: if has_parent { None } else { drawing.own_scale(view.sheet) },
            };
            let marks = marks_read(drawing, view);
            (view.id, scale, display, from, inherited, settings.flat.map(|flat| flat.body), has_parent, exploded, base_direction, names, marks)
        })
    });
    // A flat pattern view draws one body's flat, not the model's bodies: it has no list to choose from.
    let Some((
        view,
        scale,
        (style, ((tangent, thread_symbols, follow_edge_lines), has_threads, has_edgeless), hatch_thin_faces),
        from,
        inherited,
        flat_body,
        has_parent,
        exploded,
        base_direction,
        (name, given_name),
        marks,
    )) = resolved
    else {
        return ui_kit::button(ui, tr!("ui.cancel"), Button::Normal).clicked();
    };
    let flat = flat_body.is_some();
    // The press-in hardware holes a flat pattern view can have a callout of (#20112).
    let holes = app
        .session
        .drawing("drawing.inspect")
        .ok()
        .map(|drawing| solidcraft_engine::drawing_hardware_callout::holes(&app.session, drawing, view))
        .unwrap_or_default();
    let mut callout = None;
    // A section view's cutting line, for Flip direction and Kind: each runs one `drawing.view.edit` of
    // its `line` at once, as a callout button does (#32740). A kind not cut yet offers neither, and a
    // section of its cut face alone, whose line is always straight, no Kind (#37702).
    let cut = app.session.drawing("drawing.inspect").ok().and_then(|drawing| match &drawing.view(view)?.kind {
        ViewKind::Section { line, .. } if not_cut_yet_kind(line.kind()).is_none() => Some((line.clone(), drawing.cut_only(view).is_none())),
        _ => None,
    });
    let mut recut = None;
    // Whether that line is drawn on the parent view: set at the click too. A hidden label hides the
    // line with it, so the tick is offered only while the label shows.
    let line_shown = app
        .session
        .drawing("drawing.inspect")
        .ok()
        .and_then(|drawing| drawing.view(view)?.label.as_ref().filter(|label| label.shown).map(|label| label.show_cutting_line));
    let mut show_line = None;
    let mut orient_apply = false;
    let mut current_direction = base_direction;
    let read = (
        scale,
        style,
        (tangent, thread_symbols, follow_edge_lines),
        exploded,
        base_direction,
        name.clone(),
        hatch_thin_faces,
        marks,
        flat_body.clone(),
    );
    let mut edit = app.drawing_workspace.view_edit.take().filter(|edit| edit.view == view && edit.read == read).unwrap_or_else(|| {
        let (orientation, angle) = match base_direction.and_then(|direction| direction.named_and_angle()) {
            Some((named, degrees)) => (Some(named), super::placement::format_angle_deg(degrees)),
            None => (None, "0".into()),
        };
        ViewEdit {
            view,
            name: name.clone(),
            flat_body: flat_body.clone(),
            marks: marks.map(MarksEdit::of),
            orientation,
            angle,
            scale: scale.text(),
            style,
            tangent,
            thread_symbols,
            follow_edge_lines,
            hatch_thin_faces,
            exploded,
            read,
            bodies: None,
            inherited: false,
            shows: ShowsChoice::All,
            read_from: None,
        }
    });
    if edit.read_from.as_ref() != Some(&from) {
        edit.bodies = if flat { None } else { read_bodies(app, view, &from) };
        edit.inherited = inherited;
        edit.shows = ShowsChoice::of(from.shows, edit.bodies.as_ref());
        edit.read_from = Some(from);
    }
    let exploded_choices = exploded_choices(app, has_parent, edit.exploded);
    let app_has_exploded = !app.session.doc.assembly.exploded.is_empty();
    let mut exploded_index = exploded_choices.iter().position(|(choice, _)| *choice == edit.exploded).unwrap_or_default();
    let styles = VisualStyle::ALL;
    let labels = visual_style_labels();
    let mut index = styles.iter().position(|candidate| *candidate == edit.style).unwrap_or_default();
    let (cancel, apply, ok) = super::inset(ui, |ui| {
        let mut valid = true;
        // Its name (#24734): empty shows, greyed out, the name the app gives it.
        ui_kit::section_heading(ui, tr!("ui.drawing_panel.view"));
        let (_, field) = ui_kit::row(ui, tr!("ui.drawing_panel.name"), |ui| ui_kit::text_field_reserving(ui, &mut edit.name, &given_name, 0.0));
        crate::scenario::publish_target("drawing:edit:name", field.rect);
        if app.drawing_workspace.rename_view.take() == Some(view) {
            field.request_focus();
        }
        clip_to_bytes(&mut edit.name, MAX_VIEW_NAME_BYTES);
        if let Some(body) = &mut edit.flat_body {
            flat_body_row(ui, app, body);
        }
        if base_direction.is_some() {
            ui_kit::section_heading(ui, tr!("ui.drawing_panel.orientation"));
            let pick = super::placement::orientation_picker(ui, "drawing:edit", &mut edit.orientation, &mut edit.angle);
            valid &= pick.valid;
            orient_apply = pick.apply;
        }
        if let Some((line, switches)) = &cut {
            ui_kit::section_heading(ui, tr!("ui.drawing_panel.cutting_line"));
            if let Some(mut on) = line_shown
                && ui_kit::checkbox(ui, tr!("ui.drawing_panel.show_cutting_line"), &mut on).changed()
            {
                show_line = Some(on);
            }
            if ui_kit::button(ui, tr!("ui.drawing_panel.flip_direction"), Button::Normal).clicked() {
                recut = Some(line.flipped());
            }
            // Full and half switch; an offset line keeps its steps.
            let kinds = [SectionKind::Full, SectionKind::Half];
            if let Some(mut chosen) = kinds.iter().position(|kind| *switches && *kind == line.kind()) {
                let labels = [tr!("ui.drawing_section.full"), tr!("ui.drawing_section.half")];
                let row = ui_kit::choice_row(ui, tr!("ui.drawing_section.kind"), "drawing:edit:cut_kind", &mut chosen, &labels);
                crate::scenario::publish_handle("drawing:edit:cut_kind", row.rect.right_center() - egui::vec2(12.0, 0.0));
                if let Some(kind) = kinds.get(chosen).filter(|kind| **kind != line.kind()) {
                    recut = Some(line.switched(*kind));
                }
            }
        }
        ui_kit::section_heading(ui, tr!("ui.drawing_panel.display"));
        let row = ui_kit::choice_row(ui, tr!("ui.drawing_panel.visual_style"), "drawing:edit:style", &mut index, &labels);
        crate::scenario::publish_handle("drawing:edit:style", row.rect.right_center() - egui::vec2(12.0, 0.0));
        if let Some(value) = styles.get(index) {
            edit.style = *value;
        }
        // A flat pattern view draws outlines and bend lines: it has no tangent edges to show.
        if !flat {
            let mut shown = edit.tangent == TangentEdges::Show;
            ui_kit::checkbox(ui, tr!("ui.drawing_panel.tangent"), &mut shown);
            edit.tangent = if shown { TangentEdges::Show } else { TangentEdges::Hide };
        }
        // Only a design with modeled threads (or a view that draws them as symbols) has a choice to make.
        if !flat && (has_threads || thread_symbols) {
            ui_kit::checkbox(ui, tr!("ui.drawing_panel.thread_symbols"), &mut edit.thread_symbols)
                .backing_on_hover_text(tr!("ui.drawing_panel.thread_symbols_tip"));
        }
        // Only a design with bodies set to Hide Edge Lines (or a view that follows them) has a choice
        // to make. A view of a linked design can't follow them.
        if !flat && (has_edgeless || follow_edge_lines) {
            ui_kit::checkbox(ui, tr!("ui.drawing_panel.follow_edge_lines"), &mut edit.follow_edge_lines)
                .on_hover_text(tr!("ui.drawing_panel.follow_edge_lines_tip"));
        }
        if let Some(hatch) = &mut edit.hatch_thin_faces {
            ui_kit::checkbox(ui, tr!("ui.drawing_panel.hatch_thin_faces"), hatch);
        }
        if let Some(marks) = edit.marks.as_mut() {
            valid &= marks_rows(ui, marks);
        }
        // Only a design with exploded views (or a view that saves one) has a choice to make. A flat
        // pattern view draws one body, not the assembly.
        if !flat && (app_has_exploded || edit.exploded.is_some_and(|e| e != Exploded::Assembled)) {
            let labels: Vec<_> = exploded_choices.iter().map(|(_, label)| label.as_str()).collect();
            let row = ui_kit::choice_row(ui, tr!("ui.drawing_panel.exploded"), "drawing:edit:exploded", &mut exploded_index, &labels);
            crate::scenario::publish_handle("drawing:edit:exploded", row.rect.right_center() - egui::vec2(12.0, 0.0));
            if let Some((value, _)) = exploded_choices.get(exploded_index) {
                edit.exploded = *value;
            }
        }
        ui_kit::section_heading(ui, tr!("ui.scale"));
        // A view that can follow its sheet's scale does while the field is empty, which shows that scale.
        let hint = scale.sheet.map_or_else(|| "1:1".to_owned(), |sheet| sheet.to_string());
        let (_, field) = ui_kit::row(ui, tr!("ui.scale"), |ui| ui_kit::text_field_reserving(ui, &mut edit.scale, &hint, 0.0));
        crate::scenario::publish_target("drawing:edit:scale", field.rect);
        if scale.sheet.is_some() {
            ui_kit::below_row_control(ui, tr!("ui.scale"), ui.available_width(), |ui| {
                settings_note(ui, "ui.drawing_settings.view_scale_help");
            });
        }
        let scale_read = scale.change(&edit.scale).is_some();
        valid &= scale_read;
        // Say why Apply is greyed out, as the bodies checks below do.
        if !scale_read {
            ui_kit::text(ui, tr!("ui.drawing_panel.scale_unread"), ui_kit::Text::Error("ui.drawing_panel.scale_unread"));
        }
        if !flat {
            ui_kit::section_heading(ui, tr!("ui.drawing_panel.bodies_in_view"));
            let options = ["ui.drawing_panel.shows_all", "ui.drawing_panel.shows_design", "ui.drawing_panel.shows_chosen"].map(tr);
            let mut chosen = ShowsChoice::ALL.iter().position(|choice| *choice == edit.shows).unwrap_or_default();
            let row = ui_kit::choice_row(ui, tr!("ui.drawing_panel.shows"), "drawing:edit:shows", &mut chosen, &options);
            crate::scenario::publish_handle("drawing:edit:shows", row.rect.right_center() - egui::vec2(12.0, 0.0));
            if let Some(choice) = ShowsChoice::ALL.get(chosen) {
                edit.shows = *choice;
            }
        }
        // The list shows as chosen and as shown in the design, where it leaves out more than the
        // Browser does.
        if !flat
            && edit.shows != ShowsChoice::All
            && let Some(list) = edit.bodies.as_mut()
        {
            bodies_list(ui, view, list, edit.inherited, edit.shows == ShowsChoice::Design);
            if list.none_drawn() {
                valid = false;
                ui_kit::text(ui, tr!("ui.drawing_panel.tick_one"), ui_kit::Text::Error("ui.drawing_panel.tick_one"));
            } else if list.too_many() {
                valid = false;
                ui_kit::text(ui, tr!("ui.drawing_panel.too_many"), ui_kit::Text::Error("ui.drawing_panel.too_many"));
            }
        }
        if !holes.is_empty() {
            ui_kit::section_heading(ui, tr!("ui.drawing_panel.press_in_hardware"));
            // One button per callout: holes alike read the same ("2× FLUSH NUT M5") and a drawing calls out
            // one of them, so a second button with the same words would only leave the user guessing which
            // hole it is. `drawing.hardware_callout.add` still takes any hole by feature and copy.
            let mut shown: Vec<&str> = Vec::new();
            for (feature, copy, label) in &holes {
                if shown.contains(&label.as_str()) {
                    continue;
                }
                shown.push(label.as_str());
                ui.push_id((feature, copy), |ui| {
                    if ui_kit::button(ui, label.as_str(), Button::Normal).clicked() {
                        callout = Some((*feature, *copy));
                    }
                });
            }
        }
        ui.separator();
        ui.horizontal(|ui| {
            let cancel = ui_kit::button(ui, tr!("ui.cancel"), Button::Normal).clicked();
            let apply = ui.add_enabled_ui(valid, |ui| ui_kit::button(ui, tr!("ui.apply"), Button::Normal)).inner.clicked();
            let ok = ui.add_enabled_ui(valid, |ui| ui_kit::button(ui, tr!("ui.heading_ok"), Button::Normal)).inner.clicked();
            (cancel, apply, ok)
        })
        .inner
    });
    if cancel {
        return true;
    }
    if orient_apply
        && let Some(named) = edit.orientation
        && let Some(degrees) = super::placement::parse_angle_deg(&edit.angle)
    {
        let next = ViewDirection::rotated(named, degrees);
        if current_direction != Some(next) && super::placement::apply_orientation(app, view, named, degrees) {
            current_direction = Some(next);
            edit.read.4 = Some(next);
        }
    }
    if let Some((feature, copy)) = callout {
        let params = json!({"view": ids::encode(view), "feature": feature, "copy": copy, "at": [0, 0]});
        if let Err(error) = app.run("drawing.hardware_callout.add", params) {
            super::say_refused(app, "drawing.hardware_callout.add", &error);
        }
        app.drawing_workspace.view_edit = Some(edit);
        return false;
    }
    if let Some(on) = show_line {
        let set = json!({"label": {"show_cutting_line": on}});
        if let Err(error) = app.run("drawing.view.edit", json!({"view": ids::encode(view), "set": set})) {
            super::say_refused(app, "drawing.view.edit", &error);
        }
        app.drawing_workspace.view_edit = Some(edit);
        return false;
    }
    if let Some(line) = recut {
        super::section::recut(app, view, line);
        app.drawing_workspace.view_edit = Some(edit);
        return false;
    }
    let mut settings = serde_json::Map::new();
    if edit.name.trim() != name {
        settings.insert("name".into(), json!(edit.name.trim()));
    }
    if edit.flat_body != flat_body {
        settings.insert("body".into(), json!(edit.flat_body));
    }
    if let Some(original) = current_direction
        && let Some(named) = edit.orientation
        && let Some(degrees) = super::placement::parse_angle_deg(&edit.angle)
        && original.named_and_angle() != Some((named, degrees))
    {
        settings.insert("view".into(), json!(ViewDirection::rotated(named, degrees)));
    }
    if let Some(Some(value)) = scale.change(&edit.scale) {
        settings.insert("scale".into(), value);
    }
    if edit.style != style {
        settings.insert("visual_style".into(), json!(edit.style));
    }
    if edit.tangent != tangent {
        settings.insert("tangent_edges".into(), json!(edit.tangent));
    }
    if edit.thread_symbols != thread_symbols {
        settings.insert("thread_symbols".into(), json!(edit.thread_symbols));
    }
    if edit.follow_edge_lines != follow_edge_lines {
        settings.insert("follow_edge_lines".into(), json!(edit.follow_edge_lines));
    }
    if edit.hatch_thin_faces != hatch_thin_faces {
        settings.insert("hatch_thin_faces".into(), json!(edit.hatch_thin_faces));
    }
    if edit.exploded != exploded {
        let value = match edit.exploded {
            None => Value::Null,
            Some(Exploded::Assembled) => json!("assembled"),
            Some(Exploded::View(id)) => json!(id),
        };
        settings.insert("exploded".into(), value);
    }
    if let Some(from) = edit.read_from.as_ref().filter(|_| !flat) {
        if edit.shows.shows() != from.shows {
            settings.insert("shows".into(), json!(edit.shows.shows()));
        }
        if edit.shows == ShowsChoice::All {
            // All bodies: the view leaves nothing out, its parent's lists included.
            if from.hide.as_deref().is_some_and(|paths| !paths.is_empty()) {
                settings.insert("hide".into(), json!([]));
            }
            if from.hide_bodies.as_deref().is_some_and(|bodies| !bodies.is_empty()) {
                settings.insert("hide_bodies".into(), json!([]));
            }
        } else if let Some(list) = &edit.bodies {
            let (hide, hide_bodies) = list.changes();
            if let Some(hide) = hide {
                settings.insert("hide".into(), json!(hide));
            }
            if let Some(hide_bodies) = hide_bodies {
                settings.insert("hide_bodies".into(), json!(hide_bodies));
            }
        }
    }
    let marks_change = edit.marks.as_ref().zip(marks).and_then(|(fields, was)| fields.change(view, &was));
    app.drawing_workspace.view_edit = Some(edit);
    // Marks turned off go first, so the view edit is checked without them (an exploded view takes
    // none); marks turned on, or changed, go after it, checked against the view's new settings.
    let (marks_off, marks_after): (Option<Value>, Option<Value>) = match marks_change {
        Some(params) if params["enabled"] == json!(false) => (Some(params), None),
        other => (None, other),
    };
    let mut steps = Vec::new();
    steps.extend(marks_off.map(|params| ("drawing.auto_center_mark.set", params)));
    if !settings.is_empty() {
        steps.push(("drawing.view.edit", json!({"view": ids::encode(view), "set": settings})));
    }
    steps.extend(marks_after.map(|params| ("drawing.auto_center_mark.set", params)));
    if (!apply && !ok) || steps.is_empty() {
        return ok;
    }
    // The view's settings and its automatic marks change in one undo step.
    match app.run_as_one(&steps) {
        // The view's list changed, so the next frame reads the rows again.
        Ok(_) => ok,
        Err(error) => {
            super::say_refused(app, "drawing.view.edit", &error);
            false
        }
    }
}

/// The sheet metal body whose flat a flat pattern view shows, chosen from the design's (#37216), when
/// there is another to choose. A `body` the design no longer has by that name is listed too, so the view
/// keeps it until another is chosen.
fn flat_body_row(ui: &mut egui::Ui, app: &SolveApp, body: &mut String) {
    let state = app.session.model.state();
    let mut bodies: Vec<&str> = state.surface_sheets.iter().map(|sheet| sheet.body.as_str()).collect();
    let mut chosen = bodies.iter().position(|sheet| *sheet == body.as_str()).unwrap_or(bodies.len());
    let gone = body.clone();
    if chosen == bodies.len() {
        bodies.push(&gone);
    }
    if bodies.len() < 2 {
        return;
    }
    let row = ui_kit::choice_row(ui, tr!("Body"), "drawing:edit:body", &mut chosen, &bodies);
    crate::scenario::publish_handle("drawing:edit:body", row.rect.right_center() - egui::vec2(12.0, 0.0));
    if let Some(picked) = bodies.get(chosen) {
        *body = (*picked).to_owned();
    }
}

pub(super) struct DimensionEdit {
    dimension: u64,
    offset: String,
    decimals: usize,
    /// Which of the reading choices is picked: 0 projected, 1 the true model's.
    reading: usize,
    /// How a diameter is shown: 0 a leader, 1 horizontal, 2 vertical ([`SHOWN_AS`]).
    shown_as: usize,
    /// How its text sits: 0 as its drawing sets it, 1 aligned, 2 horizontal ([`TEXT_WAYS`]).
    text_way: usize,
    text: String,
    /// 0 normal, 1 auxiliary (shown in parentheses), 2 exact (shown boxed).
    role: usize,
    /// The tolerance's choice and fields, as [`tolerance_fields`] gives them.
    tolerance: ToleranceFields,
    /// Its first end's style and its second's, each 0 for its sheet's, else one past its place in
    /// `EndStyle::ALL`.
    ends: [usize; 2],
    /// What the sketch dimension it follows says beside its value, read at this revision of the
    /// design ([`solidcraft_engine::cmd::drawing_followed_tolerance`]).
    followed: (u64, Option<Annotated>),
    /// Whether `role` and `tolerance` are that sketch dimension's, not typed here.
    of_sketch: bool,
    /// Its second unit (#22084): 0 the drawing's, 1 none, else one of [`second_unit_names`] two past
    /// its place.
    second: usize,
}

/// A dimension's own second unit as the editor lists it ([`DimensionEdit::second`]).
fn second_choice(own: Option<&SecondUnit>) -> usize {
    match own {
        None => 0,
        Some(SecondUnit::None) => 1,
        Some(SecondUnit::Unit(unit)) => second_unit_at(&unit.unit) + 2,
    }
}

/// A tolerance as the dimension editor shows and takes it: the choice (0 none, 1 deviations, 2
/// limits, 3 fit) and its two fields, the values in the drawing's units (degrees for an angle).
#[derive(Clone, PartialEq)]
struct ToleranceFields {
    choice: usize,
    first: String,
    second: String,
}

/// `value` (model mm or radians) in the drawing's units or degrees, to six decimals at most.
fn tolerance_shown(value: f64, angle: bool, units: &str) -> String {
    let shown = if angle { value.to_degrees() } else { value * solidcraft_engine::doc::display_units::unit_scale(units).0 };
    let text = format!("{shown:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0".into() } else { text.into() }
}

/// The editor's fields for `tolerance`.
fn tolerance_fields(tolerance: Option<&DimensionTolerance>, angle: bool, units: &str) -> ToleranceFields {
    let shown = |value: f64| tolerance_shown(value, angle, units);
    let (choice, first, second) = match tolerance {
        None => (0, String::new(), String::new()),
        Some(DimensionTolerance::PlusMinus { plus, minus }) => (1, shown(*plus), shown(*minus)),
        Some(DimensionTolerance::Limits { upper, lower }) => (2, shown(*upper), shown(*lower)),
        Some(DimensionTolerance::Fit { fit }) => (3, fit.clone(), String::new()),
    };
    ToleranceFields { choice, first, second }
}

/// A number typed in a tolerance field, with a decimal point or comma and with or without `suffix`, a
/// minus or a hyphen for below 0.
pub(super) fn tolerance_number(typed: &str, suffix: &str) -> Option<f64> {
    parse_number(typed.trim().trim_end_matches(suffix))
}

/// The upper and lower limit that Plus and Minus give, from the size and with the sign each is
/// printed with: Minus is taken off, so a negative one there is above the size (#46009). Rounded to
/// the six decimals a drawing prints at most, so a third reads 0.333333.
fn limits_from_size(fields: &ToleranceFields, suffix: &str) -> Option<[String; 2]> {
    let signed = |value: f64| match (value * 1e6).round() / 1e6 {
        v if v > 0.0 => format!("+{v}"),
        v if v < 0.0 => format!("\u{2212}{}", -v),
        _ => "0".to_string(),
    };
    Some([signed(tolerance_number(&fields.first, suffix)?), signed(-tolerance_number(&fields.second, suffix)?)])
}

/// The `tolerance` `drawing.dimension.edit` takes for `fields`, in the drawing's units or degrees
/// as typed: null for none, `None` while a field is not a number or the fit is empty.
fn tolerance_param(fields: &ToleranceFields, suffix: &str) -> Option<Value> {
    let pair = || Some((tolerance_number(&fields.first, suffix)?, tolerance_number(&fields.second, suffix)?));
    Some(match fields.choice {
        1 => {
            let (plus, minus) = pair()?;
            json!({"plus": plus, "minus": minus})
        }
        2 => {
            let (upper, lower) = pair()?;
            json!({"upper": upper, "lower": lower})
        }
        3 => {
            let fit = fields.first.trim();
            if fit.is_empty() {
                return None;
            }
            json!({"fit": fit})
        }
        _ => Value::Null,
    })
}

/// What a list calls each way dimension lines and leaders can end, in the order of `EndStyle::ALL`.
fn end_style_labels() -> [&'static str; 7] {
    EndStyle::ALL.map(|style| {
        tr(match style {
            EndStyle::FilledArrow => "ui.drawing_panel.end_filled_arrow",
            EndStyle::ClosedArrow => "ui.drawing_panel.end_closed_arrow",
            EndStyle::OpenArrow => "ui.drawing_panel.end_open_arrow",
            EndStyle::Oblique => "ui.drawing_panel.end_oblique",
            EndStyle::Dot => "ui.drawing_panel.end_dot",
            EndStyle::OpenCircle => "ui.drawing_panel.end_open_circle",
            EndStyle::None => "ui.drawing_panel.none",
        })
    })
}

/// A dimension's own end style as the editor's list counts it: 0 for its sheet's.
fn ends_choice(style: Option<EndStyle>) -> usize {
    style.and_then(|style| EndStyle::ALL.iter().position(|each| *each == style)).map_or(0, |at| at + 1)
}

/// How many ends of its own a dimension's lines have: a radius ends only at its arc, and an ordinate
/// set's leaders end in nothing.
fn ends_shown(kind: &DimensionKind) -> usize {
    match kind {
        DimensionKind::Ordinate { .. } => 0,
        DimensionKind::Radial { diameter: false, .. } => 1,
        _ => 2,
    }
}

/// The ways a dimension's text sits that its card offers, in order: as its drawing's standard sets
/// it, aligned with and above its line, or horizontal.
const TEXT_WAYS: [Option<TextDirection>; 3] = [None, Some(TextDirection::Aligned), Some(TextDirection::Unidirectional)];

/// The ways a diameter is shown that its card offers, in order: a leader, then a linear dimension
/// horizontal or vertical.
const SHOWN_AS: [Option<LinearDirection>; 3] = [None, Some(LinearDirection::Horizontal), Some(LinearDirection::Vertical)];

/// A dimension's shown-as choice, where it has one: a diameter shown as a leader, horizontal or
/// vertical. One along another way (set by command) keeps it, as the card offers no choice for it.
fn shown_as_choice(kind: &DimensionKind) -> Option<usize> {
    match kind {
        DimensionKind::Radial { diameter: true, linear, .. } => SHOWN_AS.iter().position(|way| way == linear),
        _ => None,
    }
}

/// A dimension's reading choice, where it has one: its linear and length dimensions only along
/// the segment (`aligned`, the one direction that can read the true length), and its angles.
fn reading_choice(kind: &DimensionKind) -> Option<usize> {
    let reading = match kind {
        DimensionKind::Linear { direction: LinearDirection::Aligned, reading, .. }
        | DimensionKind::Length { direction: LinearDirection::Aligned, reading, .. }
        | DimensionKind::Angle { reading, .. } => reading,
        _ => return None,
    };
    Some(match reading {
        Reading::Projected => 0,
        Reading::True => 1,
    })
}

/// A scale typed in a scale field: `1:2.5`, one number or a fraction, each number with a decimal point
/// or a decimal comma, as the sheet prints the drawing's (#22084).
pub(super) fn typed_scale(typed: &str) -> Option<Scale> {
    Scale::typed(typed).ok()
}

/// A radius or an angle typed as a limit of a view's automatic centre marks.
fn mark_limit(typed: &str) -> Option<f64> {
    parse_number(typed)
}

/// A resolution typed for the sheet's pictures: a number a sheet may have.
fn picture_dpi(typed: &str) -> Option<f64> {
    parse_number(typed).filter(|value| (MIN_DPI..=MAX_DPI).contains(value))
}

/// A length typed in the Offset field: a number of millimetres, with or without its unit.
pub(super) fn offset_mm(typed: &str) -> Option<f64> {
    parse_number(typed.trim().trim_end_matches("mm"))
}

/// An offset as the Offset field shows it: a dragged line's, or one measured from a circle's middle,
/// has more digits than anyone reads.
fn shown_offset(offset: f64) -> String {
    crate::dialogs_assembly::num(offset, "mm")
}

/// A dimension's role, and its tolerance in `suffix` while it is a normal one: whether what is typed
/// there reads.
fn role_and_tolerance(ui: &mut egui::Ui, edit: &mut DimensionEdit, suffix: &str) -> bool {
    let roles = [tr!("ui.drawing_panel.role_normal"), tr!("ui.drawing_panel.role_auxiliary"), tr!("ui.drawing_panel.role_exact")];
    edit.role = edit.role.min(roles.len() - 1);
    ui_kit::choice_row(ui, tr!("ui.drawing_panel.role"), "drawing:dimension:role", &mut edit.role, &roles);
    if edit.role == 0 {
        let kinds = [
            tr!("ui.drawing_panel.none"),
            tr!("ui.drawing_panel.tolerance_deviations"),
            tr!("ui.drawing_panel.tolerance_limits"),
            tr!("ui.drawing_panel.tolerance_fit"),
        ];
        let fields = &mut edit.tolerance;
        fields.choice = fields.choice.min(kinds.len() - 1);
        ui_kit::choice_row(ui, tr!("ui.drawing_panel.tolerance"), "drawing:dimension:tolerance", &mut fields.choice, &kinds);
        match fields.choice {
            1 => {
                ui_kit::text_row(ui, tr!("ui.drawing_panel.tolerance_plus"), &mut fields.first, suffix);
                ui_kit::text_row(ui, tr!("ui.drawing_panel.tolerance_minus"), &mut fields.second, suffix);
                if let Some([upper, lower]) = limits_from_size(fields, suffix) {
                    let text = tr!("ui.drawing_panel.tolerance_from_size", upper = &upper, lower = &lower);
                    ui_kit::text(ui, &text, ui_kit::Text::Note("ui.drawing_panel.tolerance_from_size"));
                }
            }
            2 => {
                ui_kit::text_row(ui, tr!("ui.drawing_panel.tolerance_upper"), &mut fields.first, suffix);
                ui_kit::text_row(ui, tr!("ui.drawing_panel.tolerance_lower"), &mut fields.second, suffix);
            }
            3 => {
                ui_kit::text_row(ui, tr!("ui.drawing_panel.tolerance_fit"), &mut fields.first, "H7");
            }
            _ => {}
        }
        tolerance_param(fields, suffix).is_some()
    } else {
        caption(ui, "ui.drawing_panel.tolerance_with_role");
        true
    }
}

/// A placed dimension's options: how far its line sits from what it measures, whether it reads
/// the length or angle as the view shows it or as the model has it, how many decimals its number
/// shows, the text shown instead of the number (none: the number), and, but for a chain's or a
/// set's, its role (auxiliary or exact) or its tolerance: shown, not changed, while they are those of
/// the sketch dimension it was brought in from (#39134). Apply and OK change it through
/// `drawing.dimension.edit`, in one undo step. Returns whether to close.
pub(super) fn dimension_editor(app: &mut SolveApp, ui: &mut egui::Ui, selected: u64) -> bool {
    let kept = app.drawing_workspace.dimension_edit.take().filter(|edit| edit.dimension == selected);
    let revision = app.session.revision;
    let followed = match &kept {
        Some(edit) if edit.followed.0 == revision => edit.followed.1.clone(),
        _ => solidcraft_engine::cmd::drawing_followed_tolerance(&app.session, selected),
    };
    let placed = app.session.drawing("drawing.inspect").ok().and_then(|drawing| {
        let item = drawing.dimension(selected)?;
        let kind = match item.kind {
            DimensionKind::Length { .. } => 1,
            DimensionKind::Angle { .. } => 2,
            _ => 0,
        };
        let choices = (reading_choice(&item.kind), shown_as_choice(&item.kind));
        let text_way = TEXT_WAYS.iter().position(|way| *way == item.text_direction).unwrap_or(0);
        let single = !matches!(item.kind, DimensionKind::Chain { .. } | DimensionKind::Baseline { .. } | DimensionKind::Ordinate { .. });
        let units = app.session.doc.drawing_units(drawing);
        let suffix = if kind == 2 { "\u{b0}" } else { solidcraft_engine::doc::display_units::unit_scale(units).1 };
        // Its own, where it has any, else the sketch dimension's, which only the sketch changes.
        let theirs = followed.clone().filter(|_| item.own().is_plain());
        let of_sketch = theirs.is_some();
        let shows = theirs.unwrap_or_else(|| item.own());
        let role = match shows.role {
            DimensionRole::Normal => 0,
            DimensionRole::Auxiliary => 1,
            DimensionRole::Exact => 2,
        };
        let ends = [item.first_end, item.second_end].map(ends_choice);
        let own_unit = if let Some(SecondUnit::Unit(unit)) = &item.alternate_unit { Some(unit.unit.clone()) } else { None };
        let second = (second_choice(item.alternate_unit.as_ref()), own_unit, drawing.alternate_unit.as_ref().map(|unit| unit.place));
        let shown = (kind, item.offset_mm, usize::from(item.decimals), choices, text_way, item.override_text.clone().unwrap_or_default());
        let limits = (role, tolerance_fields(shows.tolerance.as_ref(), kind == 2, units), of_sketch);
        Some((shown, single, suffix, limits, ends, ends_shown(&item.kind), second))
    });
    let Some((shown, single, suffix, (role, tolerance, of_sketch), ends, ends_shown, (second, own_unit, drawings_place))) = placed else {
        return super::inset(ui, |ui| ui_kit::button(ui, tr!("ui.cancel"), Button::Normal).clicked());
    };
    let (kind, offset, decimals, (reading, shown_as), text_way, text) = shown;
    let mut edit = kept.unwrap_or_else(|| DimensionEdit {
        dimension: selected,
        offset: shown_offset(offset),
        decimals,
        reading: reading.unwrap_or(0),
        shown_as: shown_as.unwrap_or(0),
        text_way,
        text: text.clone(),
        role,
        tolerance: tolerance.clone(),
        ends,
        followed: (revision, None),
        of_sketch,
        second,
    });
    edit.followed = (revision, followed);
    // The sketch's are never typed here, nor left behind as if they were once it follows none.
    if of_sketch || edit.of_sketch {
        (edit.role, edit.tolerance) = (role, tolerance.clone());
    }
    edit.of_sketch = of_sketch;
    let (cancel, apply, ok) = super::inset(ui, |ui| {
        ui.add_enabled_ui(false, |ui| {
            segments(
                ui,
                tr!("ui.drawing_panel.type"),
                kind,
                &[tr!("ui.drawing_panel.linear"), tr!("ui.drawing_panel.length"), tr!("ui.drawing_panel.angle")],
            );
        });
        ui_kit::section_heading(ui, tr!("ui.drawing_panel.layout"));
        ui_kit::text_row(ui, tr!("ui.drawing_panel.offset"), &mut edit.offset, "mm");
        if reading.is_some() {
            let readings = [tr!("ui.drawing_panel.reading_projected"), tr!("ui.drawing_panel.reading_true")];
            ui_kit::choice_row(ui, tr!("ui.drawing_panel.reading"), "drawing:dimension:reading", &mut edit.reading, &readings);
        }
        if shown_as.is_some() {
            let ways =
                [tr!("ui.drawing_panel.shown_as_leader"), tr!("ui.drawing_panel.shown_as_horizontal"), tr!("ui.drawing_panel.shown_as_vertical")];
            ui_kit::choice_row(ui, tr!("ui.drawing_panel.shown_as"), "drawing:dimension:shown_as", &mut edit.shown_as, &ways);
        }
        let ways = [tr!("ui.drawing_panel.text_way_drawing"), tr!("ui.drawing_panel.text_way_aligned"), tr!("ui.drawing_panel.text_way_horizontal")];
        ui_kit::choice_row(ui, tr!("ui.drawing_panel.text_way"), "drawing:dimension:text_way", &mut edit.text_way, &ways);
        let labels = ["0", "1", "2", "3", "4", "5", "6"];
        edit.decimals = edit.decimals.min(labels.len() - 1);
        ui_kit::choice_row(ui, tr!("ui.drawing_panel.decimals"), "drawing:dimension:decimals", &mut edit.decimals, &labels);
        ui_kit::text_row(ui, tr!("ui.drawing_panel.text"), &mut edit.text, solidcraft_engine::doc::drawing::dimension::VALUE_TOKEN);
        if kind != 2 {
            let mut seconds = vec![tr!("ui.drawing_panel.as_drawing"), tr!("ui.drawing_panel.none")];
            seconds.extend(second_unit_names(own_unit.as_deref()));
            ui_kit::choice_row(ui, tr!("ui.drawing_panel.second_unit"), "drawing:dimension:second_unit", &mut edit.second, &seconds);
        }
        let mut ends_labels = vec![tr!("ui.drawing_panel.as_sheet")];
        ends_labels.extend(end_style_labels());
        let rows = [
            (tr!("ui.drawing_panel.first_end"), "drawing:dimension:first_end"),
            (tr!("ui.drawing_panel.second_end"), "drawing:dimension:second_end"),
        ];
        for ((label, id), picked) in rows.into_iter().zip(&mut edit.ends).take(ends_shown) {
            *picked = (*picked).min(ends_labels.len() - 1);
            ui_kit::choice_row(ui, label, id, picked, &ends_labels);
        }
        let mut typed = true;
        if single {
            ui_kit::section_heading(ui, tr!("ui.drawing_panel.role_and_tolerance"));
            typed = ui.add_enabled_ui(!of_sketch, |ui| role_and_tolerance(ui, &mut edit, suffix)).inner || of_sketch;
            if of_sketch {
                caption(ui, "ui.drawing_panel.tolerance_of_sketch");
            }
        }
        let valid = offset_mm(&edit.offset).is_some() && typed;
        ui.separator();
        ui.horizontal(|ui| {
            let cancel = ui_kit::button(ui, tr!("ui.cancel"), Button::Normal).clicked();
            let apply = ui.add_enabled_ui(valid, |ui| ui_kit::button(ui, tr!("ui.apply"), Button::Normal)).inner.clicked();
            let ok = ui.add_enabled_ui(valid, |ui| ui_kit::button(ui, tr!("ui.heading_ok"), Button::Normal)).inner.clicked();
            (cancel, apply, ok)
        })
        .inner
    });
    if cancel {
        return true;
    }
    let mut set = serde_json::Map::new();
    // Text left as shown keeps the offset's own digits.
    if edit.offset != shown_offset(offset)
        && let Some(value) = offset_mm(&edit.offset)
        && (value - offset).abs() > 1e-9
    {
        set.insert("offset_mm".into(), json!(value));
    }
    if edit.decimals != decimals {
        set.insert("decimals".into(), json!(edit.decimals));
    }
    if reading.is_some_and(|now| now != edit.reading) {
        set.insert("reading".into(), json!(if edit.reading == 0 { Reading::Projected } else { Reading::True }));
    }
    if let Some(way) = shown_as.filter(|now| *now != edit.shown_as).and(SHOWN_AS.get(edit.shown_as)) {
        set.insert("linear".into(), json!(way));
    }
    if edit.text_way != text_way {
        set.insert("text_direction".into(), json!(TEXT_WAYS.get(edit.text_way).copied().flatten()));
    }
    let typed = edit.text.trim();
    if typed != text {
        set.insert("override_text".into(), if typed.is_empty() { Value::Null } else { json!(typed) });
    }
    if edit.second != second {
        let own = match edit.second {
            0 => json!("drawing"),
            1 => json!("none"),
            at => SECOND_UNITS
                .get(at - 2)
                .map_or_else(|| json!("drawing"), |unit| second_unit_record(*unit, drawings_place.unwrap_or(AlternatePlacement::Brackets))),
        };
        set.insert("alternate_unit".into(), own);
    }
    if single {
        if edit.role != role {
            set.insert("role".into(), json!(["normal", "auxiliary", "exact"].get(edit.role).copied().unwrap_or("normal")));
        }
        // An auxiliary or exact dimension takes no tolerance, so choosing one clears it.
        if edit.role != 0 {
            if tolerance.choice != 0 {
                set.insert("tolerance".into(), Value::Null);
            }
        } else if edit.tolerance != tolerance
            && let Some(param) = tolerance_param(&edit.tolerance, suffix)
        {
            set.insert("tolerance".into(), param);
        }
    }
    for ((key, picked), now) in ["first_end", "second_end"].into_iter().zip(edit.ends).zip(ends) {
        if picked != now {
            let style = picked.checked_sub(1).and_then(|at| EndStyle::ALL.get(at));
            set.insert(key.into(), style.map_or(Value::Null, |style| json!(style.name())));
        }
    }
    if (!apply && !ok) || set.is_empty() {
        app.drawing_workspace.dimension_edit = Some(edit);
        return ok;
    }
    match app.run("drawing.dimension.edit", json!({"dimension": ids::encode(selected), "set": set})) {
        // The fields are read again from the dimension as it is now.
        Ok(_) => ok,
        Err(error) => {
            app.drawing_workspace.dimension_edit = Some(edit);
            super::say_refused(app, "drawing.dimension.edit", &error);
            false
        }
    }
}

fn dimension(ui: &mut egui::Ui, drawing: Option<&Drawing>, sheet: Option<u64>, selected: Option<u64>) {
    let selected = drawing.and_then(|drawing| drawing.dimensions.iter().find(|item| Some(item.id) == selected));
    let kind = selected.map_or(0, |item| match item.kind {
        DimensionKind::Length { .. } => 1,
        DimensionKind::Angle { .. } => 2,
        _ => 0,
    });
    ui.add_enabled_ui(false, |ui| {
        segments(
            ui,
            tr!("ui.drawing_panel.type"),
            kind,
            &[tr!("ui.drawing_panel.linear"), tr!("ui.drawing_panel.length"), tr!("ui.drawing_panel.angle")],
        );
        ui_kit::section_heading(ui, tr!("ui.drawing_panel.references"));
        caption(ui, "ui.drawing_panel.pick_references");
        ui_kit::section_heading(ui, tr!("ui.drawing_panel.layout"));
        text(ui, tr!("ui.drawing_panel.offset"), &shown_offset(selected.map_or(0.0, |item| item.offset_mm)));
        let decimals = [tr!("ui.drawing_panel.default"), "0", "1", "2", "3", "4", "5", "6"];
        let precision = selected.map_or(0, |item| usize::from(item.decimals).saturating_add(1).min(decimals.len() - 1));
        choice(ui, tr!("ui.drawing_panel.decimals"), precision, &decimals);
        text(
            ui,
            tr!("ui.drawing_panel.text"),
            selected.and_then(|item| item.override_text.as_deref()).unwrap_or(solidcraft_engine::doc::drawing::dimension::VALUE_TOKEN),
        );
    });
    if let Some(drawing) = drawing {
        ui_kit::section_heading(ui, tr!("ui.drawing_panel.dimensions"));
        for item in drawing.dimensions.iter().filter(|item| drawing.view(item.view).is_some_and(|view| Some(view.sheet) == sheet)) {
            if let Some(value) = item.override_text.as_deref() {
                ui.label(format!("{value} · {}", tr!("ui.drawing_panel.overridden")));
            } else if let Some(value) = item.last_good {
                ui.label(format!("{value:.precision$}", precision = usize::from(item.decimals)));
            }
        }
    }
}

#[derive(Clone)]
pub(super) struct AddSheet {
    pub(super) document: u64,
    pub(super) drawing: u64,
    pub(super) window: solidcraft_views::WindowId,
    name: String,
    after: usize,
    paper: PaperChoice,
    border: usize,
    title_block: usize,
}

const SIZES: &[PaperSize] =
    &[PaperSize::A4, PaperSize::A3, PaperSize::A2, PaperSize::A1, PaperSize::A0, PaperSize::A5, PaperSize::Letter, PaperSize::AnsiB];

pub(super) fn valid_sheet_name(name: &str) -> bool {
    name.is_empty() || (!name.trim().is_empty() && name.len() <= MAX_NAME_BYTES && !name.chars().any(char::is_control))
}

fn size_name(size: PaperSize) -> String {
    match size {
        PaperSize::AnsiB => tr!("ui.drawing_first.tabloid").to_owned(),
        PaperSize::Letter => tr!("ui.drawing_panel.letter").to_owned(),
        PaperSize::Legal => tr!("ui.drawing_panel.legal").to_owned(),
        other if PaperSize::GOST_EXTENDED.contains(&other) => format!("{other:?}").replace('x', " × "),
        other => format!("{other:?}"),
    }
}

pub(super) fn size_caption(size: PaperSize) -> String {
    let (short, long) = size.sides_mm();
    format!("{} · {long:.0} × {short:.0} mm", size_name(size))
}

impl AddSheet {
    pub(super) fn open(app: &SolveApp) -> Option<Self> {
        Self::open_after(app, None)
    }

    pub(super) fn open_after(app: &SolveApp, sheet: Option<u64>) -> Option<Self> {
        let drawing = app.session.drawing("drawing.inspect").ok()?;
        let after = match sheet {
            Some(id) => drawing.sheets.iter().position(|sheet| sheet.id == id)?,
            None => drawing.sheets.len().checked_sub(1)?,
        };
        let paper = PaperChoice::new(drawing.sheets.get(after)?.sheet);
        Some(Self {
            document: app.session.uid,
            drawing: drawing.id,
            window: app.view_windows.current_window(),
            name: String::new(),
            after,
            paper,
            border: 0,
            title_block: 0,
        })
    }
}

/// The blocks a sheet can name (`template::BLOCK_NAMES`), each built once: the menus compare a sheet's block with
/// them every frame.
pub(super) static NAMED_BLOCKS: LazyLock<Vec<(&str, TitleBlock)>> =
    LazyLock::new(|| template::BLOCK_NAMES.into_iter().filter_map(|name| Some((name, template::named_block(name)?))).collect());

pub(super) fn named_label(name: &str) -> &'static str {
    match name {
        "built-in" => tr!("ui.drawing_panel.built_in"),
        "iso-7200" => tr!("ui.drawing_panel.iso_7200"),
        "compact" => tr!("ui.drawing_panel.block_180x49"),
        "gost-form-1" => tr!("ui.drawing_panel.gost_form_1"),
        "gost-form-1-assembly" => tr!("ui.drawing_panel.gost_form_1_assembly"),
        "gost-form-2" => tr!("ui.drawing_panel.gost_form_2"),
        "gost-form-2a" => tr!("ui.drawing_panel.gost_form_2a"),
        _ => tr!("ui.graphics_custom"),
    }
}

/// The label of the named block `block` is, if it is one, recognizing the English text and
/// alignments older drawings kept as well as today's message-based definitions.
fn label_if_named(block: &TitleBlock) -> Option<&'static str> {
    use solidcraft_engine::paper_words::{BuiltInBlock, built_in_block};
    Some(match built_in_block(block)? {
        BuiltInBlock::Standard => named_label("built-in"),
        BuiltInBlock::Iso7200 => named_label("iso-7200"),
        BuiltInBlock::Compact => named_label("compact"),
        BuiltInBlock::GostForm1 => named_label("gost-form-1"),
        BuiltInBlock::GostForm1Assembly => named_label("gost-form-1-assembly"),
        BuiltInBlock::GostForm2 => named_label("gost-form-2"),
        BuiltInBlock::GostForm2a => named_label("gost-form-2a"),
    })
}

/// A sheet's block as the menus name it: a named block's label, None, or Custom for any other block.
pub(super) fn block_label(block: Option<&TitleBlock>) -> &'static str {
    match block {
        Some(block) => label_if_named(block).unwrap_or(tr!("ui.graphics_custom")),
        None => tr!("ui.drawing_panel.none"),
    }
}

/// What Add Sheet's title block choice sends: nothing for 0 (inherit), a named block's name for 1 to its count, and
/// null (none) after them.
pub(super) fn add_sheet_block(choice: usize) -> Option<Value> {
    choice.checked_sub(1).map(|index| NAMED_BLOCKS.get(index).map_or(Value::Null, |(name, _)| json!(name)))
}

fn standard_border_name(kind: &str) -> &'static str {
    match kind {
        "iso" => "ISO 5457",
        "gost" => tr!("ui.drawing_panel.border_gost"),
        _ => tr!("ui.graphics_custom"),
    }
}

pub(super) fn standard_border_label(kind: &str, paper: Option<Paper>) -> String {
    let name = standard_border_name(kind);
    match paper.map(|paper| paper.size) {
        Some(SheetSize::Standard(size)) => format!("{name} · {}", size_name(size)),
        _ => name.to_owned(),
    }
}

/// A sheet's drawing border as its controls name it: ISO 5457, GOST 2.104, Custom or None.
pub(super) fn border_label(paper: Option<Paper>, border: Option<&DrawingBorderProfile>) -> String {
    match border {
        Some(border) if *border == DrawingBorderProfile::iso() => standard_border_label("iso", paper),
        Some(border) if *border == gost::border() => standard_border_label("gost", paper),
        Some(_) => tr!("ui.graphics_custom").to_owned(),
        None => tr!("ui.drawing_panel.none").to_owned(),
    }
}

/// The border Add Sheet gives a sheet: 0 inherits the one it follows, 1 is ISO 5457, 2 is GOST 2.104.
pub(super) fn add_sheet_border(choice: usize, inherited: Option<&DrawingBorderProfile>) -> Option<DrawingBorderProfile> {
    match choice {
        1 => Some(DrawingBorderProfile::iso()),
        2 => Some(gost::border()),
        _ => inherited.copied(),
    }
}

/// The border a named title block switches to when it is picked: GOST forms take GOST 2.104.
/// ISO forms, Inherit and None leave the border as chosen, keeping custom ISO margins.
fn title_block_border(choice: usize) -> Option<usize> {
    let Value::String(name) = add_sheet_block(choice)? else { return None };
    named_border(&name).filter(|kind| *kind == "gost").map(|_| 2)
}

/// The standard border a named title block is associated with. Only GOST forms replace a sheet's
/// border when picked; ISO forms leave the border and its margins alone.
pub(super) fn named_border(name: &str) -> Option<&'static str> {
    if !template::BLOCK_NAMES.contains(&name) {
        return None;
    }
    Some(if name.starts_with("gost-") { "gost" } else { "iso" })
}

pub(super) fn add_window(app: &mut SolveApp, ctx: &egui::Context, mut form: AddSheet) -> Option<AddSheet> {
    let drawing = app.session.drawing("drawing.inspect").ok()?.clone();
    let after = drawing.sheets.get(form.after)?;
    let default_name =
        (drawing.sheets.len() + 1..).map(|n| format!("Sheet {n}")).find(|name| drawing.sheets.iter().all(|sheet| sheet.name != *name))?;
    let ready = valid_sheet_name(&form.name) && form.paper.selected().is_some();
    let (closed, action) = ui_kit::Window::new(egui::Id::unique("sc_drawing_add_sheet"), "plus", tr!("ui.drawing_sheets.add"))
        .cards(2.5)
        .fields()
        .actions(tr!("ui.drawing_sheets.add"), tr!("ui.cancel"), None)
        .show(ctx, ready, |ui| {
            sheet_columns(ui, &mut form.paper, |fields, paper| {
                // Inherit, ISO 5457, GOST 2.104: the positions `add_sheet_border` reads.
                let border_choices =
                    [tr!("ui.drawing_panel.inherit").to_owned(), standard_border_label("iso", paper), standard_border_label("gost", paper)];
                let effective_border = add_sheet_border(form.border, after.border.as_ref());
                let block = match add_sheet_block(form.title_block) {
                    None => after.title_block.is_some(),
                    Some(sent) => !sent.is_null(),
                };
                paper_preview(fields, paper, effective_border.is_some(), block);
                ui_kit::text_row(fields, tr!("ui.drawing_panel.name"), &mut form.name, &default_name);
                let current_border = border_choices
                    .get(form.border)
                    .filter(|_| form.border != 0)
                    .cloned()
                    .unwrap_or_else(|| border_label(paper, after.border.as_ref()));
                ui_kit::row(fields, tr!("ui.drawing_panel.border"), |ui| {
                    ui_kit::dropdown_menu(ui, "drawing_add_sheet_border", &current_border, |ui| {
                        for (index, label) in border_choices.iter().enumerate() {
                            if ui_kit::list_picker(ui, &format!("drawing_add_sheet_border_{index}"), label, form.border == index).clicked() {
                                form.border = index;
                                ui.close();
                            }
                        }
                    })
                });
                // Inherit, each named block, then none: the positions `add_sheet_block` reads.
                let choices = std::iter::once(tr!("ui.drawing_panel.inherit"))
                    .chain(NAMED_BLOCKS.iter().map(|(name, _)| named_label(name)))
                    .chain([tr!("ui.drawing_panel.none")])
                    .collect::<Vec<_>>();
                // Inherit shows what it inherits, when that has a name: a GOST drawing's later
                // sheet takes Form 2a even though it follows Form 1.
                let following = gost::following_block(after);
                let inherited = match after.title_block.as_ref() {
                    Some(block) => following.as_ref().and_then(label_if_named).or_else(|| label_if_named(block)).unwrap_or(choices[0]),
                    None => tr!("ui.drawing_panel.none"),
                };
                let current = if form.title_block == 0 { inherited } else { choices.get(form.title_block).copied().unwrap_or(inherited) };
                ui_kit::row(fields, tr!("ui.drawing_panel.title_block"), |ui| {
                    ui_kit::dropdown_menu(ui, "drawing_add_sheet_block", current, |ui| {
                        for (index, label) in choices.iter().enumerate() {
                            if ui_kit::list_picker(ui, &format!("drawing_add_sheet_block_{index}"), label, form.title_block == index).clicked() {
                                form.title_block = index;
                                // Choosing a named block brings its standard's border along; Inherit and None
                                // leave the border chosen above alone.
                                if let Some(border) = title_block_border(index) {
                                    form.border = border;
                                }
                                ui.close();
                            }
                        }
                    })
                });
                let names = drawing
                    .sheets
                    .iter()
                    .map(|sheet| tr!("ui.drawing_first.after_named", name = &crate::i18n::tr_sheet_name(&sheet.name)))
                    .collect::<Vec<_>>();
                let names = names.iter().map(String::as_str).collect::<Vec<_>>();
                ui_kit::choice_row(fields, tr!("ui.drawing_first.position"), "drawing_add_sheet_after", &mut form.after, &names);
            });
        });
    if closed || action == ui_kit::Action::Cancel {
        return None;
    }
    if action == ui_kit::Action::Ok {
        let Some(paper) = form.paper.selected() else { return Some(form) };
        if !valid_sheet_name(&form.name) {
            return Some(form);
        }
        let mut params = json!({"after": ids::encode(drawing.sheets.get(form.after)?.id), "size": paper.size, "orientation": paper.orientation});
        if !form.name.is_empty() {
            params["name"] = json!(form.name);
        }
        // The new sheet documents what the sheet it follows does, so its title block shows the same
        // design (#19009). A linked design's file can't be read yet, so as on a new drawing of it the
        // sheet documents nothing. The command itself leaves a new sheet's documents to the caller.
        if let Some(documents) = after.documents.filter(|documents| drawing.own_source() == Some(documents.source)) {
            params["documents"] = json!({"source": ids::encode(documents.source), "component": documents.component});
        }
        if let Some(block) = add_sheet_block(form.title_block) {
            params["title_block"] = block;
        }
        if form.border != 0 {
            params["border"] = json!(if form.border == 1 { "iso" } else { "gost" });
        }
        match app.run("drawing.sheet.add", params) {
            Ok(result) => {
                if let Some(id) = result.get("sheet").and_then(Value::as_str).and_then(ids::decode) {
                    select_sheet(app, id);
                    if app.preferences.design_sub_tab_sheets
                        && let Err(error) = crate::sheet_views::open_in(app, drawing.id, id, false)
                    {
                        app.set_status(error, true);
                    }
                }
                return None;
            }
            Err(error) => super::say_refused(app, "drawing.sheet.add", &error),
        }
    }
    Some(form)
}

#[derive(Clone)]
pub(super) struct PaperChoice {
    size: Option<PaperSize>,
    orientation: usize,
    pub(super) short: String,
    pub(super) long: String,
}

impl PaperChoice {
    pub(super) fn new(paper: Paper) -> Self {
        let (size, short, long) = match paper.size {
            SheetSize::Standard(size) => {
                let (short, long) = size.sides_mm();
                (Some(size), short, long)
            }
            SheetSize::Custom { sides_mm: [a, b] } => (None, a.min(b), a.max(b)),
        };
        Self { size, orientation: usize::from(paper.orientation == Orientation::Portrait), short: short.to_string(), long: long.to_string() }
    }

    pub(super) fn selected(&self) -> Option<Paper> {
        let size = if let Some(size) = self.size {
            SheetSize::Standard(size)
        } else {
            SheetSize::Custom { sides_mm: [parse_number(&self.short)?, parse_number(&self.long)?] }
        };
        let orientation = if self.orientation == 0 { Orientation::Landscape } else { Orientation::Portrait };
        let paper = Paper { size, orientation };
        paper.size_mm().ok()?;
        Some(paper)
    }

    fn show(&mut self, ui: &mut egui::Ui) {
        ui_kit::section_heading(ui, tr!("ui.drawing_panel.paper_size"));
        let mut labels = SIZES.iter().map(|&size| size_name(size)).collect::<Vec<_>>();
        labels.push(tr!("ui.graphics_custom").to_owned());
        let mut ids = SIZES.iter().map(|size| format!("drawing:paper-size:{size:?}")).collect::<Vec<_>>();
        ids.push("drawing:paper-size:custom".into());
        let mut captions = Vec::with_capacity(labels.len());
        let tiles = labels
            .iter()
            .zip(&ids)
            .enumerate()
            .map(|(index, (label, id))| {
                let aspect = if let Some(&size) = SIZES.get(index) {
                    let (short, long) = size.sides_mm();
                    captions.push(match size {
                        PaperSize::Letter => "11 × 8.5 in".to_owned(),
                        PaperSize::AnsiB => "17 × 11 in".to_owned(),
                        _ => format!("{long:.0} × {short:.0}"),
                    });
                    long / short
                } else {
                    captions.push(tr!("ui.drawing_first.any_size").to_owned());
                    1.0
                };
                ui_kit::AspectTile { id, label, aspect, selected: self.size == SIZES.get(index).copied() }
            })
            .collect::<Vec<_>>();
        if let Some(index) = ui_kit::aspect_grid_with_captions(ui, &tiles, &captions, 3) {
            self.size = SIZES.get(index).copied();
        }
        let extended = tr!("ui.drawing_panel.gost_extended");
        let current = self.size.filter(|size| !SIZES.contains(size)).map(size_caption).unwrap_or_else(|| extended.to_owned());
        ui.add_space(Tokens::get().space_8);
        let picker = ui_kit::dropdown_menu(ui, "drawing_gost_extended", &current, |ui| {
            for &size in PaperSize::GOST_EXTENDED {
                if paper_option(ui, "drawing:paper-size", size, self.size == Some(size)) {
                    self.size = Some(size);
                }
            }
        });
        crate::scenario::publish_target("drawing:paper-size:extended", picker.rect);
        ui.add_space(Tokens::get().space_16);
        ui_kit::section_heading(ui, tr!("ui.orientation"));
        ui_kit::segmented(
            ui,
            &mut self.orientation,
            &[tr!("ui.drawing_first.landscape"), tr!("ui.drawing_first.portrait")],
            ui_kit::Segments {
                workspace_accent: true,
                targets: &["drawing:orientation:landscape", "drawing:orientation:portrait"],
                ..Default::default()
            },
        );
        if self.size.is_none() {
            ui_kit::text_row(ui, tr!("ui.drawing_first.short_side"), &mut self.short, "");
            ui_kit::text_row(ui, tr!("ui.drawing_first.long_side"), &mut self.long, "");
        }
    }
}

fn paper_option(ui: &mut egui::Ui, target: &str, size: PaperSize, selected: bool) -> bool {
    let caption = size_caption(size);
    let option = ui_kit::list_picker(ui, &caption, &caption, selected);
    crate::scenario::publish_target(&format!("{target}:{size:?}"), option.rect);
    if option.clicked() {
        ui.close();
        return true;
    }
    false
}

pub(super) fn sheet_columns(ui: &mut egui::Ui, choice: &mut PaperChoice, fields: impl FnOnce(&mut egui::Ui, Option<Paper>)) {
    let t = Tokens::get();
    let width = (ui.available_width() - t.space_24).max(0.0);
    let left = width * 0.59;
    let columns = ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = t.space_24;
        ui.vertical(|ui| {
            ui.set_width(left);
            choice.show(ui);
        });
        ui.vertical(|ui| {
            ui.set_width(width - left);
            fields(ui, choice.selected());
        });
    });
    let bounds = columns.response.rect;
    ui.painter().vline(bounds.left() + left + t.space_12, bounds.y_range(), egui::Stroke::new(1.0, t.control_border));
}

pub(super) fn paper_preview(ui: &mut egui::Ui, paper: Option<Paper>, has_border: bool, block: bool) {
    let t = Tokens::get();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), t.space_24 * 8.0), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, t.radius_md, t.sheet_soft);
    let Some(size) = paper.and_then(|sheet| sheet.size_mm().ok()) else { return };
    let area = rect.shrink(t.space_16);
    let long = size.x.max(size.y);
    let width = size.x / long;
    let height = size.y / long;
    let scale =
        (f64::from(area.width().max(0.0)) / width.max(f64::MIN_POSITIVE)).min(f64::from(area.height().max(0.0)) / height.max(f64::MIN_POSITIVE));
    let paper = egui::Rect::from_center_size(area.center(), egui::vec2((width * scale) as f32, (height * scale) as f32));
    painter.rect_filled(paper, 0.0, t.paper_white);
    let line = egui::Stroke::new(t.space_2 * 0.5, t.paper_ink);
    let border = paper.shrink(t.space_4);
    if has_border && border.is_positive() {
        painter.rect_stroke(border, 0.0, line, egui::StrokeKind::Inside);
        if block {
            let title = egui::Rect::from_min_max(border.right_bottom() - border.size() * egui::vec2(0.42, 0.18), border.right_bottom());
            painter.rect_stroke(title, 0.0, line, egui::StrokeKind::Inside);
            for fraction in [0.25, 0.5, 0.75] {
                painter.hline(title.x_range(), title.top() + title.height() * fraction, line);
            }
            for fraction in [1.0 / 3.0, 2.0 / 3.0] {
                painter.vline(title.left() + title.width() * fraction, title.center().y..=title.bottom(), line);
            }
        }
    }
    ui.add_space(t.space_8);
}

pub(super) struct SheetNotice {
    owner: (u64, u64, u64),
    revision: u64,
    views: Vec<u64>,
}

fn change_sheet(app: &mut SolveApp, sheet: u64, key: &str, value: Value) {
    let mut params = json!({});
    params[key] = value;
    set_sheet(app, sheet, params);
}

pub(super) fn set_sheet(app: &mut SolveApp, sheet: u64, mut params: Value) -> bool {
    params["sheet"] = json!(ids::encode(sheet));
    match app.run("drawing.sheet.set", params) {
        Ok(reply) => {
            note_outside(app, sheet, &reply);
            true
        }
        Err(error) => {
            super::say_refused(app, "drawing.sheet.set", &error);
            false
        }
    }
}

/// Keeps the views a reply lists as `outside` (`drawing.sheet.set`, `drawing.template.apply`) that
/// are on `sheet`, so Sheet Settings warns about them until the next change.
pub(super) fn note_outside(app: &mut SolveApp, sheet: u64, reply: &Value) {
    let listed = reply["outside"].as_array().into_iter().flatten().filter_map(|view| ids::decode(view["view"].as_str()?));
    let views: Vec<u64> = match app.session.drawing("drawing.inspect") {
        Ok(drawing) => listed.filter(|id| drawing.views.iter().any(|view| view.id == *id && view.sheet == sheet)).collect(),
        Err(_) => Vec::new(),
    };
    app.drawing_workspace.sheet_notice = app.session.open_drawing.filter(|_| !views.is_empty()).map(|drawing| SheetNotice {
        owner: (app.session.uid, drawing, sheet),
        revision: app.session.revision,
        views,
    });
}

/// The warning box about views left outside the drawing area, as Sheet Settings and Apply Drawing
/// Template show it: how many, then what `add` puts under that.
pub(super) fn outside_box<R>(ui: &mut egui::Ui, count: usize, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let t = Tokens::get();
    let message = tr!("ui.drawing_settings.outside", count = &count.to_string());
    let container = ui_kit::Container::new(ui.ctx(), ui_kit::Surface::Panel);
    let frame =
        container.edge_frame(t.pref_note_fill).stroke(t.control_border_stroke(t.pref_note)).corner_radius(t.radius_md).inner_margin(t.space_12);
    let area = ui.available_rect_before_wrap();
    container
        .show_frame(ui, frame, area, |ui| {
            ui.set_width((area.width() - 2.0 * t.space_12).max(0.0));
            ui.label(egui::RichText::new(message).strong().color(t.pref_note));
            add(ui)
        })
        .inner
}

fn sheet_notice(app: &mut SolveApp, ui: &mut egui::Ui, drawing: &Drawing, sheet: &Sheet) {
    let Some(notice) = app.drawing_workspace.sheet_notice.as_ref() else { return };
    if notice.owner != (app.session.uid, drawing.id, sheet.id) || notice.revision != app.session.revision {
        return;
    }
    let picked = outside_box(ui, notice.views.len(), |ui| {
        ui.label(tr!("ui.drawing_settings.unmoved"));
        ui.horizontal_wrapped(|ui| {
            let mut picked = None;
            for (index, view) in drawing.views.iter().filter(|view| view.sheet == sheet.id).enumerate() {
                if notice.views.contains(&view.id) {
                    let label = tr!("ui.drawing_settings.view", number = &(index + 1).to_string());
                    if ui_kit::button(ui, label, Button::Small).clicked() {
                        picked = Some(view.id);
                    }
                }
            }
            picked
        })
        .inner
    });
    if let Some(view) = picked {
        super::edit_object(app, "view", view);
    }
}

pub(super) fn sheet_settings(app: &mut SolveApp, ui: &mut egui::Ui) {
    let Ok(drawing) = app.session.drawing("drawing.inspect").cloned() else { return };
    let Some(sheet) = active_sheet(app).and_then(|id| drawing.sheets.iter().find(|sheet| sheet.id == id)) else {
        caption(ui, "ui.drawing_panel.no_sheet");
        return;
    };
    let t = Tokens::get();
    super::inset(ui, |ui| {
        ui.spacing_mut().item_spacing.y = t.space_2;
        let owner = (app.session.uid, drawing.id, sheet.id);
        if let Some(mut editor) = app.drawing_workspace.margins.take()
            && editor.owner == owner
            && let Some(border) = &sheet.border
        {
            sheet_notice(app, ui, &drawing, sheet);
            // A view picked in the notice opens its own editor, which closes this panel and the margins with it.
            if app.drawing_workspace.settings_open && !editor.show(app, ui, border) {
                app.drawing_workspace.margins = Some(editor);
            }
            return;
        }
        super::sheet_settings_actions(app, ui);
        ui_kit::settings_form(ui, t.form_label_width + t.space_24, |ui| {
            sheet_notice(app, ui, &drawing, sheet);
            sheet_fields(app, ui, sheet, owner);
            length_format_fields(app, ui, &drawing);
            tangent_edges_field(app, ui, &drawing);
            title_block_design_field(app, ui, &drawing, sheet);

            next_sheet_section(ui, "ui.drawing_panel.screen");
            ui_kit::row(ui, tr!("ui.sheet_page.colour"), |ui| crate::drawing_sheet_page::colour_choice(app, ui));
        });
        ui.add_space(t.space_8);
        ui.separator();
        settings_note(ui, "ui.drawing_settings.immediate");
    });
}

/// Whether the sheet reads the design (`documents`): its title block and notes show its part
/// number, material, mass and Design Properties. A new drawing's sheets do; ticking it on a sheet
/// made before sets it to the drawing's own design, unticking it leaves the title block and notes
/// to their own text (`drawing.sheet.set`). It can't be ticked on a drawing whose design can't be
/// read (only a linked one, or none).
fn title_block_design_field(app: &mut SolveApp, ui: &mut egui::Ui, drawing: &Drawing, sheet: &Sheet) {
    next_sheet_section(ui, "ui.drawing_panel.title_block");
    // Only the design itself can be read: a linked design's file can't be yet, and a drawing with
    // no source has none. Unticking stays open, so a sheet that reads one can stop.
    let design = drawing.own_source();
    let mut reads = sheet.documents.is_some();
    let enabled = reads || design.is_some();
    let check = ui.add_enabled_ui(enabled, |ui| ui_kit::checkbox(ui, tr!("ui.drawing_panel.title_reads_design"), &mut reads)).inner;
    crate::scenario::publish_target("drawing:settings:title_reads_design", check.rect);
    let toggled = check.changed();
    settings_note(ui, "ui.drawing_panel.title_reads_design_help");
    if toggled {
        let documents = match (reads, design) {
            (true, Some(source)) => json!({"source": ids::encode(source), "component": 0}),
            _ => Value::Null,
        };
        change_sheet(app, sheet.id, "documents", documents);
    }
}

fn next_sheet_section(ui: &mut egui::Ui, key: &'static str) {
    ui.add_space(Tokens::get().space_12);
    ui_kit::section_heading(ui, tr(key));
}

fn settings_note(ui: &mut egui::Ui, key: &'static str) {
    let t = Tokens::get();
    ui.add(egui::Label::new(egui::RichText::new(tr(key)).size(t.font_small).color(t.form_dim)).wrap());
}

/// How the drawing's dimensions write a length: a decimal, or fractional inches rounded to a chosen
/// fraction. The drawing's own setting, not the sheet's: `drawing.set`, one undo step.
fn length_format_fields(app: &mut SolveApp, ui: &mut egui::Ui, drawing: &Drawing) {
    next_sheet_section(ui, "ui.drawing_panel.dimension_numbers");
    let denominator = match drawing.length_format {
        LengthFormat::FractionalInch { denominator } => Some(denominator),
        LengthFormat::Decimal => None,
    };
    let mut fractional = usize::from(denominator.is_some());
    let changed = ui_kit::row(ui, tr!("ui.drawing_panel.length_format"), |ui| {
        ui_kit::segmented(
            ui,
            &mut fractional,
            &[tr!("ui.drawing_panel.length_decimal"), tr!("ui.drawing_panel.length_fraction")],
            ui_kit::Segments { workspace_accent: true, ..Default::default() },
        )
    });
    if changed {
        change_drawing(app, "length_format", json!(if fractional == 0 { "decimal" } else { "fractional_inch" }));
    }
    if let Some(denominator) = denominator {
        let labels: Vec<String> = DENOMINATORS.iter().map(|d| format!("1/{d}")).collect();
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        let current =
            DENOMINATORS.iter().position(|d| *d == denominator).or_else(|| DENOMINATORS.iter().position(|d| *d == DEFAULT_DENOMINATOR)).unwrap_or(0);
        let mut chosen = current;
        ui_kit::choice_row(ui, tr!("ui.drawing_panel.fraction_round"), "drawing:settings:fraction", &mut chosen, &labels);
        if chosen != current
            && let Some(next) = DENOMINATORS.get(chosen)
        {
            change_drawing(app, "fraction_denominator", json!(next));
        }
    }
    settings_note(ui, "ui.drawing_settings.length_format_help");
    let mut shown = drawing.show_units;
    let check = ui_kit::checkbox(ui, tr!("ui.drawing_panel.show_units"), &mut shown);
    crate::scenario::publish_target("drawing:settings:show_units", check.rect);
    if check.changed() {
        change_drawing(app, "show_units", json!(shown));
    }
    settings_note(ui, "ui.drawing_settings.show_units_help");
    second_unit_fields(app, ui, drawing);
}

/// The second units the panels offer (#22084), each with the decimals it starts with: three for an
/// inch keeps about a hundredth of a millimetre, one for a millimetre about a thousandth of an inch.
const SECOND_UNITS: [(&str, u8); 2] = [("in", 3), ("mm", 1)];

/// The second units a list offers, by name: [`SECOND_UNITS`], and `now`, the one it shows, when a
/// command gave it another, so it is read and can be taken away.
fn second_unit_names(now: Option<&str>) -> impl Iterator<Item = &str> {
    let own = now.filter(|now| SECOND_UNITS.iter().all(|(name, _)| name != now));
    SECOND_UNITS.iter().map(|(name, _)| *name).chain(own)
}

/// Where `unit` is in [`second_unit_names`] of a list that shows it.
fn second_unit_at(unit: &str) -> usize {
    SECOND_UNITS.iter().position(|(name, _)| *name == unit).unwrap_or(SECOND_UNITS.len())
}

/// `unit` (one of [`SECOND_UNITS`]) as `drawing.set` and `drawing.dimension.edit` take it, at its
/// starting decimals and `place`.
fn second_unit_record(unit: (&str, u8), place: AlternatePlacement) -> Value {
    json!(AlternateUnit { unit: unit.0.into(), decimals: unit.1, place })
}

/// The second unit the drawing's dimensions show (#22084): none, inches or millimetres, then its
/// decimals and whether it goes after the first value or under it. `drawing.set`, one undo step.
fn second_unit_fields(app: &mut SolveApp, ui: &mut egui::Ui, drawing: &Drawing) {
    let now = drawing.alternate_unit.as_ref();
    let current = now.map_or(0, |unit| second_unit_at(&unit.unit) + 1);
    let mut chosen = current;
    let mut units = vec![tr!("ui.drawing_panel.none")];
    units.extend(second_unit_names(now.map(|unit| unit.unit.as_str())));
    ui_kit::choice_row(ui, tr!("ui.drawing_panel.second_unit"), "drawing:settings:second_unit", &mut chosen, &units);
    if chosen != current {
        let place = now.map_or(AlternatePlacement::Brackets, |unit| unit.place);
        let record = chosen.checked_sub(1).and_then(|at| SECOND_UNITS.get(at)).map_or(Value::Null, |unit| second_unit_record(*unit, place));
        change_drawing(app, "alternate_unit", record);
        return;
    }
    let Some(unit) = now else { return };
    let labels = ["0", "1", "2", "3", "4", "5", "6", "7", "8"];
    let mut decimals = usize::from(unit.decimals).min(labels.len() - 1);
    let before = decimals;
    ui_kit::choice_row(ui, tr!("ui.drawing_panel.decimals"), "drawing:settings:second_decimals", &mut decimals, &labels);
    let mut below = usize::from(unit.place == AlternatePlacement::Below);
    let moved = ui_kit::row(ui, tr!("ui.drawing_panel.second_unit_place"), |ui| {
        ui_kit::segmented(
            ui,
            &mut below,
            &[tr!("ui.drawing_panel.second_unit_after"), tr!("ui.drawing_panel.second_unit_below")],
            ui_kit::Segments { workspace_accent: true, ..Default::default() },
        )
    });
    if decimals != before || moved {
        let place = if below == 1 { AlternatePlacement::Below } else { AlternatePlacement::Brackets };
        let decimals = u8::try_from(decimals).unwrap_or(unit.decimals);
        change_drawing(app, "alternate_unit", json!(AlternateUnit { unit: unit.unit.clone(), decimals, place }));
    }
    settings_note(ui, "ui.drawing_settings.second_unit_help");
}

/// Whether the drawing's views draw tangent edges unless a view chooses: the drawing's own setting,
/// which a template carries. `drawing.set`, one undo step.
fn tangent_edges_field(app: &mut SolveApp, ui: &mut egui::Ui, drawing: &Drawing) {
    next_sheet_section(ui, "ui.drawing_panel.views_section");
    let mut shown = usize::from(drawing.tangent_edges.unwrap_or_default() == TangentEdges::Show);
    let changed = ui_kit::row(ui, tr!("ui.drawing_panel.tangent"), |ui| {
        ui_kit::segmented(
            ui,
            &mut shown,
            &[tr!("ui.drawing_panel.hide"), tr!("ui.drawing_panel.show")],
            ui_kit::Segments {
                workspace_accent: true,
                targets: &["drawing:settings:tangent:hide", "drawing:settings:tangent:show"],
                ..Default::default()
            },
        )
    });
    if changed {
        change_drawing(app, "tangent_edges", json!(if shown == 1 { "show" } else { "hide" }));
    }
    settings_note(ui, "ui.drawing_settings.tangent_edges_help");
}

/// One setting of the open drawing, by `drawing.set`: an error is the status line's.
fn change_drawing(app: &mut SolveApp, key: &str, value: Value) {
    let mut params = json!({});
    params[key] = value;
    if let Err(error) = app.run("drawing.set", params) {
        super::say_refused(app, "drawing.set", &error);
    }
}

/// The scale the sheet's views follow: empty for none. An entry that can't be read is dropped.
fn sheet_scale_field(app: &mut SolveApp, ui: &mut egui::Ui, sheet: &Sheet) {
    let context = ui.ctx().clone();
    let id = ui.make_persistent_id(("sheet_settings_scale", app.session.uid, sheet.id));
    let saved = || sheet.scale.map(|scale| scale.to_string()).unwrap_or_default();
    let mut text = context.data(|data| data.get_temp::<String>(id)).unwrap_or_else(saved);
    let label = tr!("ui.scale");
    let (enter, response) = ui_kit::row(ui, label, |ui| ui_kit::text_field_reserving(ui, &mut text, tr!("ui.drawing_panel.none"), 0.0));
    crate::scenario::publish_target("drawing:settings:scale", response.rect);
    ui_kit::below_row_control(ui, label, ui.available_width(), |ui| {
        settings_note(ui, "ui.drawing_settings.sheet_scale_help");
    });
    if enter || response.lost_focus() {
        let typed = text.trim();
        if typed.is_empty() && sheet.scale.is_some() {
            change_sheet(app, sheet.id, "scale", Value::Null);
        } else if let Some(scale) = typed_scale(typed)
            && sheet.scale != Some(scale)
        {
            change_sheet(app, sheet.id, "scale", json!(scale));
        }
        if !typed.is_empty() && typed_scale(typed).is_none() {
            ui_kit::refuse_typed(&context, "");
        }
        context.data_mut(|data| data.remove::<String>(id));
    } else if response.changed() {
        context.data_mut(|data| data.insert_temp(id, text));
    }
}

fn sheet_fields(app: &mut SolveApp, ui: &mut egui::Ui, sheet: &Sheet, owner: (u64, u64, u64)) {
    let context = ui.ctx().clone();
    let name_id = ui.make_persistent_id(("sheet_settings_name", app.session.uid, sheet.id));
    let mut name = context.data(|data| data.get_temp::<String>(name_id)).unwrap_or_else(|| sheet.name.clone());
    ui_kit::section_heading(ui, tr!("ui.drawing_panel.sheet"));
    let (enter, response) = ui_kit::row(ui, tr!("ui.drawing_panel.name"), |ui| ui_kit::text_field_reserving(ui, &mut name, "", 0.0));
    if app.drawing_workspace.rename_sheet.take() == Some(sheet.id) {
        response.request_focus();
    }
    if enter || response.lost_focus() {
        if !name.trim().is_empty() && name.len() <= MAX_NAME_BYTES && name != sheet.name {
            change_sheet(app, sheet.id, "name", json!(name));
        }
        context.data_mut(|data| data.remove::<String>(name_id));
    } else if response.changed() {
        context.data_mut(|data| data.insert_temp(name_id, name));
    }

    next_sheet_section(ui, "ui.drawing_panel.paper");
    let selected = match sheet.sheet.size {
        SheetSize::Standard(size) => size_caption(size),
        SheetSize::Custom { sides_mm: [a, b] } => format!("{a} × {b} mm"),
    };
    let mut new_size = None;
    let picker = ui_kit::row(ui, tr!("ui.drawing_panel.size"), |ui| {
        ui_kit::dropdown_menu(ui, "drawing_sheet_size", &selected, |ui| {
            for size in PaperSize::ALL {
                if PaperSize::GOST_EXTENDED.first() == Some(&size) {
                    ui_kit::section_heading(ui, tr!("ui.drawing_panel.gost_extended"));
                }
                if paper_option(ui, "drawing:settings:paper", size, sheet.sheet.size == SheetSize::Standard(size)) {
                    new_size = Some(size);
                }
            }
        })
    });
    crate::scenario::publish_target("drawing:settings:paper", picker.rect);
    if let Some(size) = new_size {
        change_sheet(app, sheet.id, "size", json!(SheetSize::Standard(size)));
    }
    let mut orientation = usize::from(sheet.sheet.orientation == Orientation::Portrait);
    let changed = ui_kit::row(ui, tr!("ui.drawing_panel.orientation"), |ui| {
        ui_kit::segmented(
            ui,
            &mut orientation,
            &[tr!("ui.drawing_panel.landscape"), tr!("ui.drawing_panel.portrait")],
            ui_kit::Segments { workspace_accent: true, ..Default::default() },
        )
    });
    if changed {
        let value = if orientation == 0 { Orientation::Landscape } else { Orientation::Portrait };
        change_sheet(app, sheet.id, "orientation", json!(value));
    }
    let dpi_id = ui.make_persistent_id(("sheet_settings_dpi", app.session.uid, sheet.id));
    let mut dpi = context.data(|data| data.get_temp::<String>(dpi_id)).unwrap_or_else(|| sheet.dpi.to_string());
    let picture = tr!("ui.drawing_settings.picture");
    let (enter, response) = ui_kit::row(ui, picture, |ui| {
        let t = Tokens::get();
        let (enter, response) = ui_kit::text_field_reserving(ui, &mut dpi, "", t.space_24);
        ui.painter().text(
            response.rect.right_center() - egui::vec2(t.space_8, 0.0),
            egui::Align2::RIGHT_CENTER,
            "dpi",
            egui::FontId::monospace(t.font_small),
            t.form_dim,
        );
        (enter, response)
    });
    ui_kit::below_row_control(ui, picture, ui.available_width(), |ui| {
        settings_note(ui, "ui.drawing_settings.picture_help");
    });
    if enter || response.lost_focus() {
        if let Some(value) = picture_dpi(&dpi)
            && value != sheet.dpi
        {
            change_sheet(app, sheet.id, "dpi", json!(value));
        }
        if picture_dpi(&dpi).is_none() {
            ui_kit::refuse_typed(&context, "");
        }
        context.data_mut(|data| data.remove::<String>(dpi_id));
    } else if response.changed() {
        context.data_mut(|data| data.insert_temp(dpi_id, dpi));
    }
    sheet_scale_field(app, ui, sheet);
    next_sheet_section(ui, "ui.drawing_panel.border_title");
    let current_border = border_label(Some(sheet.sheet), sheet.border.as_ref());
    let mut border_change: Option<&'static str> = None;
    ui_kit::row(ui, tr!("ui.drawing_panel.border"), |ui| {
        ui_kit::dropdown_menu(ui, "drawing_sheet_border", &current_border, |ui| {
            for kind in ["iso", "gost"] {
                let label = standard_border_label(kind, Some(sheet.sheet));
                let profile = if kind == "iso" { DrawingBorderProfile::iso() } else { gost::border() };
                let selected = sheet.border == Some(profile);
                if ui_kit::list_picker(ui, &format!("drawing_sheet_border_{kind}"), &label, selected).clicked() {
                    if !selected {
                        border_change = Some(kind);
                    }
                    ui.close();
                }
            }
        })
    });
    if let Some(kind) = border_change {
        change_sheet(app, sheet.id, "border", json!(kind));
    }
    if let Some(border) = &sheet.border {
        let edit = ui_kit::button(ui, tr!("ui.drawing_settings.edit_margins"), Button::Normal);
        crate::scenario::publish_target("drawing:margins:edit", edit.rect);
        crate::scenario::publish_rect("drawing:margins:viewport", ui.clip_rect());
        if edit.clicked() {
            app.drawing_workspace.margins = Some(super::margins::Editor::new(owner, border));
        }
    }
    let none = tr!("ui.drawing_panel.none");
    let current = block_label(sheet.title_block.as_ref());
    let mut replacement: Option<(Value, Option<&'static str>)> = None;
    ui_kit::row(ui, tr!("ui.drawing_panel.title_block"), |ui| {
        ui_kit::dropdown_menu(ui, "drawing_sheet_title_block", current, |ui| {
            let named = NAMED_BLOCKS.iter().map(|(name, _)| (named_label(name), json!(name)));
            for (label, value) in named.chain([(none, Value::Null)]) {
                if ui_kit::list_picker(ui, label, label, current == label).clicked() {
                    if current != label {
                        // ISO forms stay border-neutral: an existing ISO border keeps its custom
                        // margins and filing flag until the border control itself changes them.
                        let border = value.as_str().and_then(named_border).filter(|kind| *kind == "gost");
                        replacement = Some((value, border));
                    }
                    ui.close();
                }
            }
        });
    });
    if let Some((value, border)) = replacement {
        let mut params = json!({"title_block": value});
        if let Some(kind) = border {
            params["border"] = json!(kind);
        }
        set_sheet(app, sheet.id, params);
    }
    let template = tr!("ui.drawing_panel.template");
    ui.add_enabled_ui(false, |ui| choice(ui, template, 0, &[none]));
    ui_kit::below_row_control(ui, template, ui.available_width(), |ui| {
        settings_note(ui, "ui.drawing_settings.template_help");
    });
    next_sheet_section(ui, "ui.drawing_panel.annotation");
    let labels = end_style_labels();
    let current = sheet.terminator.unwrap_or_default();
    let mut ends = None;
    ui_kit::row(ui, tr!("ui.drawing_panel.line_ends"), |ui| {
        let shown = EndStyle::ALL.iter().position(|style| *style == current).and_then(|at| labels.get(at)).copied().unwrap_or_default();
        ui_kit::dropdown_menu(ui, "drawing_sheet_line_ends", shown, |ui| {
            for (style, label) in EndStyle::ALL.into_iter().zip(labels) {
                if ui_kit::list_picker(ui, &format!("drawing_sheet_line_ends_{}", style.name()), label, style == current).clicked() {
                    if style != current {
                        ends = Some(style);
                    }
                    ui.close();
                }
            }
        });
    });
    if let Some(style) = ends {
        // A filled arrow is what a sheet without a choice draws, so it is saved as none.
        change_sheet(app, sheet.id, "terminator", if style == EndStyle::default() { Value::Null } else { json!(style.name()) });
    }
    next_sheet_section(ui, "ui.drawing_panel.counting");
    let mut count = !sheet.excluded.count;
    if ui_kit::checkbox(ui, tr!("ui.drawing_panel.count_sheet"), &mut count).changed() {
        change_sheet(app, sheet.id, "excluded", json!({"count": !count}));
    }
    let mut print = !sheet.excluded.print;
    if ui_kit::checkbox(ui, tr!("ui.drawing_panel.print_sheet"), &mut print).changed() {
        change_sheet(app, sheet.id, "excluded", json!({"print": !print}));
    }
}

/// `text` cut to at most `most` bytes, at a character's edge, so a pasted name can't make Apply refuse.
fn clip_to_bytes(text: &mut String, most: usize) {
    if text.len() > most {
        let end = (0..=most).rev().find(|&at| text.is_char_boundary(at)).unwrap_or_default();
        text.truncate(end);
    }
}

/// What each number field here reads `typed` as, for `typed_number_tests`.
#[cfg(test)]
pub(super) fn typed_numbers(typed: &str) -> Vec<(&'static str, Option<f64>)> {
    let paper = PaperChoice { size: None, orientation: 0, short: typed.into(), long: typed.into() }.selected();
    let [short, long] = match paper.map(|paper| paper.size) {
        Some(SheetSize::Custom { sides_mm: [short, long] }) => [Some(short), Some(long)],
        _ => [None, None],
    };
    vec![
        ("offset", offset_mm(typed)),
        ("sheet's short side", short),
        ("sheet's long side", long),
        ("picture resolution", picture_dpi(typed)),
        ("automatic marks' limit", mark_limit(typed)),
        ("tolerance", tolerance_number(typed, "mm")),
    ]
}

/// What a view's Scale field reads `typed` as, for `typed_number_tests`.
#[cfg(test)]
pub(super) fn typed_view_scale(typed: &str) -> Option<Scale> {
    let shown = ViewScale { drawn: Scale::new(1.0, 1.0).ok()?, own: true, sheet: None };
    serde_json::from_value(shown.change(typed)??).ok()
}
