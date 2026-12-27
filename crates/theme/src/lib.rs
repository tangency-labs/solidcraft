//! SolidCraft's token contract: every colour and size a UI component draws with ([`Tokens`]), SolidCraft's light and
//! dark values written in code (a dark theme, the default, a blue-grey in the spirit of desktop CAD tools, viewport
//! #2e3440, and a light one), colour vision modes, tab accents, and the per-thread and per-context theme state a host
//! sets. With nothing set, components draw with the built-in dark tokens. It holds no data files and knows no theme
//! file format: a host's theme system resolves its own palettes and hands them over ([`set_custom`],
//! [`scoped_panel_tokens`], [`set_published`]).
// Display only: drawing, colour and interaction maths that never reaches a design, so the
// platform's libm is fine here (the workspace bans it elsewhere, #13866).
#![allow(clippy::disallowed_methods)]

use std::cell::Cell;

mod accent;
mod palettes;

pub use accent::{AccentRecipe, Reach, describe as describe_accent, keep_off_error, max_chroma, oklch, solve as solve_accent, to_oklch};
pub use palettes::icon_strokes;

use egui::{Color32, Stroke};
use serde::{Deserialize, Serialize};
use solidcraft_color::{AnalysisColors, KernelKindColors};

/// Expanded Wide hosts compose controls and content in one total row below
/// this logical height. Independent of pixel density and user UI scaling.
pub const PANEL_INLINE_MAX_HEIGHT: f32 = 88.0;

thread_local! {
    /// Theme state belongs to the UI thread drawing the frame. Concurrent app/test renderers
    /// must not change one another's palette while a frame or icon texture is being built.
    static DARK: Cell<bool> = const { Cell::new(true) };
    /// The colour vision mode, per thread. Each app
    /// sets it from its own preferences at the start of every frame (in its frame logic), on the
    /// thread that draws it. Tests run many apps side by side on their own threads in one process:
    /// with one global, a test in a mode changed the colours under another one
    /// (`hover_stays_off_during_spin_and_animated_views` failed that way). No worker thread reads
    /// it: the preview thread is handed its colours (`preview::Colors`) and thumbnails are drawn by
    /// the engine in the model's colours, so a new thread starts Off and stays Off.
    static VISION: Cell<ColorVision> = const { Cell::new(ColorVision::Off) };
    /// The palette of a theme file (`theme_files`) in place of the built-in one of its base
    /// (dark or light), per thread like the rest. `None`: the built-in palettes.
    static CUSTOM: Cell<Option<Custom>> = const { Cell::new(None) };
    /// Paint-only panel palette. It never changes authored theme state or cache generations.
    static PANEL_TOKENS: Cell<Option<Tokens>> = const { Cell::new(None) };
    static CUSTOM_GENERATION: Cell<u64> = const { Cell::new(0) };
    /// The application bar's logo in the theme's accent instead of its own logo colours
    /// (Preferences › Interface › Logo), per thread like the rest.
    static LOGO_ACCENT: Cell<bool> = const { Cell::new(false) };
    /// The 3D view's own dark or light when Preferences give it one ([`ViewportTheme`], #4146),
    /// per thread like the rest. `None`: the view is as dark as the window.
    static VIEWPORT_DARK: Cell<Option<bool>> = const { Cell::new(None) };
    /// The 3D view's background when Preferences give it one (#7688, #9230), per thread like the
    /// rest. `None`: the theme's gradient.
    static VIEWPORT_BACKGROUND: Cell<Option<ViewBackground>> = const { Cell::new(None) };
    /// The 3D view is in its classic look ([`set_classic_view`]).
    static CLASSIC_VIEW: Cell<bool> = const { Cell::new(false) };
    /// The last published frame, guarded by every palette input so another app/context cannot
    /// reuse it after changing the thread's theme. Resolution/fade state lives in that context.
    static PUBLISHED: Cell<Option<PublishedTab>> = const { Cell::new(None) };
}

/// Every input of the thread's theme state: a palette resolved under one is stale under another.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Environment {
    pub dark: bool,
    pub vision: ColorVision,
    pub custom_generation: u64,
    pub logo: bool,
    pub viewport: Option<bool>,
    pub background: Option<ViewBackground>,
    pub classic: bool,
}

impl Environment {
    /// The thread's theme state now.
    pub fn current() -> Self {
        Self {
            dark: is_dark(),
            vision: vision(),
            custom_generation: CUSTOM_GENERATION.get(),
            logo: LOGO_ACCENT.get(),
            viewport: VIEWPORT_DARK.get(),
            background: viewport_background(),
            classic: CLASSIC_VIEW.get(),
        }
    }

    /// A window palette with this state's logo accent and colour vision mode on top.
    pub fn window(self, tokens: Tokens) -> Tokens {
        let tokens = if self.logo { tokens.with_accent_logo() } else { tokens };
        tokens.with_vision(self.dark, self.vision)
    }
}

/// A frame's published tab palette ([`set_published`]): what [`Tokens::get`] and [`Tokens::view`] return while the theme
/// state it was made in ([`Environment`]) holds.
#[derive(Clone, Copy)]
pub struct PublishedTab {
    /// The theme state the palettes were resolved in.
    pub environment: Environment,
    /// The window's tokens, with the tab's surfaces.
    pub tokens: Tokens,
    /// The tokens drawn straight onto the 3D view.
    pub view: Tokens,
    /// Whether the theme gives its tabs surfaces of their own ([`tab_surfaces_enabled`]).
    pub tab_surfaces: bool,
}

/// The surfaces a tab may give a colour of its own: the panel and the 3D view's background.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Surfaces {
    pub panel: Color32,
    pub top: Color32,
    pub bottom: Color32,
}

impl Surfaces {
    pub fn of(t: Tokens) -> Self {
        Self { panel: t.panel, top: t.viewport_top, bottom: t.viewport_bottom }
    }

    pub fn apply(self, t: &mut Tokens) {
        t.panel = self.panel;
        t.viewport_top = self.top;
        t.viewport_bottom = self.bottom;
    }

    pub fn blend(self, to: Self, progress: f32) -> Self {
        // Return endpoints verbatim, including premultiplied alpha and byte rounding.
        if progress <= 0.0 {
            return self;
        }
        if progress >= 1.0 {
            return to;
        }
        let eased = panel_motion_ease(progress);
        Self {
            panel: oklab_blend(self.panel, to.panel, eased),
            top: oklab_blend(self.top, to.top, eased),
            bottom: oklab_blend(self.bottom, to.bottom, eased),
        }
    }
}

/// Interpolate unassociated sRGB in Oklab; alpha stays independent and is premultiplied once
/// by Color32 on output. This avoids dark fringes when an opacity provider is also enabled.
fn oklab_blend(from: Color32, to: Color32, fraction: f32) -> Color32 {
    let lab = |color: Color32| {
        let [r, g, b, a] = color.to_srgba_unmultiplied();
        let decode = solidcraft_color::srgb::decode8;
        let (r, g, b) = (decode(r), decode(g), decode(b));
        let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
        let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
        let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
        [
            0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
            1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
            0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
            f64::from(a),
        ]
    };
    let (a, b) = (lab(from), lab(to));
    let mix = |i: usize| a[i] + (b[i] - a[i]) * f64::from(fraction);
    let (light, a, b) = (mix(0), mix(1), mix(2));
    let l = (light + 0.3963377774 * a + 0.2158037573 * b).powi(3);
    let m = (light - 0.1055613458 * a - 0.0638541728 * b).powi(3);
    let s = (light - 0.0894841775 * a - 1.2914855480 * b).powi(3);
    let encode = |linear: f64| {
        let linear = linear.clamp(0.0, 1.0);
        let srgb = if linear <= 0.0031308 { 12.92 * linear } else { 1.055 * linear.powf(1.0 / 2.4) - 0.055 };
        (srgb * 255.0).round() as u8
    };
    Color32::from_rgba_unmultiplied(
        encode(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s),
        encode(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s),
        encode(-0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s),
        mix(3).round() as u8,
    )
}

/// A fade of the tab surfaces from one tab's to another's, `seconds` long from `start` (egui's input time).
#[derive(Clone, Copy)]
pub struct Fade {
    pub from: Surfaces,
    pub to: Surfaces,
    pub start: f64,
    pub seconds: f64,
}

impl Fade {
    /// The surfaces shown at `now`, and whether the fade still runs.
    pub fn sample(self, now: f64) -> (Surfaces, bool) {
        if !now.is_finite() || self.seconds <= 0.0 {
            return (self.to, false);
        }
        let progress = ((now - self.start) / self.seconds).clamp(0.0, 1.0) as f32;
        (self.from.blend(self.to, progress), progress < 1.0)
    }
}

/// Three structural border levels plus independent content and control outlines.
/// Focus, selection, status, artwork and CAD geometry do not use these roles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BorderRole {
    Primary,
    Secondary,
    Tertiary,
    Container,
    Control,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Borders {
    pub primary: Option<Stroke>,
    pub secondary: Option<Stroke>,
    /// Pattern for secondary section rules; solid preserves existing themes.
    pub secondary_dotted: bool,
    pub tertiary: Option<Stroke>,
    /// Solid outlines for nested previews, information wells and shortcut keycaps.
    pub container: Option<Stroke>,
    pub control: Option<Stroke>,
    pub primary_inset: Option<InsetBorder>,
    /// Optional directional chrome. Absent themes keep their flat strokes.
    pub bevel: Option<Bevel>,
}

/// Two directional edge bands, shared by raised chrome and recessed editors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bevel {
    pub width: f32,
    pub highlight: Color32,
    pub light: Color32,
    pub shadow: Color32,
    pub dark_shadow: Color32,
}

impl Bevel {
    /// Draw inside existing geometry; no extra input targets or layout allocation.
    pub fn paint(self, painter: &egui::Painter, rect: egui::Rect, radius: impl Into<egui::CornerRadius>, recessed: bool, enabled: bool) {
        if !rect.is_finite() || self.width <= 0.0 || !self.width.is_finite() || rect.width().min(rect.height()) <= self.width * 4.0 {
            return;
        }
        let radius = radius.into();
        let bands = if recessed {
            [(self.shadow, self.highlight), (self.dark_shadow, self.light)]
        } else {
            [(self.highlight, self.dark_shadow), (self.light, self.shadow)]
        };
        for (index, (upper, lower)) in bands.into_iter().enumerate() {
            let inset = (index as f32 + 0.5) * self.width;
            let edge = rect.shrink(inset);
            let mut rounding: egui::epaint::CornerRadiusF32 = radius.into();
            rounding -= inset;
            let mut path = Vec::new();
            egui::epaint::tessellator::path::rounded_rectangle(&mut path, egui::epaint::RoundedRect::new(edge, rounding));
            if let Some(first) = path.first().copied() {
                path.push(first);
            }
            for pair in path.windows(2) {
                if let Some((a, b)) = pair.first().zip(pair.get(1)) {
                    let middle = *a + (*b - *a) * 0.5;
                    let relative = (middle - edge.center()) / edge.size();
                    let color = if relative.x + relative.y < 0.0 { upper } else { lower };
                    let color = if enabled { color } else { color.gamma_multiply(0.45) };
                    painter.line_segment([*a, *b], Stroke::new(self.width, color));
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InsetBorder {
    pub stroke: Stroke,
    /// Clear distance from the inner edge of the primary stroke, in logical points.
    pub gap: f32,
}

impl Borders {
    pub const LEGACY: Self = Self {
        primary: None,
        secondary: None,
        secondary_dotted: false,
        tertiary: None,
        container: None,
        control: None,
        primary_inset: None,
        bevel: None,
    };

    pub fn stroke(self, role: BorderRole, fallback: Stroke) -> Stroke {
        match role {
            BorderRole::Primary => self.primary,
            BorderRole::Secondary => self.secondary,
            BorderRole::Tertiary => self.tertiary,
            BorderRole::Container => self.container,
            BorderRole::Control => self.control,
        }
        .unwrap_or(fallback)
    }
}

impl Tokens {
    /// Bevel themes use the editable surface colour independently of button faces.
    pub fn input_fill(&self) -> Color32 {
        if self.borders.bevel.is_some() { self.field } else { self.control_fill }
    }

    pub fn input_bevel(&self, ui: &egui::Ui, response: &egui::Response) {
        if let Some(bevel) = self.borders.bevel {
            bevel.paint(ui.painter(), response.rect.shrink(1.0), self.control_radius, true, response.enabled());
        }
    }

    pub fn button_bevel(&self, ui: &egui::Ui, response: &egui::Response, selected: bool) {
        self.button_bevel_with_radius(ui, response, selected, self.control_radius);
    }

    /// Compound controls supply the same corner geometry as their selected fill.
    pub fn button_bevel_with_radius(&self, ui: &egui::Ui, response: &egui::Response, selected: bool, radius: impl Into<egui::CornerRadius>) {
        if let Some(bevel) = self.borders.bevel {
            let pressed = response.enabled()
                && (response.is_pointer_button_down_on()
                    || (response.has_focus() && ui.input(|i| i.key_down(egui::Key::Space) || i.key_down(egui::Key::Enter))));
            bevel.paint(ui.painter(), response.rect, radius, selected || pressed, response.enabled());
        }
    }

    pub fn primary_border(&self, color: Color32) -> Stroke {
        self.borders.stroke(BorderRole::Primary, Stroke::new(1.0, color))
    }
    pub fn secondary_border(&self, color: Color32) -> Stroke {
        self.borders.stroke(BorderRole::Secondary, Stroke::new(1.0, color))
    }
    /// Secondary rules share a pattern as well as a stroke. Dot count is bounded for tiny widths.
    fn secondary_dots(&self, painter: &egui::Painter, path: &[egui::Pos2], stroke: Stroke) {
        if stroke.width <= 0.0 || path.iter().any(|p| !p.is_finite()) {
            return;
        }
        let length: f32 = path.windows(2).map(|pair| pair.first().zip(pair.get(1)).map_or(0.0, |(a, b)| a.distance(*b))).sum();
        if !length.is_finite() {
            return;
        }
        let spacing = (stroke.width * 3.0).max(3.0).max(length / 4096.0);
        painter.extend(egui::Shape::dotted_line(path, stroke.color, spacing, stroke.width * 0.5));
    }

    pub fn secondary_line(&self, painter: &egui::Painter, points: [egui::Pos2; 2], color: Color32) {
        let stroke = self.secondary_border(color);
        if self.borders.secondary_dotted {
            self.secondary_dots(painter, &points, stroke);
        } else {
            painter.line_segment(points, stroke);
        }
    }

    pub fn secondary_hline(&self, painter: &egui::Painter, range: impl Into<egui::emath::Rangef>, y: f32, color: Color32) {
        let range = range.into();
        self.secondary_line(painter, [egui::pos2(range.min, y), egui::pos2(range.max, y)], color);
    }

    pub fn secondary_vline(&self, painter: &egui::Painter, x: f32, range: impl Into<egui::emath::Rangef>, color: Color32) {
        let range = range.into();
        self.secondary_line(painter, [egui::pos2(x, range.min), egui::pos2(x, range.max)], color);
    }

    /// Enclosures stay solid independently of the section-divider pattern.
    pub fn container_rect(&self, painter: &egui::Painter, rect: egui::Rect, radius: impl Into<egui::CornerRadius>, fill: Color32, color: Color32) {
        let radius = radius.into();
        painter.rect(rect, radius, fill, self.container_border(color), egui::StrokeKind::Inside);
        if let Some(bevel) = self.borders.bevel {
            bevel.paint(painter, rect, radius, false, true);
        }
    }

    pub fn container_border(&self, color: Color32) -> Stroke {
        self.borders.stroke(BorderRole::Container, Stroke::new(1.0, color))
    }

    pub fn tertiary_border(&self, color: Color32) -> Stroke {
        self.borders.stroke(BorderRole::Tertiary, Stroke::new(1.0, color))
    }
    pub fn control_border_stroke(&self, color: Color32) -> Stroke {
        self.borders.stroke(BorderRole::Control, Stroke::new(1.0, color))
    }
}

/// A theme file's palette and whether it is dark.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Custom {
    pub dark: bool,
    pub tokens: Tokens,
}

/// Use a theme file's palette for its base, or the built-in palettes (`None`). Returns whether
/// that changed anything (the visuals follow on the next [`apply`]). This sets tokens only: a host with an icon
/// renderer sets that renderer's palette with it (SolidCraft: `theme::set_file_palette`).
pub fn set_custom(custom: Option<Custom>) -> bool {
    let changed = CUSTOM.with(|c| c.replace(custom) != custom);
    if changed {
        CUSTOM_GENERATION.with(|generation| generation.set(generation.get().wrapping_add(1)));
    }
    changed
}

/// Draw the logo in the theme's accent (`true`) or its own logo colours. Returns whether that
/// changed anything (the visuals follow on the next [`apply`]).
pub fn set_logo_accent(on: bool) -> bool {
    LOGO_ACCENT.with(|c| c.replace(on) != on)
}

/// `#rrggbb` as an opaque accent; anything else (an empty preference: the theme's) is `None`.
pub fn parse_accent(s: &str) -> Option<Color32> {
    let hex = s.trim().strip_prefix('#').filter(|h| h.len() == 6)?;
    let ([r, g, b], _) = solidcraft_color::hex::parse_digits(hex)?;
    Some(Color32::from_rgb(r, g, b))
}

/// The File view's unset colours follow the theme's panel, border, accent and text, not its base's (#4868).
pub fn file_view_from_theme(t: &mut Tokens, dark: bool, set: impl Fn(&str) -> bool) {
    let fallback = t.text;
    let best = |inks: &[Color32], fills: &[Color32]| {
        let worst = |ink: Color32| fills.iter().map(|f| contrast_ratio(ink, *f)).fold(f64::INFINITY, f64::min);
        inks.iter().copied().max_by(|a, b| worst(*a).total_cmp(&worst(*b))).unwrap_or(fallback)
    };
    if !set("file_background") {
        t.file_background = t.panel;
    }
    if !set("file_surface") {
        t.file_surface = t.dialog_bg;
    }
    if !set("file_border") {
        t.file_border = t.border;
    }
    let inks = [t.on_accent, t.text, t.panel, t.app_bar, t.form_ink];
    let (rail_set, hover_set) = (set("file_rail"), set("file_rail_hover"));
    if !rail_set {
        // Deepened toward the theme's darkest colour as the built-in palettes do (Dark's rail ~0.55, Light's ~0.85).
        let (toward, k) = if dark { (t.app_bar, 0.45) } else { (t.text, 0.15) };
        t.file_rail = t.accent.lerp_to_gamma(toward, k);
    }
    if !hover_set {
        t.file_rail_hover = t.file_rail.lerp_to_gamma(t.accent, 0.25);
    }
    if !set("file_rail_ink") {
        t.file_rail_ink = best(&inks, &[t.file_rail, t.file_rail_hover]);
    }
    // A rail still too mid-toned for any ink goes further from the ink until the ink reads.
    let away = best(&inks, &[t.file_rail_ink]);
    for _ in 0..10 {
        let reads = |fill: Color32| contrast_ratio(t.file_rail_ink, fill) >= 4.5;
        if (rail_set || reads(t.file_rail)) && (hover_set || reads(t.file_rail_hover)) {
            break;
        }
        if !rail_set {
            t.file_rail = t.file_rail.lerp_to_gamma(away, 0.1);
        }
        if !hover_set {
            t.file_rail_hover = t.file_rail_hover.lerp_to_gamma(away, 0.1);
        }
    }
    if !set("file_primary") {
        t.file_primary = t.accent_soft;
    }
    if !set("file_primary_border") {
        t.file_primary_border = t.accent;
    }
    if !set("file_primary_ink") {
        t.file_primary_ink = best(&[t.accent, t.text, t.on_accent], &[t.file_primary, t.file_background]);
    }
    if !set("file_dim") {
        // Dim where dim text still reads on the page and the cards, else the plain text colour.
        let on = [t.file_surface, t.file_background];
        t.file_dim = if on.iter().all(|f| contrast_ratio(t.text_dim, *f) >= 4.5) { t.text_dim } else { best(&[t.text, t.form_ink], &on) };
    }
}

/// The theme file palette [`set_custom`] last set on this thread.
pub fn custom() -> Option<Custom> {
    CUSTOM.get()
}

/// Draw with `tokens` as the theme's palette for the current base until the returned guard drops, which restores the
/// previous one, even when a test's assertion fails. Like [`set_custom`] it sets tokens only, not a host's icon
/// palette (SolidCraft: `theme::scoped_file`).
pub fn scoped_tokens(tokens: Tokens) -> impl Drop {
    struct Restore(Option<Custom>);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_custom(self.0);
        }
    }
    let restore = Restore(CUSTOM.get());
    set_custom(Some(Custom { dark: is_dark(), tokens }));
    restore
}

/// Temporarily bind a panel's paint palette without publishing a theme change.
///
/// `Tokens::get_in` returns these tokens first until the returned guard drops, which restores
/// the previous override. A host uses it to draw any component in another palette or accent
/// (for example another workspace's) without editing the component.
pub fn scoped_panel_tokens(tokens: Tokens) -> impl Drop {
    struct Restore {
        previous: Option<Tokens>,
        // The override belongs to this UI thread, so its guard must not move to another one.
        _thread: std::marker::PhantomData<std::rc::Rc<()>>,
    }
    impl Drop for Restore {
        fn drop(&mut self) {
            PANEL_TOKENS.set(self.previous);
        }
    }
    Restore { previous: PANEL_TOKENS.replace(Some(tokens)), _thread: std::marker::PhantomData }
}

/// A tab's selection colours. This is deliberately separate from the global widget style:
/// application chrome, checkboxes, status colours and dialog actions retain their own tokens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TabAccent {
    pub color: Color32,
    pub ink: Color32,
    pub soft: Color32,
}

/// One of the theme's accent ramps: a fill, a small-text ink and a selected-row tint in [`Tokens`],
/// named after its token slots. The host decides which ramp each of its tabs uses ([`TabTable`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AccentRamp {
    /// The main accent: `accent`, `selected_ink`, `accent_soft`.
    #[default]
    Main,
    /// `sketch_accent`, `sketch_ink`, `sketch_soft`.
    Sketch,
    /// `surface_fill`, `surface_ink`, `surface_soft`.
    Surface,
    /// `mesh_fill`, `mesh_ink`, `mesh_soft`.
    Mesh,
    /// `form_fill`, `form_tab_ink`, `form_soft`.
    Form,
    /// `sheet_fill`, `sheet_ink`, `sheet_soft`.
    Sheet,
    /// `render_fill`, `render_ink`, `render_soft`.
    Render,
}

impl AccentRamp {
    pub const ALL: [Self; 7] = [Self::Main, Self::Sketch, Self::Surface, Self::Mesh, Self::Form, Self::Sheet, Self::Render];

    /// The ramp's fill, ink and tint in `t`, before [`TabAccent::for_ramp`] protects the ink's contrast.
    fn slots(self, t: &Tokens) -> (Color32, Color32, Color32) {
        match self {
            Self::Main => (t.accent, t.selected_ink, t.accent_soft),
            Self::Sketch => (t.sketch_accent, t.sketch_ink, t.sketch_soft),
            Self::Surface => (t.surface_fill, t.surface_ink, t.surface_soft),
            Self::Mesh => (t.mesh_fill, t.mesh_ink, t.mesh_soft),
            Self::Form => (t.form_fill, t.form_tab_ink, t.form_soft),
            Self::Sheet => (t.sheet_fill, t.sheet_ink, t.sheet_soft),
            Self::Render => (t.render_fill, t.render_ink, t.render_soft),
        }
    }
}

/// How the host accents one of its tabs: the tab's name, its ramp, and the icon palette accent
/// (a ramp name of the host's icon set) of icons on a surface the tab accents; `None` keeps each
/// icon's own colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabStyle {
    pub name: &'static str,
    pub ramp: AccentRamp,
    pub icon_accent: Option<&'static str>,
}

/// A host's tabs and how each is accented. The host owns the table (usually a `const`) and
/// resolves its tabs' accents through it; a name it does not list takes [`AccentRamp::Main`]
/// and no icon accent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabTable(&'static [TabStyle]);

impl TabTable {
    pub const fn new(tabs: &'static [TabStyle]) -> Self {
        Self(tabs)
    }

    /// Every tab, in the host's order.
    pub fn tabs(&self) -> &'static [TabStyle] {
        self.0
    }

    /// Every tab's exact name, in the host's order.
    pub fn names(&self) -> impl ExactSizeIterator<Item = &'static str> + use<> {
        self.0.iter().map(|tab| tab.name)
    }

    pub fn get(&self, name: &str) -> Option<&'static TabStyle> {
        self.0.iter().find(|tab| tab.name == name)
    }

    pub fn contains(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    pub fn ramp(&self, name: &str) -> AccentRamp {
        self.get(name).map_or(AccentRamp::Main, |tab| tab.ramp)
    }

    pub fn icon_accent(&self, name: &str) -> Option<&'static str> {
        self.get(name).and_then(|tab| tab.icon_accent)
    }

    /// The selection colours of tab `name` in `t`.
    pub fn accent(&self, t: &Tokens, name: &str) -> TabAccent {
        TabAccent::for_ramp(t, self.ramp(name))
    }
}

/// The host's tab table, installed once per process ([`install_tabs`]).
static TABS: std::sync::OnceLock<TabTable> = std::sync::OnceLock::new();

/// Install the host's tab table, once per process, before the first frame and before any theme
/// file is read: theme files key their per-tab tables by these names. Installing the same table
/// again does nothing; a different one is ignored. Returns whether `table` is the installed one.
pub fn install_tabs(table: TabTable) -> bool {
    *TABS.get_or_init(|| table) == table
}

/// The installed tab table, or an empty one before [`install_tabs`].
pub fn installed_tabs() -> TabTable {
    TABS.get().copied().unwrap_or(TabTable::new(&[]))
}

/// WCAG contrast of two opaque sRGB colours.
pub fn contrast_ratio(a: Color32, b: Color32) -> f64 {
    let luminance = |c: Color32| {
        let linear = solidcraft_color::srgb::decode8;
        0.2126 * linear(c.r()) + 0.7152 * linear(c.g()) + 0.0722 * linear(c.b())
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `fill` moved toward black by `amount` (0 to 1), as a deepened fill's hover and press shades.
pub fn darkened(fill: Color32, amount: f32) -> Color32 {
    fill.lerp_to_gamma(Color32::BLACK, amount.clamp(0.0, 1.0))
}

/// `fill` deepened in steps of 0.02 toward black, at most 0.3, until `ink` reads on it at 4.5:1;
/// a pair that already reads keeps its fill. `None` when it would take more: the fill would no
/// longer look like the theme's accent, so the caller chooses the ink again instead.
pub fn deepened_for(ink: Color32, fill: Color32) -> Option<Color32> {
    (0..=15_u8).map(|step| darkened(fill, f32::from(step) * 0.02)).find(|deeper| contrast_ratio(ink, *deeper) >= 4.5)
}

/// Composite a translucent foreground over an opaque background in sRGB for contrast checks.
pub fn composite(fill: Color32, background: Color32) -> Color32 {
    let rgb = fill.to_srgba_unmultiplied();
    let a = f64::from(rgb[3]) / 255.0;
    let channel = |index: usize| (f64::from(rgb[index]) * a + f64::from(background[index]) * (1.0 - a)).round() as u8;
    Color32::from_rgb(channel(0), channel(1), channel(2))
}

pub fn panel_fallback_tokens(mut authored: Tokens) -> Tokens {
    // Bypass custom/published themes. These existing built-in pairs have their own
    // contrast tests. Copy only surface/ink roles to retain captured layout metrics.
    let known = if is_dark() { Tokens::dark() } else { Tokens::light() };
    authored.panel = known.file_background.to_opaque();
    authored.panel_header = authored.panel;
    authored.text = known.file_primary_ink;
    authored.form_ink = known.file_primary_ink;
    authored.dialog_label = known.file_primary_ink;
    authored.text_dim = known.file_dim;
    authored.form_dim = known.file_dim;
    authored
}

/// `ink` while it reads at 4.5:1 on every one of `fills`, taken as opaque; a translucent ink also
/// stays as authored. Otherwise the first colour that does read on the way from `ink` to
/// `primary`, so it keeps the theme's hue, or to white or black (trying both) when `primary` is
/// not readable either. A pair that can't be made to read keeps `ink`.
pub fn readable_ink(ink: Color32, primary: Color32, fills: &[Color32]) -> Color32 {
    let passes = |ink: Color32| fills.iter().all(|fill| contrast_ratio(ink, fill.to_opaque()) >= 4.5);
    let Some(first) = fills.first() else {
        return ink;
    };
    if ink.a() != 255 || passes(ink) {
        return ink;
    }
    // The nearer pole first; fills of different lightness may need the other one.
    let (pole, other) = if panel_luminance(first.to_opaque()) < 0.18 { (Color32::WHITE, Color32::BLACK) } else { (Color32::BLACK, Color32::WHITE) };
    let primary = if primary.a() == 255 && passes(primary) { primary } else { pole };
    // Walk toward the primary ink, then toward each pole, in small steps,
    // and keep the first colour that reads on every fill.
    for target in [primary, pole, other] {
        for step in 1..=64_u16 {
            let mix = |a: u8, b: u8| ((u16::from(a) * (64 - step) + u16::from(b) * step + 32) / 64) as u8;
            let candidate = Color32::from_rgb(mix(ink.r(), target.r()), mix(ink.g(), target.g()), mix(ink.b(), target.b()));
            if passes(candidate) {
                return candidate;
            }
        }
    }
    ink
}

/// Keep a theme's panel colours and lift only the canonical panel inks that miss
/// 4.5:1 on any of the given opaque `fills`. A failing ink moves toward the
/// theme's own primary text first, so it keeps the theme's hue, and toward
/// white or black (trying both) only when the primary text is not readable either. Inks
/// that already pass, and translucent inks, stay as authored; a pair that
/// still fails is left for [`panel_fallback_tokens`].
pub fn panel_readable_inks(mut tokens: Tokens, fills: &[Color32]) -> Tokens {
    let primary = tokens.text;
    let lift = |ink: Color32| readable_ink(ink, primary, fills);
    tokens.text = lift(tokens.text);
    tokens.text_dim = lift(tokens.text_dim);
    tokens.form_ink = lift(tokens.form_ink);
    tokens.form_dim = lift(tokens.form_dim);
    tokens.dialog_label = lift(tokens.dialog_label);
    tokens
}

/// Raise a captured panel fill to the first quantized alpha that protects all
/// canonical inks. None reports an authored pair that fails at full opacity.
pub fn panel_surface_fill(fill: Color32, tokens: &Tokens, requested: f32) -> Option<Color32> {
    let [r, g, b, _] = fill.to_srgba_unmultiplied();
    if !requested.is_finite() || !(0.0..=1.0).contains(&requested) || !panel_surface_readable(Color32::from_rgb(r, g, b), tokens) {
        return None;
    }
    // Each candidate is the renderer's exact quantized fill. Round upward so
    // effective alpha never undercuts the caller's requested opacity.
    for alpha in (requested * 255.0).ceil() as u8..=255 {
        let candidate = Color32::from_rgba_unmultiplied(r, g, b, alpha);
        if panel_surface_readable(candidate, tokens) {
            return Some(candidate);
        }
    }
    None
}

fn panel_luminance(color: Color32) -> f64 {
    let decode = solidcraft_color::srgb::decode8;
    0.2126 * decode(color.r()) + 0.7152 * decode(color.g()) + 0.0722 * decode(color.b())
}

pub fn panel_surface_readable(fill: Color32, tokens: &Tokens) -> bool {
    let (low, _) = panel_composite_bounds(fill, Color32::BLACK);
    let (_, high) = panel_composite_bounds(fill, Color32::WHITE);
    let (background_low, background_high) = (panel_luminance(low), panel_luminance(high));
    [tokens.text, tokens.text_dim, tokens.form_ink, tokens.form_dim, tokens.dialog_label].into_iter().all(|ink| {
        // RGBA inks remain authored. Conservative intervals include every possible
        // composited text luminance, including an interior contrast minimum.
        let ink_low = panel_luminance(panel_composite_bounds(ink, low).0);
        let ink_high = panel_luminance(panel_composite_bounds(ink, high).1);
        if ink_low <= background_high && ink_high >= background_low {
            false
        } else if ink_low > background_high {
            (ink_low + 0.05) / (background_high + 0.05) >= 4.5
        } else {
            (background_low + 0.05) / (ink_high + 0.05) >= 4.5
        }
    })
}

/// Enclose the actual stored-premultiplied source-over, without unpremultiplying
/// and rounding the source again. egui-wgpu's renderer uses One/OneMinusSrcAlpha;
/// its two WGSL entry points blend gamma codes or decoded premultiplied codes.
/// Include both framebuffer formats and the shader's <half-byte source dither,
/// then round outward to cover framebuffer quantization. This intentionally
/// overestimates uncertainty instead of promising threshold contrast falsely.
pub fn panel_composite_bounds(source: Color32, background: Color32) -> (Color32, Color32) {
    use solidcraft_color::srgb::{decode, encode};
    if source.a() == 255 {
        // Flat opaque integer colours survive the shader's <0.5-byte dither and
        // final nearest-byte conversion unchanged on either framebuffer format.
        return (source, source);
    }
    let remain = 1.0 - f64::from(source.a()) / 255.0;
    let channel = |source: u8, background: u8| {
        let source = f64::from(source);
        let background = f64::from(background);
        let low_source = (source - 0.5).max(0.0);
        let high_source = (source + 0.5).min(255.0);
        let gamma_low = low_source + background * remain;
        let gamma_high = high_source + background * remain;
        let linear_low = encode(decode(low_source / 255.0) + decode(background / 255.0) * remain) * 255.0;
        let linear_high = encode(decode(high_source / 255.0) + decode(background / 255.0) * remain) * 255.0;
        (gamma_low.min(linear_low).floor().clamp(0.0, 255.0) as u8, gamma_high.max(linear_high).ceil().clamp(0.0, 255.0) as u8)
    };
    let (r0, r1) = channel(source.r(), background.r());
    let (g0, g1) = channel(source.g(), background.g());
    let (b0, b1) = channel(source.b(), background.b());
    (Color32::from_rgb(r0, g0, b0), Color32::from_rgb(r1, g1, b1))
}

fn readable_fill(fill: Color32, inks: &[Color32], scale: f32) -> Color32 {
    let readable = |candidate| {
        [Color32::BLACK, Color32::WHITE].iter().all(|background| {
            let ground = composite(candidate, *background);
            inks.iter().all(|ink| contrast_ratio(composite(*ink, ground), ground) >= 4.5)
        })
    };
    // A sampled/retargeted colour that already reads must stay bit-exact, including alpha.
    if scale >= 1.0 && readable(fill) {
        return fill;
    }
    let [r, g, b, alpha] = fill.to_srgba_unmultiplied();
    let requested = (f32::from(alpha) * scale).round() as u8;
    // At most 256 cheap colour comparisons per changed role; no allocations, GPU or I/O.
    for a in requested..=255 {
        let candidate = Color32::from_rgba_unmultiplied(r, g, b, a);
        if readable(candidate) {
            return candidate;
        }
    }
    // An authored foreground may already fail at full opacity. Never alter that foreground;
    // full alpha gives it the strongest protection this option can supply.
    Color32::from_rgb(r, g, b)
}

impl TabAccent {
    /// The selection colours of `ramp` in `t`, with an ink that holds small-text contrast on the tint.
    pub fn for_ramp(t: &Tokens, ramp: AccentRamp) -> Self {
        let (color, ink, soft) = ramp.slots(t);
        let ink = if contrast_ratio(ink, soft) >= 4.5 {
            ink
        } else if contrast_ratio(color, soft) >= 4.5 {
            color
        } else if contrast_ratio(t.text, soft) >= 4.5 {
            t.text
        } else if contrast_ratio(Color32::BLACK, soft) >= contrast_ratio(Color32::WHITE, soft) {
            Color32::BLACK
        } else {
            Color32::WHITE
        };
        Self { color, ink, soft }
    }

    /// Small text on a tab's solid pill. Brighter fills need dark ink in either theme.
    pub fn on_fill(self, t: &Tokens) -> Color32 {
        if contrast_ratio(t.on_accent, self.color) >= 4.5 {
            t.on_accent
        } else if contrast_ratio(t.tab_on_fill_dark, self.color) >= 4.5 {
            t.tab_on_fill_dark
        } else if contrast_ratio(Color32::BLACK, self.color) >= contrast_ratio(Color32::WHITE, self.color) {
            Color32::BLACK
        } else {
            Color32::WHITE
        }
    }

    /// A tab's solid pill: its fill and label colour. The pill keeps the theme's on-accent ink
    /// when a slightly deeper fill lets it read (white on Dark's green rather than black on it);
    /// a fill too bright for that, such as a yellow, keeps its colour and takes [`Self::on_fill`].
    pub fn pill(self, t: &Tokens) -> (Color32, Color32) {
        match deepened_for(t.on_accent, self.color) {
            Some(fill) => (fill, t.on_accent),
            None => (self.color, self.on_fill(t)),
        }
    }

    pub fn current(ctx: &egui::Context) -> Self {
        ctx.data(|d| d.get_temp::<Self>(egui::Id::unique("sc_tab_accent"))).unwrap_or_else(|| Self::for_ramp(&Tokens::get(), AccentRamp::Main))
    }

    pub fn current_icon_accent(ctx: &egui::Context) -> Option<&'static str> {
        ctx.data(|d| d.get_temp::<Option<&'static str>>(egui::Id::unique("sc_tab_icon_accent"))).flatten()
    }

    /// Store this frame's accent in `ctx` ([`TabAccent::current`]) with the icon accent of the
    /// surface it accents ([`TabAccent::current_icon_accent`]). `focus` is the ramp a focused
    /// numeric editor takes instead of this accent (the host's open editing mode, if it has one),
    /// `tool_active` whether a tool or dialog is open; both only steer focus painting.
    pub fn set_current(self, icon_accent: Option<&'static str>, focus: Option<AccentRamp>, tool_active: bool, ctx: &egui::Context) {
        ctx.data_mut(|d| {
            d.insert_temp(egui::Id::unique("sc_tab_accent"), self);
            d.insert_temp(egui::Id::unique("sc_tab_icon_accent"), icon_accent);
            d.insert_temp(egui::Id::unique("sc_focus_ramp"), focus);
            d.insert_temp(egui::Id::unique("sc_tool_accent"), tool_active);
        });
    }

    /// Paint only the focused numeric editor, without changing sibling buttons or checkboxes.
    pub fn number_focus(ui: &egui::Ui, response: &egui::Response) {
        let active = ui.ctx().data(|d| d.get_temp::<bool>(egui::Id::unique("sc_tool_accent"))).unwrap_or(false);
        let t = Tokens::get();
        let color = Self::number_accent_color(ui);
        if active && response.has_focus() && color != t.accent {
            ui.painter().rect_stroke(response.rect, t.radius_sm, Stroke::new(1.0, color), egui::StrokeKind::Inside);
        }
    }

    /// The numeric field focus ink, for controls that own their entire border.
    pub fn number_focus_color(ui: &egui::Ui) -> Color32 {
        let active = ui.ctx().data(|d| d.get_temp::<bool>(egui::Id::unique("sc_tool_accent"))).unwrap_or(false);
        if !active {
            return ui.visuals().selection.stroke.color;
        }
        let color = Self::number_accent_color(ui);
        if color == Tokens::get().accent { ui.visuals().selection.stroke.color } else { color }
    }

    fn number_accent_color(ui: &egui::Ui) -> Color32 {
        let t = Tokens::get();
        let focus = ui.ctx().data(|d| d.get_temp::<Option<AccentRamp>>(egui::Id::unique("sc_focus_ramp"))).flatten();
        match focus {
            Some(ramp) => Self::for_ramp(&t, ramp).color,
            None => Self::current(ui.ctx()).color,
        }
    }
}

/// Is the dark theme on?
pub fn is_dark() -> bool {
    DARK.get()
}

/// Is the 3D view dark? As the window, unless Preferences give the view its own (#4146).
pub fn viewport_dark() -> bool {
    VIEWPORT_DARK.get().unwrap_or_else(is_dark)
}

/// The 3D view's background of the user's own (Preferences › Interface › Background): top to
/// bottom, with an optional colour halfway. Top and bottom alike are one colour (#7688), different
/// ones a gradient (#9230).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewBackground {
    pub top: [u8; 3],
    pub middle: Option<[u8; 3]>,
    pub bottom: [u8; 3],
}

impl ViewBackground {
    /// One colour over the whole view.
    pub fn flat(colour: [u8; 3]) -> Self {
        Self { top: colour, middle: None, bottom: colour }
    }
}

/// The 3D view's own background, or `None` for the theme's gradient (#7688, #9230).
pub fn viewport_background() -> Option<ViewBackground> {
    VIEWPORT_BACKGROUND.get()
}

/// Publish this frame's tab palettes, or forget them (`None`) when the host's theme changes.
pub fn set_published(published: Option<PublishedTab>) {
    PUBLISHED.set(published);
}

/// Whether the published theme opts into per-tab surfaces. Render's unauthored preview uses
/// this cached policy; it must retain its existing scene backplate when the option is absent/off.
pub fn tab_surfaces_enabled() -> bool {
    PUBLISHED.get().is_some_and(|p| p.environment == Environment::current() && p.tab_surfaces)
}

/// A kind of line on a drawing sheet that has its own screen colour (#18989): its place in
/// [`Tokens::paper_lines`] and [`Tokens::paper_dark_lines`]. The visible edges are the sheet's ink.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PaperLine {
    /// Hidden lines.
    Hidden,
    /// Centre lines and centre marks.
    Centre,
    /// Dimension lines, extension lines and arrows.
    Dimension,
    /// Dimension text.
    DimensionText,
    /// Note text, in the dimension text's colour (a note's leader takes the dimension lines').
    Note,
}

impl PaperLine {
    /// Every kind, in the order of the sets.
    pub const ALL: [PaperLine; 5] = [PaperLine::Hidden, PaperLine::Centre, PaperLine::Dimension, PaperLine::DimensionText, PaperLine::Note];

    /// Its place in a set ([`Tokens::paper_lines`]).
    pub const fn index(self) -> usize {
        self as usize
    }

    /// Whether it is text, which needs more contrast with its paper than a line (WCAG 1.4.3 and
    /// 1.4.11).
    pub const fn is_text(self) -> bool {
        matches!(self, PaperLine::DimensionText | PaperLine::Note)
    }
}

/// Colour vision modes (#778): a second set of values for the colours that carry a meaning, for
/// a weak or missing red (protan), green (deutan) or blue (tritan) sense. Not a filter: Off gives
/// back the theme's colours unchanged. Protan and Deutan share one red-green table, measured
/// clear for both (`colour_vision_tests`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorVision {
    #[default]
    Off,
    Protan,
    Deutan,
    Tritan,
}

impl ColorVision {
    pub const ALL: [ColorVision; 4] = [ColorVision::Off, ColorVision::Protan, ColorVision::Deutan, ColorVision::Tritan];

    /// The saved value (`ui.prefs` `color_vision`).
    pub fn id(self) -> &'static str {
        match self {
            ColorVision::Off => "off",
            ColorVision::Protan => "protan",
            ColorVision::Deutan => "deutan",
            ColorVision::Tritan => "tritan",
        }
    }

    pub fn from_id(id: &str) -> Option<ColorVision> {
        ColorVision::ALL.into_iter().find(|m| m.id() == id)
    }

    /// Its name in the Preferences (a message id).
    pub fn label_id(self) -> &'static str {
        match self {
            ColorVision::Off => "ui.colour_vision_off",
            ColorVision::Protan => "ui.colour_vision_protan",
            ColorVision::Deutan => "ui.colour_vision_deutan",
            ColorVision::Tritan => "ui.colour_vision_tritan",
        }
    }

    /// Who it is for, in one line (its tooltip; a message id).
    pub fn help_id(self) -> &'static str {
        match self {
            ColorVision::Off => "ui.colour_vision_off_tip",
            ColorVision::Protan => "ui.colour_vision_protan_tip",
            ColorVision::Deutan => "ui.colour_vision_deutan_tip",
            ColorVision::Tritan => "ui.colour_vision_tritan_tip",
        }
    }
}

/// From saved preferences: a value this version doesn't know (a later version's mode, a hand
/// edit) is Off rather than an error, which would lose every other saved preference with it.
/// `ui.prefs` refuses such a value before it gets here (`prefs::set`).
impl<'de> Deserialize<'de> for ColorVision {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = serde_json::Value::deserialize(d)?;
        Ok(v.as_str().and_then(ColorVision::from_id).unwrap_or_default())
    }
}

/// The colour vision mode on now (on this thread).
pub fn vision() -> ColorVision {
    VISION.with(Cell::get)
}

/// Switch the colour vision mode (the visuals follow on the next [`apply`]).
pub fn set_vision(mode: ColorVision) {
    VISION.with(|v| v.set(mode));
}

/// An sRGB colour given as 0..1 (the analysis colours), for drawing in the UI.
pub fn srgb(c: [f32; 3]) -> Color32 {
    let byte = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgb(byte(c[0]), byte(c[1]), byte(c[2]))
}

/// The Surface Types view's colour for the kind of face at `index` in the kernel's `FaceKind::ALL`
/// order, for drawing in the UI; `None` where the face keeps the body's colour (a plane).
#[must_use]
pub fn kernel_kind(colors: &KernelKindColors, index: usize) -> Option<Color32> {
    colors.of(index).map(|[r, g, b]| Color32::from_rgb(r, g, b))
}

/// Colours for native viewport markers and the agent pointer. Command artwork uses the SVG palette.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IconColors {
    pub highlight: Color32,
    pub agent: Color32,
    pub marker_halo: Color32,
}

/// Every colour and size the UI draws with. The colours drawn in the 3D view are listed again in
/// [`Tokens::with_viewport`], which takes them from the other side when the 3D view is set to the
/// other one's colours (#4146): a new colour drawn in the view goes in both.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tokens {
    /// User-assigned document labels: red, orange, green, blue, purple.
    pub library_highlights: [Color32; 5],
    /// Navigation chrome from the approved Navbar boards.
    pub nav_hover: Color32,
    pub nav_press: Color32,
    pub nav_dim: Color32,
    pub nav_viewport: Color32,
    pub nav_tip: Color32,
    pub nav_tip_ink: Color32,
    pub nav_tip_key_border: Color32,
    pub nav_field: Color32,

    /// Optional structural/control strokes. None retains each surface’s legacy styling.
    pub borders: Borders,
    /// File/start presentation, with explicit foreground/background pairs.
    pub file_dim: Color32,
    pub file_recovery_well: Color32,
    pub file_action_height: f32,
    pub file_back_height: f32,
    pub file_recovery_icon: f32,
    pub file_grid_gap: f32,
    pub file_background: Color32,
    pub file_surface: Color32,
    pub file_border: Color32,
    /// Neutral multiplication tint for File-view model thumbnails.
    pub file_image_tint: Color32,
    pub file_rail: Color32,
    pub file_rail_ink: Color32,
    pub file_rail_hover: Color32,
    pub file_primary: Color32,
    pub file_primary_ink: Color32,
    pub file_primary_border: Color32,
    pub file_recovery: Color32,
    pub file_recovery_ink: Color32,
    pub file_recovery_border: Color32,
    pub file_nav_width: f32,
    pub file_nav_height: f32,
    pub file_tile_height: f32,
    pub file_tile_icon: f32,
    pub file_recent_height: f32,
    pub file_sample_image_height: f32,
    pub file_content_inset_x: f32,
    pub file_content_inset_y: f32,
    pub file_section_gap: f32,
    pub font_start_title: f32,
    // Shared dimensions in logical pixels; identical in both themes.
    pub space_2: f32,
    pub space_3: f32,
    pub space_4: f32,
    pub space_6: f32,
    pub space_8: f32,
    pub space_10: f32,
    pub space_12: f32,
    pub space_14: f32,
    pub space_16: f32,
    pub space_24: f32,
    pub radius_sm: u8,
    pub radius_md: u8,
    pub radius_lg: u8,
    pub radius_xl: u8,
    pub font_badge: f32,
    pub font_micro: f32,
    pub font_panel: f32,
    pub font_small: f32,
    pub font_caption: f32,
    pub font_body: f32,
    pub font_label: f32,
    pub font_button: f32,
    pub font_heading: f32,
    /// Tiny world-axis triad letters.
    pub font_triad: f32,
    /// Bold letters on the navigation compass discs.
    pub font_compass: f32,
    /// Home section titles, home actions and update titles.
    pub font_subtitle: f32,
    /// Introductory text on the home page.
    pub font_intro: f32,
    /// Preferences page title, independent of dialog and article headings.
    pub font_page_heading: f32,
    /// Top-level headings in assistant Markdown.
    pub font_article_heading: f32,
    /// Application title in the About dialog.
    pub font_title: f32,
    /// Application name on the home page.
    pub font_display: f32,
    /// Height of dense form controls and rows.
    pub control_height: f32,
    /// Card text, hint, primary and validation colours.
    pub form_ink: Color32,
    pub form_dim: Color32,
    pub form_primary: Color32,
    /// Primary action fill; theme files without this token inherit `form_primary`.
    pub form_primary_fill: Color32,
    pub form_error: Color32,
    pub form_error_fill: Color32,
    /// Successful validation text and its badge surface.
    pub form_success: Color32,
    pub form_success_fill: Color32,
    /// Corner radius of dense form controls and actions.
    pub control_radius: u8,
    /// Width of the dense form label column.
    pub form_label_width: f32,
    /// Vertical gap between dense form rows.
    pub form_gap_y: f32,
    /// Height of the full-width dense form footer.
    pub form_footer_height: f32,
    /// Height of the dense form header.
    pub form_header_height: f32,
    /// Outer width of a dense feature card.
    pub form_card_width: f32,
    /// Size of the icon in a dense form header.
    pub form_icon_size: f32,
    /// Size of the dense form close button.
    pub form_close_size: f32,
    /// Text inset in controls and gap after the header icon.
    pub form_inset: f32,
    /// Inset of artwork inside a dense form icon button.
    pub form_icon_inset: f32,
    /// Size of the section disclosure chevron.
    pub form_section_icon_size: f32,
    /// Height of a dense form checkbox row.
    pub form_checkbox_height: f32,
    /// Minimum height of a dense form footer action.
    pub form_button_height: f32,
    /// Outer width of the sketch options card.
    pub sketch_palette_width: f32,
    /// Square creation-mode button size and radius.
    pub sketch_mode_size: f32,
    pub sketch_mode_radius: u8,
    pub sketch_mode_border: f32,
    /// Opacity of the sketch card and its selected accent tint.
    pub sketch_palette_alpha: f32,
    pub sketch_mode_tint: f32,
    /// Footer navigation icon size.
    pub sketch_footer_icon_size: f32,
    /// A T-spline cage point's weight ring radius at weight 1, on screen: weight 8 doubles it.
    pub weight_ring_radius: f32,
    /// Extra section heading letter spacing as a fraction of font size.
    pub font_section_tracking: f32,
    pub app_bar: Color32,
    /// Dividers between the application bar groups.
    pub app_bar_separator: Color32,
    pub toolbar: Color32,
    pub panel: Color32,
    pub panel_header: Color32,
    pub border: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    pub accent: Color32,
    pub accent_soft: Color32,
    pub sketch_accent: Color32,
    pub surface_accent: Color32,
    pub mesh_accent: Color32,
    pub form_accent: Color32,
    pub render_accent: Color32,
    /// Per-tab fills, small-text inks and selected-row tints. Sketch reuses sketch_accent.
    /// The other fill keys preserve the legacy *_accent values used by other surfaces.
    pub sketch_ink: Color32,
    pub sketch_soft: Color32,
    pub surface_fill: Color32,
    pub surface_ink: Color32,
    pub surface_soft: Color32,
    pub mesh_fill: Color32,
    pub mesh_ink: Color32,
    pub mesh_soft: Color32,
    pub form_fill: Color32,
    pub form_tab_ink: Color32,
    pub form_soft: Color32,
    pub sheet_fill: Color32,
    pub sheet_ink: Color32,
    pub sheet_soft: Color32,
    pub render_fill: Color32,
    pub render_ink: Color32,
    pub render_soft: Color32,
    /// Dark text for tab pills whose fill has insufficient contrast with on_accent.
    pub tab_on_fill_dark: Color32,
    /// Ink on accent-filled buttons and selection chips.
    pub on_accent: Color32,
    /// Agent status on the dark application bar, in either theme.
    pub agent_ok: Color32,
    pub agent_busy: Color32,
    pub error: Color32,
    pub warning: Color32,
    pub icon: Color32,
    pub timeline: Color32,
    pub hover: Color32,
    // ---- viewport selection feedback ----
    /// Selected face (shaded fill).
    pub sel_face: Color32,
    /// A face picked to be kept as drawn (Parting Draft's Keep undrafted, #12626): apart from
    /// the selection blue and from a preview's new (blue) and removed (red) surface, which it
    /// is shown with.
    pub sel_face_kept: Color32,
    /// Selected edge core and its lighter rim.
    pub sel_edge: Color32,
    pub sel_edge_rim: Color32,
    /// Hovered edge: dark core with a light halo.
    pub hover_edge: Color32,
    pub hover_edge_halo: Color32,
    /// A hovered edge in Fillet and Chamfer, whose edge input also takes faces (Preferences ›
    /// Graphics): a colour none of the model's edges have, so the edge a click takes stands out.
    pub hover_edge_lit: Color32,
    /// The outline of the feature that made the face under the pointer, with nothing running
    /// (Preferences › Graphics, #10912).
    pub hover_feature_edge: Color32,
    /// How much lighter a hovered face is (grey levels).
    pub hover_face_lift: u8,
    /// Selected profile fill and outline.
    pub sel_profile: Color32,
    pub sel_profile_edge: Color32,
    /// Hovered profile: faint tint and a bright outline.
    pub hover_profile: Color32,
    pub hover_profile_edge: Color32,
    /// A weld bead under the pointer, picked or being moved: a see-through yellow drawn over it.
    pub weld_lit: Color32,
    /// Selected vertex dot.
    pub sel_vertex: Color32,
    // ---- origin ----
    pub origin_plane: Color32,
    pub origin_plane_edge: Color32,
    pub origin_plane_hover: Color32,
    pub origin_point: Color32,
    /// The X, Y and Z colours, one set for every axis drawn (#976): the origin axes, the view
    /// triad, the navigator's triad, the Move gizmo, a 3D sketch point's triad, joint
    /// origins, measured distances along the axes and the headless picture's origin axes.
    pub axis_x: Color32,
    pub axis_y: Color32,
    pub axis_z: Color32,
    /// The principal axes of inertia the Properties window draws from the centre of mass, in the
    /// order it lists them: colours of their own, so they never read as X, Y and Z (#24488).
    pub principal_axis_1: Color32,
    pub principal_axis_2: Color32,
    pub principal_axis_3: Color32,
    /// Construction planes.
    pub construction_plane: Color32,
    /// Construction axes and points.
    pub construction_geom: Color32,
    // ---- bodies and live previews ----
    pub body: Color32,
    pub body_edge: Color32,
    /// Isoparm lines drawn on a surface: lighter than its edges, so they read as the surface's
    /// flow, not its boundary.
    pub isoparm: Color32,
    /// Command manipulators (direction arrows, handles).
    pub manipulator: Color32,
    /// Allowed assembly motion, separate from the selected face's blue.
    pub joint_manipulator: Color32,
    /// Assembly Move axis and centre, distinct from its draggable amber arrows.
    pub joint_axis: Color32,
    /// New surface in a feature preview.
    pub preview_add: Color32,
    /// The surface of a body a feature preview creates (New Body), apart from a join (#1805).
    pub preview_new: Color32,
    /// Proposed sketch geometry, distinct from blue selections.
    pub preview_sketch: Color32,
    /// Removed material in a feature preview (translucent).
    pub preview_cut: Color32,
    /// Navigator faces, outline and labels.
    pub navigator_face: Color32,
    pub navigator_border: Color32,
    pub navigator_text: Color32,
    /// Light blue hover fill, readable on the pale navigator in either theme.
    pub navigator_hover: Color32,
    // ---- viewport ----
    /// Viewport background (top and bottom of the gradient; equal for a flat fill).
    pub viewport_top: Color32,
    pub viewport_bottom: Color32,
    /// A colour halfway down the viewport's gradient, the user's own (#9230). Themes have none.
    pub viewport_middle: Option<Color32>,
    pub grid: Color32,
    pub grid_major: Color32,
    /// A whole selected body.
    pub body_selected: Color32,
    /// Sketch curves: under-constrained, fully constrained (and finished sketches).
    pub sketch: Color32,
    pub sketch_fixed: Color32,
    /// Wider rim beneath sketch curves to separate them from shaded faces.
    pub sketch_halo: Color32,
    /// Fixed (locked) sketch geometry.
    pub sketch_locked: Color32,
    /// The open sketch's curves and points that a failing constraint holds, and that
    /// constraint's glyph or dimension, while the constraints conflict (#7244). The error red by
    /// default; a theme file that sets `error` but not this key takes its `error`.
    pub sketch_conflict: Color32,
    /// Sketch dimensions: driving, driven (reference). Each theme gives them a colour of their
    /// own, apart from the sketch curves they measure (#7861).
    pub dimension: Color32,
    pub dimension_driven: Color32,
    /// Sketch points: fully constrained, free.
    pub sketch_point: Color32,
    pub sketch_point_free: Color32,
    /// Command dialogs: panel, border, and the filled selection chip.
    pub dialog_bg: Color32,
    pub dialog_border: Color32,
    pub chip: Color32,
    /// Inside of bodies cut by a section.
    pub section_cap: Color32,
    /// The section hatch's other colours by part, after `section_cap` (Preferences > Graphics >
    /// Section hatch): of its family and lightness, so a cut stays calm.
    pub section_hatch: [Color32; 2],
    /// Closed sketch profiles (translucent fill).
    pub profile_fill: Color32,
    /// Constraint glyph boxes.
    pub glyph_bg: Color32,
    pub glyph_edge: Color32,
    pub glyph_text: Color32,
    /// Chips drawn over the viewport (status, navigation bar, dimension labels).
    pub overlay: Color32,
    /// Rubber band of the shape being drawn.
    pub rubber_band: Color32,
    /// Light text on the application bar.
    pub app_bar_text: Color32,
    /// A hovered tab on the application bar (keeps `app_bar_text` readable).
    pub app_bar_hover: Color32,
    pub app_bar_hover_subtle: Color32,
    pub app_bar_hover_button: Color32,
    pub app_bar_hover_strong: Color32,
    /// The active document tab: a solid surface lifted from the bar.
    pub app_bar_tab_active: Color32,
    /// Dense feature dialogs: the body surface, the footer band, the dividers, input controls
    /// (fill and border), field labels, and the selected-element foreground and background.
    pub dialog_body: Color32,
    pub dialog_footer: Color32,
    pub dialog_rule: Color32,
    pub control_fill: Color32,
    pub control_border: Color32,
    pub dialog_label: Color32,
    pub selected_ink: Color32,
    pub selected_bg: Color32,
    /// Translucent nested content card, lifted from the dialog body.
    pub card_fill: Color32,
    /// Ground under every Preferences figure.
    pub figure_ground: Color32,
    /// Outlines and reference lines of Preferences figures.
    pub figure_line: Color32,
    /// Neutral light reflected by a model in a Preferences figure, independent of theme polarity.
    pub figure_highlight: Color32,
    /// Neutral shadow cast by a model in a Preferences figure, independent of theme polarity.
    pub figure_shadow: Color32,
    /// Top face of the Preferences figure box.
    pub figure_face_top: Color32,
    /// Left face of the Preferences figure box.
    pub figure_face_left: Color32,
    /// Right face of the Preferences figure box.
    pub figure_face_right: Color32,
    /// Paper, panels and pads drawn inside Preferences figures.
    pub figure_card: Color32,
    /// Fixed white label and highlight ink inside Preferences illustrations.
    pub figure_white: Color32,
    /// Fixed black hatch and shadow ink inside Preferences illustrations.
    pub figure_black: Color32,
    /// What a Preferences figure or selected card acts on.
    pub figure_accent: Color32,
    /// Reference point in a Preferences figure: pivot, origin, pointer.
    pub figure_reference: Color32,
    /// X axis in a Preferences figure.
    pub figure_axis_x: Color32,
    /// Y axis in a Preferences figure.
    pub figure_axis_y: Color32,
    /// Z axis in a Preferences figure.
    pub figure_axis_z: Color32,
    /// Done or fully constrained mark in a Preferences figure.
    pub figure_ok: Color32,
    /// Under-constrained sketch mark in a Preferences figure.
    pub figure_warn: Color32,
    /// Conflicting sketch geometry or state glyph in a Preferences figure.
    pub figure_conflict: Color32,
    /// Segmented control well and tint behind figures in Preferences.
    pub pref_well: Color32,
    /// Warning badge text and stroke in Preferences.
    pub pref_note: Color32,
    /// Warning badge fill in Preferences.
    pub pref_note_fill: Color32,
    /// Ink on a Preferences accent fill.
    pub pref_on_accent: Color32,
    /// Success badge text in Preferences.
    pub pref_ok: Color32,
    /// Success badge fill in Preferences.
    pub pref_ok_fill: Color32,
    /// Ink of a dimmed Preferences control.
    pub pref_disabled: Color32,
    /// Timeline items: normal and failed.
    pub timeline_item: Color32,
    pub timeline_item_error: Color32,
    pub timeline_marker: Color32,
    /// Button and field backgrounds on panels.
    pub field: Color32,
    // ---- box selection ----
    pub box_window: Color32,
    pub box_crossing: Color32,
    // ---- colours that came from the engine or were drawn in place ----
    /// Sketch curves the engine tags (`view::colors`): projected, lost link, construction,
    /// centerline.
    pub sketch_projected: Color32,
    pub sketch_lost: Color32,
    pub sketch_construction: Color32,
    pub sketch_centerline: Color32,
    /// The curves of a sketch group and its axis while the group is not fully constrained.
    pub sketch_group: Color32,
    /// The member face an Endplate Connector's Mating Surface bolts to, in the Edit Plate window.
    pub end_plate_mating: Color32,
    /// Sheet metal flat pattern: bend up, bend down.
    pub bend_up: Color32,
    pub bend_down: Color32,
    /// Screen paper and ink for the four drawing sheet appearances.
    pub paper_white: Color32,
    pub paper_ink: Color32,
    pub paper_blueprint: Color32,
    pub paper_blueprint_ink: Color32,
    pub paper_prussian_blue: Color32,
    pub paper_prussian_blue_ink: Color32,
    pub paper_dark: Color32,
    pub paper_dark_ink: Color32,
    /// Colours for each kind of line on a drawing sheet, beside its ink (which draws the visible
    /// edges), in [`PaperLine`] order (#18989): on a white sheet (also the print colours) and on a
    /// dark one. A blueprint or Prussian blue sheet keeps its one white ink, as a real blueprint
    /// does. Each colour stays apart from the others and from the ink for normal vision and for
    /// every colour vision mode, so no mode changes them, and reads on its paper (WCAG: 3:1 for a
    /// line, 4.5:1 for text). The line types still carry the meaning: a colour is extra help (D26
    /// of #13159). The values are [`solidcraft_color::SheetLines`], which the paper writers read too.
    pub paper_lines: [Color32; 5],
    pub paper_dark_lines: [Color32; 5],
    /// Interference: the clash fill, before its shading.
    pub interference: Color32,
    /// Curvature Comb: the envelope through the teeth tips (purple) and the teeth, the scaled
    /// normals (orange).
    pub comb_envelope: Color32,
    pub comb_teeth: Color32,
    /// Continuity Analysis seams, best to worst as `inspect.continuity` judges them: smooth (G2),
    /// tangent with a curvature jump (G1), a crease (G0) and a gap. Bluish green, blue, yellow
    /// and reddish purple stay apart in every colour vision mode, so no mode changes them.
    pub continuity: [Color32; 4],
    pub analysis: AnalysisColors,
    /// The Surface Types view (`inspect.surface_types`): each kind of face by the surface label the
    /// kernel stores it on, in the component colours' palette.
    pub kernel_kinds: KernelKindColors,
    pub icons: IconColors,
    /// The SolidCraft mark on the application bar: light, mid and dark faces (the gaps between
    /// them show the bar).
    pub logo: [Color32; 3],
}

impl Tokens {
    /// The ink for error text and symbols on `form_error_fill`: `form_error` where it reads there
    /// at 4.5:1, else that red moved toward the form's ink until it does (#30991).
    pub fn error_ink(&self) -> Color32 {
        self.error_ink_over(self.dialog_body)
    }

    /// Ink for the tinted error box over the surface that backs it.
    pub fn error_ink_over(&self, background: Color32) -> Color32 {
        readable_ink(self.form_error, self.form_ink, &[composite(self.form_error_fill, background.to_opaque())])
    }

    /// Error reports sit directly on the dialog body, without the tinted box.
    pub fn error_report_ink(&self) -> Color32 {
        self.error_report_ink_over(self.dialog_body)
    }

    /// [`Self::error_report_ink`] for error text painted straight on `background` instead.
    pub fn error_report_ink_over(&self, background: Color32) -> Color32 {
        readable_ink(self.form_error, self.form_ink, &[background])
    }

    /// Default for theme files that omit card_fill; built-in palettes retain their glass overlays.
    pub fn derived_card_fill(&self) -> Color32 {
        let [r, g, b, _] = self.form_ink.to_srgba_unmultiplied();
        let lift = (f32::from(r) + f32::from(g) + f32::from(b)) / 7650.0;
        self.dialog_body.lerp_to_gamma(self.form_ink, lift).gamma_multiply(0.6)
    }

    /// An expanded outline follows its fill, including a theme's deliberately square corners.
    pub fn outset_radius(radius: f32, outset: f32) -> f32 {
        if radius > 0.0 { radius + outset } else { 0.0 }
    }

    /// Subtle shell elevation, derived from the semantic application-bar colour.
    pub fn shell_shadow(self) -> egui::Shadow {
        egui::Shadow { offset: [0, self.space_2 as i8], blur: self.space_8 as u8, spread: 0, color: self.app_bar.gamma_multiply(0.18) }
    }

    /// The X, Y and Z axis colours, in that order.
    pub const fn axes(&self) -> [Color32; 3] {
        [self.axis_x, self.axis_y, self.axis_z]
    }

    /// Brighter tint of axis `axis` (0 = X, 1 = Y, 2 = Z) for a hovered or active Move triad
    /// handle (#23225): preserves the axis's own hue while increasing brightness, staying crisp on
    /// both dark and light viewports.
    pub fn axis_highlight(&self, axis: usize) -> Color32 {
        let base = self.axes()[axis.min(2)];
        let mut hsv = egui::ecolor::HsvaGamma::from(base);
        if panel_luminance(self.viewport_top) < 0.18 {
            // Dark viewport: lift brightness and tint slightly toward white so even full-value
            // primaries stand out clearly.
            hsv.v = (hsv.v + 0.25).min(1.0);
            hsv.s *= 0.86;
        } else {
            // Light viewport: raise brightness while preserving chroma for crisp contrast; soften
            // saturation only by the leftover boost when V reaches 1.0 so bright primaries still
            // visibly brighten without washing out.
            let boost = 0.16_f32;
            let gained = (1.0 - hsv.v).min(boost);
            hsv.v = (hsv.v + boost).min(1.0);
            let leftover = boost - gained;
            if leftover > 0.0 {
                hsv.s *= 1.0 - leftover * 0.85;
            }
        }
        Color32::from(hsv)
    }

    /// The principal axis colours, first to third.
    pub const fn principal_axes(&self) -> [Color32; 3] {
        [self.principal_axis_1, self.principal_axis_2, self.principal_axis_3]
    }

    /// The tokens of the current theme and colour vision mode, the colours drawn in the 3D view
    /// from the view's own dark or light ([`viewport_dark`]).
    pub fn get() -> Tokens {
        Tokens::get_in(vision())
    }

    /// [`Tokens::get`] in another colour vision mode: the Colour vision preference previews the
    /// mode being chosen before it is applied (#7152).
    pub fn get_in(mode: ColorVision) -> Tokens {
        if let Some(tokens) = PANEL_TOKENS.get() {
            return tokens;
        }
        if let Some(published) = PUBLISHED.get().filter(|p| p.environment == Environment::current()) {
            if mode == published.environment.vision {
                return published.tokens;
            }
            let mut tokens = Self::base_in(mode);
            Surfaces::of(published.tokens).apply(&mut tokens);
            return tokens;
        }
        Self::base_in(mode)
    }

    /// Unanimated colours for geometry cache keys: fading backgrounds must not rebuild bodies.
    pub fn base() -> Tokens {
        Self::base_in(vision())
    }

    fn base_in(mode: ColorVision) -> Tokens {
        let window = Tokens::themed(is_dark(), mode);
        let tokens = Tokens::viewport_own(mode).map_or(window, |view| window.with_viewport(view));
        tokens.with_background(viewport_background())
    }

    /// The tokens of the 3D view's side (#4146), for a window colour drawn straight onto the view
    /// with nothing behind it (a status line, a label or a warning beside the geometry), so it
    /// reads on the view's background. As [`Tokens::get`] unless the view has its own side.
    pub fn view() -> Tokens {
        if let Some(published) = PUBLISHED.get().filter(|p| p.environment == Environment::current()) {
            return published.view;
        }
        Tokens::viewport_own(vision()).unwrap_or_else(|| Tokens::themed(is_dark(), vision())).with_background(viewport_background())
    }

    /// The fill behind quiet text drawn straight onto the view, and the text's colour (#36534): the
    /// panel's colour with nothing let through, so the model's colour never matters, and the dim
    /// text. A theme whose dim text is too faint on its panel gets its plain text instead, or black
    /// or white, one of which reads on any colour.
    pub fn text_on_view(&self) -> (Color32, Color32) {
        let [r, g, b, _] = self.panel.to_srgba_unmultiplied();
        let fill = Color32::from_rgb(r, g, b);
        let reads = |ink: &Color32| contrast_ratio(composite(*ink, fill), fill) >= 4.5;
        (fill, [self.text_dim, self.text, Color32::BLACK].into_iter().find(reads).unwrap_or(Color32::WHITE))
    }

    pub fn protect_tab_panel(&mut self) {
        self.panel = readable_fill(self.panel, &[self.text, self.text_dim, self.form_ink, self.dialog_label], 1.0);
    }

    /// Scale only floating surface fill alpha, preserving full-opacity tokens exactly.
    /// Raise each fill's floor to protect text over both black and white viewport extremes.
    pub fn apply_panel_opacity(&mut self, percent: f32) {
        if !percent.is_finite() || percent >= 100.0 {
            return;
        }
        let scale = percent.clamp(40.0, 100.0) / 100.0;
        let body_inks = [self.text, self.form_ink, self.dialog_label];
        let all_inks = [self.text, self.form_ink, self.dialog_label, self.text_dim, self.form_dim];
        for fill in [
            &mut self.panel,
            &mut self.panel_header,
            &mut self.toolbar,
            &mut self.timeline,
            &mut self.dialog_bg,
            &mut self.dialog_body,
            &mut self.dialog_footer,
            &mut self.overlay,
        ] {
            let protected = readable_fill(*fill, &all_inks, scale);
            // Some authored dim inks cannot meet the target without an opaque fill.
            // Keep the existing primary-text floor in that case so opacity still works.
            *fill = if protected.a() < 255 { protected } else { readable_fill(*fill, &body_inks, scale) };
        }
        self.nav_tip = readable_fill(self.nav_tip, &[self.nav_tip_ink], scale);
    }

    /// Scale neutral backing colours before opacity protection; semantic ink stays authored.
    pub fn apply_surface_brightness(&mut self, percent: f32) {
        if !percent.is_finite() || percent == 100.0 {
            return;
        }
        let scale = percent.clamp(60.0, 120.0) / 100.0;
        let adjust = |color: &mut Color32| {
            let [r, g, b, a] = color.to_srgba_unmultiplied();
            if a > 0 {
                let channel = |v: u8| (f32::from(v) * scale).round().clamp(0.0, 255.0) as u8;
                *color = Color32::from_rgba_unmultiplied(channel(r), channel(g), channel(b), a);
            }
        };
        for color in [
            &mut self.panel,
            &mut self.panel_header,
            &mut self.toolbar,
            &mut self.timeline,
            &mut self.timeline_item,
            &mut self.dialog_bg,
            &mut self.dialog_body,
            &mut self.dialog_footer,
            &mut self.overlay,
            &mut self.field,
            &mut self.control_fill,
            &mut self.app_bar,
            &mut self.app_bar_tab_active,
            &mut self.nav_tip,
            &mut self.nav_field,
            &mut self.nav_viewport,
            &mut self.glyph_bg,
            &mut self.navigator_face,
            &mut self.viewport_top,
            &mut self.viewport_bottom,
            &mut self.grid,
            &mut self.grid_major,
            &mut self.border,
            &mut self.dialog_border,
            &mut self.dialog_rule,
            &mut self.control_border,
            &mut self.app_bar_separator,
            &mut self.nav_tip_key_border,
            &mut self.navigator_border,
            &mut self.file_background,
            &mut self.file_surface,
            &mut self.file_border,
            &mut self.file_recovery_well,
        ] {
            adjust(color);
        }
        for stroke in [
            &mut self.borders.primary,
            &mut self.borders.secondary,
            &mut self.borders.tertiary,
            &mut self.borders.container,
            &mut self.borders.control,
        ]
        .into_iter()
        .flatten()
        {
            adjust(&mut stroke.color);
        }
        if let Some(inset) = &mut self.borders.primary_inset {
            adjust(&mut inset.stroke.color);
        }
        if let Some(middle) = &mut self.viewport_middle {
            adjust(middle);
        }
    }

    /// These tokens with the 3D view's background the user's own: one flat colour (#7688) or a
    /// gradient, with or without a colour halfway (#9230). As they are for `None`.
    pub fn with_background(mut self, background: Option<ViewBackground>) -> Tokens {
        if let Some(ViewBackground { top: [r, g, b], middle, bottom: [r2, g2, b2] }) = background {
            self.viewport_top = Color32::from_rgb(r, g, b);
            self.viewport_middle = middle.map(|[r, g, b]| Color32::from_rgb(r, g, b));
            self.viewport_bottom = Color32::from_rgb(r2, g2, b2);
        }
        self
    }

    /// These tokens with the colours drawn in the 3D view taken from `view`: the background and
    /// grid, bodies, selection and hover, the origin and construction geometry, previews, sketches
    /// and their dimensions and glyphs, the navigator and triads, box selection and the
    /// analysis colours. The window keeps its own: panels, dialogs, menus, and the chips and cards
    /// over the view (`overlay` with its text, icons and borders).
    pub fn with_viewport(self, view: Tokens) -> Tokens {
        Tokens {
            sel_face: view.sel_face,
            sel_face_kept: view.sel_face_kept,
            sel_edge: view.sel_edge,
            sel_edge_rim: view.sel_edge_rim,
            hover_edge: view.hover_edge,
            hover_edge_halo: view.hover_edge_halo,
            hover_edge_lit: view.hover_edge_lit,
            hover_feature_edge: view.hover_feature_edge,
            hover_face_lift: view.hover_face_lift,
            sel_profile: view.sel_profile,
            sel_profile_edge: view.sel_profile_edge,
            hover_profile: view.hover_profile,
            hover_profile_edge: view.hover_profile_edge,
            weld_lit: view.weld_lit,
            sel_vertex: view.sel_vertex,
            origin_plane: view.origin_plane,
            origin_plane_edge: view.origin_plane_edge,
            origin_plane_hover: view.origin_plane_hover,
            origin_point: view.origin_point,
            axis_x: view.axis_x,
            axis_y: view.axis_y,
            axis_z: view.axis_z,
            principal_axis_1: view.principal_axis_1,
            principal_axis_2: view.principal_axis_2,
            principal_axis_3: view.principal_axis_3,
            construction_plane: view.construction_plane,
            construction_geom: view.construction_geom,
            body: view.body,
            body_edge: view.body_edge,
            isoparm: view.isoparm,
            manipulator: view.manipulator,
            joint_manipulator: view.joint_manipulator,
            joint_axis: view.joint_axis,
            preview_add: view.preview_add,
            preview_new: view.preview_new,
            preview_sketch: view.preview_sketch,
            preview_cut: view.preview_cut,
            navigator_face: view.navigator_face,
            navigator_border: view.navigator_border,
            navigator_text: view.navigator_text,
            navigator_hover: view.navigator_hover,
            viewport_top: view.viewport_top,
            viewport_middle: view.viewport_middle,
            viewport_bottom: view.viewport_bottom,
            grid: view.grid,
            grid_major: view.grid_major,
            body_selected: view.body_selected,
            sketch: view.sketch,
            sketch_fixed: view.sketch_fixed,
            sketch_locked: view.sketch_locked,
            sketch_conflict: view.sketch_conflict,
            dimension: view.dimension,
            dimension_driven: view.dimension_driven,
            sketch_point: view.sketch_point,
            sketch_point_free: view.sketch_point_free,
            section_cap: view.section_cap,
            section_hatch: view.section_hatch,
            profile_fill: view.profile_fill,
            glyph_bg: view.glyph_bg,
            glyph_edge: view.glyph_edge,
            glyph_text: view.glyph_text,
            rubber_band: view.rubber_band,
            box_window: view.box_window,
            box_crossing: view.box_crossing,
            sketch_projected: view.sketch_projected,
            sketch_lost: view.sketch_lost,
            sketch_construction: view.sketch_construction,
            sketch_centerline: view.sketch_centerline,
            sketch_group: view.sketch_group,
            bend_up: view.bend_up,
            bend_down: view.bend_down,
            interference: view.interference,
            comb_envelope: view.comb_envelope,
            comb_teeth: view.comb_teeth,
            continuity: view.continuity,
            analysis: view.analysis,
            kernel_kinds: view.kernel_kinds,
            ..self
        }
    }

    /// The colours of the 3D view's own Light or Dark when Preferences give it one ([`set_viewport_dark`], #4146):
    /// the built-in Light or Dark theme's whatever theme the window uses, so Dark on a dark theme file still shows
    /// the built-in Dark view. `None`: the view is drawn with the window's own tokens.
    pub fn viewport_own(mode: ColorVision) -> Option<Tokens> {
        VIEWPORT_DARK.get().map(|dark| {
            let t = if dark { Tokens::dark() } else { Tokens::light() }.with_classic_view(dark);
            let t = if LOGO_ACCENT.get() { t.with_accent_logo() } else { t };
            t.with_vision(dark, mode)
        })
    }

    /// The body and sketch colours the dark theme had before the clean studio look, where the view is
    /// in its classic look ([`set_classic_view`]). A theme file's own colours stay.
    fn with_classic_view(mut self, dark: bool) -> Tokens {
        if dark && CLASSIC_VIEW.get() {
            let now = Tokens::dark();
            let sketch = Color32::from_rgb(92, 150, 255);
            for (colour, own, classic) in [
                (&mut self.body, now.body, Color32::from_rgb(152, 156, 162)),
                (&mut self.sketch, now.sketch, sketch),
                (&mut self.sketch_point_free, now.sketch_point_free, sketch),
            ] {
                if *colour == own {
                    *colour = classic;
                }
            }
        }
        self
    }

    /// The tokens of a theme and colour vision mode: a theme file's palette when one is on for
    /// that base ([`set_custom`]), else the built-in one; the colour vision mode on top.
    pub fn themed(dark: bool, mode: ColorVision) -> Tokens {
        let custom = CUSTOM.get().filter(|c| c.dark == dark).map(|c| c.tokens);
        let t = custom.unwrap_or(if dark { Tokens::dark() } else { Tokens::light() }).with_classic_view(dark);
        let t = if LOGO_ACCENT.get() { t.with_accent_logo() } else { t };
        t.with_vision(dark, mode)
    }

    /// These tokens with `accent` in place of the theme's; the tabs' own accents (Sketch, Surface, …) stay the theme's.
    /// The icons' base ramp for an accent: lighter, the accent, darker.
    pub fn accent_ramp(accent: Color32) -> [Color32; 3] {
        let accent = accent.to_opaque();
        [accent.lerp_to_gamma(Color32::WHITE, 0.15), accent, accent.lerp_to_gamma(Color32::BLACK, 0.25)]
    }

    pub fn with_accent(self, accent: Color32, dark: bool) -> Tokens {
        self.with_accent_recipe(accent, dark, &AccentRecipe::default())
    }

    /// [`Tokens::with_accent`] derived by a theme's `recipe`, driving only the families in its `reach`.
    pub fn with_accent_recipe(self, accent: Color32, dark: bool, recipe: &AccentRecipe) -> Tokens {
        let original = self;
        let mut t = self;
        let accent = accent.to_opaque();
        // The panel behind a translucent theme's tint is the theme's own colour, unmultiplied.
        let panel = t.panel.to_opaque();
        let soft = recipe.soft.unwrap_or(if dark { 0.3 } else { 0.18 }).clamp(0.05, 0.5);
        t.accent = accent;
        t.accent_soft = panel.lerp_to_gamma(accent, soft);
        t.selected_bg = t.accent_soft;
        // Ink on the soft tint: the accent lifted (dark) or deepened (light) until it reads.
        let (toward, mut k) = if dark { (Color32::WHITE, 0.35) } else { (Color32::BLACK, 0.35) };
        t.selected_ink = accent.lerp_to_gamma(toward, k);
        while contrast_ratio(t.selected_ink, t.accent_soft) < recipe.text_floor.max(4.5) && k < 1.0 {
            k += 0.1;
            t.selected_ink = accent.lerp_to_gamma(toward, k.min(1.0));
        }
        t.on_accent = match recipe.dark_on_accent {
            Some(true) => Color32::BLACK,
            Some(false) => Color32::WHITE,
            None if contrast_ratio(Color32::BLACK, accent) >= contrast_ratio(Color32::WHITE, accent) => Color32::BLACK,
            None => Color32::WHITE,
        };
        if recipe.dark_on_accent.is_some() && contrast_ratio(t.on_accent, accent) < 4.5 {
            t.on_accent =
                if contrast_ratio(Color32::BLACK, accent) >= contrast_ratio(Color32::WHITE, accent) { Color32::BLACK } else { Color32::WHITE };
        }
        t.chip = accent;
        t.form_primary = accent;
        t.form_primary_fill = accent;
        t.sel_face = accent;
        t.sel_edge = accent;
        // The viewport's own manipulation colours follow the accent.
        t.manipulator = accent;
        t.joint_manipulator = accent;
        t.preview_add = accent;
        // The File view's rail and primary action follow the new accent, as they follow a theme's.
        file_view_from_theme(&mut t, dark, |k| {
            !matches!(k, "file_rail" | "file_rail_hover" | "file_rail_ink" | "file_primary" | "file_primary_ink" | "file_primary_border")
        });
        // A family a theme leaves out of the accent's reach keeps its own colours.
        let reach = recipe.reach;
        if !reach.has(Reach::CONTROLS) {
            (t.accent, t.accent_soft, t.selected_bg, t.selected_ink, t.on_accent) =
                (original.accent, original.accent_soft, original.selected_bg, original.selected_ink, original.on_accent);
            (t.chip, t.form_primary, t.form_primary_fill) = (original.chip, original.form_primary, original.form_primary_fill);
        }
        if !reach.has(Reach::SELECTION) {
            (t.sel_face, t.sel_edge) = (original.sel_face, original.sel_edge);
        }
        if !reach.has(Reach::VIEWPORT) {
            (t.manipulator, t.joint_manipulator, t.preview_add) = (original.manipulator, original.joint_manipulator, original.preview_add);
        }
        if !reach.has(Reach::FILE) {
            (t.file_rail, t.file_rail_hover, t.file_rail_ink) = (original.file_rail, original.file_rail_hover, original.file_rail_ink);
            (t.file_primary, t.file_primary_ink, t.file_primary_border) =
                (original.file_primary, original.file_primary_ink, original.file_primary_border);
        }
        t
    }

    /// These tokens with the logo's three faces in shades of the accent: lighter, the accent
    /// itself, darker (as the built-in logo's blues are).
    pub fn with_accent_logo(mut self) -> Tokens {
        let accent = self.accent.to_opaque();
        self.logo = [accent.lerp_to_gamma(Color32::WHITE, 0.22), accent, accent.lerp_to_gamma(Color32::BLACK, 0.2)];
        self
    }

    /// These tokens with a colour vision mode's values on top (the tables in `palettes.rs`); Off
    /// gives them back unchanged.
    pub fn with_vision(self, dark: bool, mode: ColorVision) -> Tokens {
        let mut t = match mode {
            ColorVision::Off => return self,
            ColorVision::Protan | ColorVision::Deutan => self.red_green(dark),
            ColorVision::Tritan => self.blue_yellow(dark),
        };
        // Figure axes carry the same X/Y/Z meanings as the viewport and its navigation triad.
        t.figure_axis_x = t.axis_x;
        t.figure_axis_y = t.axis_y;
        t.figure_axis_z = t.axis_z;
        // Match SketchState::ink: fully constrained, under constrained, and conflicting.
        t.figure_ok = t.sketch_fixed;
        t.figure_warn = t.sketch;
        t.figure_conflict = t.error;
        t
    }

    /// Fade idle navigator colours into the viewport while retaining opaque facets.
    pub fn navigator(self, active: bool) -> Tokens {
        if active {
            return self;
        }
        let mut t = self;
        t.navigator_face = t.navigator_face.lerp_to_gamma(t.viewport_top, 0.55);
        t.navigator_border = t.navigator_border.lerp_to_gamma(t.viewport_top, 0.55);
        t.navigator_text = t.navigator_text.lerp_to_gamma(t.viewport_top, 0.55);
        t.axis_x = t.axis_x.lerp_to_gamma(t.viewport_top, 0.55);
        t.axis_y = t.axis_y.lerp_to_gamma(t.viewport_top, 0.55);
        t.axis_z = t.axis_z.lerp_to_gamma(t.viewport_top, 0.55);
        t
    }
}

/// Switch themes (the visuals follow on the next [`apply`]).
pub fn set_dark(dark: bool) {
    DARK.set(dark);
}

/// Give the 3D view its own dark or light (#4146), or `None` to draw it as dark as the window.
pub fn set_viewport_dark(dark: Option<bool>) {
    VIEWPORT_DARK.set(dark);
}

/// Give the 3D view a background of its own (#7688, #9230), or `None` for the theme's gradient.
pub fn set_viewport_background(background: Option<ViewBackground>) {
    VIEWPORT_BACKGROUND.set(background);
}

/// Give the 3D view the dark theme's body and sketch colours of its classic look.
pub fn set_classic_view(classic: bool) {
    CLASSIC_VIEW.set(classic);
}

fn visuals(dark: bool) -> egui::Visuals {
    let t = Tokens::themed(dark, vision());
    let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.panel_fill = t.panel;
    v.window_fill = t.panel;
    v.window_stroke = t.primary_border(t.border);
    v.extreme_bg_color = t.field;
    v.faint_bg_color = t.panel_header;
    v.override_text_color = Some(t.text);
    v.widgets.inactive.weak_bg_fill = t.panel_header;
    v.widgets.inactive.bg_fill = t.panel_header;
    v.widgets.active.weak_bg_fill = t.accent_soft;
    v.selection.bg_fill = t.accent_soft;
    v.selection.stroke = Stroke::new(1.0, t.accent);
    v.widgets.noninteractive.bg_stroke = t.tertiary_border(t.border);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, t.text);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, t.text);
    v.widgets.hovered.weak_bg_fill = t.hover;
    v.widgets.hovered.bg_fill = t.hover;
    // egui uses the open-state fill for a movable window's active title bar.
    v.widgets.open.weak_bg_fill = t.panel_header;
    for state in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        state.bg_stroke = t.borders.stroke(BorderRole::Control, state.bg_stroke);
    }
    v.window_corner_radius = egui::CornerRadius::same(t.radius_md);
    v.menu_corner_radius = egui::CornerRadius::same(t.radius_md);
    // Keep the existing 2/3 point egui shapes under the default 4 point small token.
    // Set every interaction state so hovering or focusing cannot restore rounded corners.
    for widget in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.active, &mut v.widgets.open] {
        widget.corner_radius = egui::CornerRadius::same(t.radius_sm / 2);
    }
    v.widgets.hovered.corner_radius = egui::CornerRadius::same(t.radius_sm.saturating_sub(1));
    v
}

pub fn apply(ctx: &egui::Context) {
    let dark = is_dark();
    ctx.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
    ctx.set_visuals(visuals(dark));
    let t = Tokens::get();
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(t.space_6, t.space_4);
        s.spacing.button_padding = egui::vec2(t.space_6, t.space_3);
        // Tooltips show after a short wait and while the pointer is still moving (#7679): the
        // egui defaults (still pointer only, half a second) made the first tooltip feel broken
        // and kept it from appearing while the mouse travelled across a toolbar. The grace
        // time between tooltips stays, so the following ones still appear without a wait.
        s.interaction.show_tooltips_only_when_still = false;
        s.interaction.tooltip_delay = 0.3;
    });
    // The new visuals are painted on the next pass: without a repaint request the widgets
    // keep the previous theme's colours until some other event schedules a pass (#5802).
    ctx.request_repaint();
}

/// Shared paint-only panel timing. State, geometry and focus commit immediately.
pub fn panel_motion_duration(ctx: &egui::Context, reduced: bool) -> f32 {
    let requested = ctx.global_style().animation_time;
    if reduced || !requested.is_finite() || requested <= 0.0 { 0.0 } else { requested.clamp(0.12, 0.16) }
}

/// The ease-out curve panel motion and tab fades use: progress 0..1 to 0..1.
pub fn panel_motion_ease(progress: f32) -> f32 {
    let progress = if progress.is_finite() { progress.clamp(0.0, 1.0) } else { 1.0 };
    1.0 - (1.0 - progress).powi(3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_classic_view_has_the_dark_themes_earlier_colours_only() {
        use super::{ColorVision, Tokens, set_classic_view};
        let (dark, light) = (Tokens::themed(true, ColorVision::Off), Tokens::themed(false, ColorVision::Off));
        set_classic_view(true);
        let classic = Tokens::themed(true, ColorVision::Off);
        assert_eq!(classic.body, egui::Color32::from_rgb(152, 156, 162));
        assert_eq!([classic.sketch, classic.sketch_point_free], [egui::Color32::from_rgb(92, 150, 255); 2]);
        let back = Tokens { body: dark.body, sketch: dark.sketch, sketch_point_free: dark.sketch_point_free, ..classic };
        assert_eq!(back, dark, "nothing else differs");
        assert_eq!(Tokens::themed(false, ColorVision::Off), light, "the light theme never changed");
        let own = Tokens { body: egui::Color32::RED, ..Tokens::dark() }.with_classic_view(true);
        assert_eq!(own.body, egui::Color32::RED, "a theme's own colour stays");
        set_classic_view(false);
        assert_eq!(Tokens::themed(true, ColorVision::Off), dark);
    }

    /// A surface's isoparms show on its faces less than its edges do, and stay visible against the
    /// view's background (seen at the sheet's silhouette), on both bases.
    #[test]
    fn isoparms_are_lighter_than_edges_and_visible_on_the_background() {
        for t in [Tokens::light(), Tokens::dark()] {
            let (iso, edge) = (contrast_ratio(t.isoparm, t.body), contrast_ratio(t.body_edge, t.body));
            assert!(iso >= 1.5 && iso < edge, "isoparm {iso:.2} against edge {edge:.2} on the body");
            for background in [t.viewport_top, t.viewport_bottom] {
                let ratio = contrast_ratio(t.isoparm, background);
                assert!(ratio >= 1.5, "isoparm {ratio:.2} on the viewport background {background:?}");
            }
        }
    }

    /// Each kind of line on a drawing sheet (#18989) reads on its paper in both bases and every
    /// colour vision mode (WCAG: 3:1 for a line, 4.5:1 for text), as the sheet's ink does, and no
    /// mode changes them: they are measured apart for every eye in `colour_vision_tests`.
    #[test]
    fn each_kind_of_sheet_line_reads_on_its_paper() {
        for dark in [false, true] {
            for mode in ColorVision::ALL {
                let t = Tokens::themed(dark, mode);
                let sheets = [("white", t.paper_white, t.paper_ink, t.paper_lines), ("dark", t.paper_dark, t.paper_dark_ink, t.paper_dark_lines)];
                for (sheet, paper, ink, lines) in sheets {
                    assert!(contrast_ratio(ink, paper) >= 4.5, "{sheet}: the ink");
                    for kind in PaperLine::ALL {
                        let colour = lines[kind.index()];
                        let (ratio, least) = (contrast_ratio(colour, paper), if kind.is_text() { 4.5 } else { 3.0 });
                        assert!(colour.a() == 255 && ratio >= least, "{sheet}, dark {dark}, {mode:?}: {kind:?} {ratio:.2} < {least}");
                    }
                }
                let base = if dark { Tokens::dark() } else { Tokens::light() };
                assert_eq!([t.paper_lines, t.paper_dark_lines], [base.paper_lines, base.paper_dark_lines], "{mode:?} leaves them as they are");
            }
        }
        assert_eq!(PaperLine::ALL.map(PaperLine::index), [0, 1, 2, 3, 4]);
    }

    #[test]
    fn translucent_error_fill_keeps_readable_red_on_a_dark_editor_popup() {
        let mut t = Tokens::light();
        t.dialog_body = Color32::WHITE;
        t.control_fill = Color32::BLACK;
        t.form_ink = Color32::BLACK;
        t.form_error = Color32::from_rgb(255, 128, 128);
        t.form_error_fill = Color32::from_black_alpha(64);

        let popup = composite(t.form_error_fill, t.control_fill);
        assert!(contrast_ratio(t.error_ink(), composite(t.form_error_fill, t.dialog_body)) >= 4.5);
        let ink = t.error_ink_over(t.control_fill);
        assert_eq!(ink, t.form_error);
        assert!(contrast_ratio(ink, popup) >= 4.5);
    }

    #[test]
    fn panel_readable_inks_try_the_other_pole_when_the_nearer_one_cannot_pass_every_fill() {
        let mut tokens = Tokens::dark();
        let grey = Color32::from_gray(128);
        tokens.text = grey;
        tokens.text_dim = grey;
        tokens.form_ink = grey;
        tokens.form_dim = grey;
        tokens.dialog_label = grey;
        let fills = [Color32::from_gray(117), Color32::from_gray(120)];
        let lifted = panel_readable_inks(tokens, &fills);
        for ink in [lifted.text, lifted.text_dim, lifted.form_ink, lifted.form_dim, lifted.dialog_label] {
            for fill in fills {
                assert!(contrast_ratio(ink, fill) >= 4.5, "{ink:?} on {fill:?}");
            }
        }
        let passing = panel_readable_inks(Tokens::dark(), &[Tokens::dark().panel]);
        assert_eq!(passing.text, Tokens::dark().text, "a readable ink stays as authored");
    }

    #[test]
    fn panel_motion_is_bounded_and_reduced_or_invalid_inputs_finish_immediately() {
        let ctx = egui::Context::default();
        for (requested, expected) in [(0.01, 0.12), (0.14, 0.14), (0.8, 0.16), (0.0, 0.0), (-1.0, 0.0), (f32::NAN, 0.0), (f32::INFINITY, 0.0)] {
            ctx.global_style_mut(|style| style.animation_time = requested);
            assert_eq!(super::panel_motion_duration(&ctx, false), expected);
            assert_eq!(super::panel_motion_duration(&ctx, true), 0.0);
        }
        assert_eq!(super::panel_motion_ease(0.0), 0.0);
        assert_eq!(super::panel_motion_ease(0.5), 0.875);
        for progress in [1.0, 2.0, f32::NAN, f32::INFINITY] {
            assert_eq!(super::panel_motion_ease(progress), 1.0);
        }
        assert_eq!(super::panel_motion_ease(-1.0), 0.0);
    }

    #[test]
    fn tabs_fade_has_exact_endpoints_oklab_cubic_midpoint_and_independent_alpha() {
        let from = Surfaces { panel: Color32::BLACK, top: Color32::BLACK, bottom: Color32::BLACK };
        let to = Surfaces { panel: Color32::WHITE, top: Color32::WHITE, bottom: Color32::WHITE };
        assert_eq!(from.blend(to, 0.0), from);
        assert_eq!(from.blend(to, 1.0), to);
        // Neutral Oklab L at half-time is 1 - (1 - .5)^3 = .875. The independent
        // sRGB encoding of .875^3 is .8375, or byte 214 (gamma blending would give 223).
        assert_eq!(from.blend(to, 0.5), Surfaces { panel: Color32::from_gray(214), top: Color32::from_gray(214), bottom: Color32::from_gray(214) });
        let a = Color32::from_rgba_unmultiplied(40, 90, 130, 128);
        let b = Color32::from_rgba_unmultiplied(90, 150, 190, 64);
        assert_eq!(oklab_blend(a, b, 0.875).a(), 72);
        let fade = Fade { from, to, start: 1.0, seconds: 0.24 };
        assert_eq!(fade.sample(1.0), (from, true));
        assert_eq!(fade.sample(1.24), (to, false));
        assert_eq!(Fade { seconds: 0.0, ..fade }.sample(1.0), (to, false));
        assert_eq!(fade.sample(f64::NAN), (to, false));
    }

    #[test]
    fn widget_states_and_popup_frames_follow_theme_radii_without_changing_defaults() {
        use super::*;
        let old_custom = custom();
        for dark in [false, true] {
            set_custom(None);
            let actual = visuals(dark);
            let original = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
            assert_eq!(actual.menu_corner_radius, original.menu_corner_radius);
            // egui 0.37 rounds its widgets 4 points; ours keep the 2 and 3 points egui used before.
            for (a, b) in [
                (actual.widgets.noninteractive, 2),
                (actual.widgets.inactive, 2),
                (actual.widgets.hovered, 3),
                (actual.widgets.active, 2),
                (actual.widgets.open, 2),
            ] {
                assert_eq!(a.corner_radius, egui::CornerRadius::same(b));
            }
            let tokens = Tokens { radius_sm: 0, radius_md: 0, ..Tokens::dark() };
            set_custom(Some(Custom { dark, tokens }));
            let square = visuals(dark);
            set_custom(old_custom);
            assert_eq!(square.window_corner_radius, egui::CornerRadius::ZERO);
            assert_eq!(square.menu_corner_radius, egui::CornerRadius::ZERO);
            for widget in [square.widgets.noninteractive, square.widgets.inactive, square.widgets.hovered, square.widgets.active, square.widgets.open]
            {
                assert_eq!(widget.corner_radius, egui::CornerRadius::ZERO);
            }
        }
        assert_eq!(Tokens::outset_radius(0.0, 3.0), 0.0);
        assert_eq!(Tokens::outset_radius(6.0, 3.0), 9.0);
    }

    /// A theme change repaints: egui paints the new visuals on the next pass, so without a
    /// repaint request the widgets keep the previous theme's colours until another event
    /// schedules a pass (#5802).
    #[test]
    fn applying_a_theme_asks_for_a_repaint_with_the_new_visuals() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let ctx = egui::Context::default();
        // The integration hook fires on every repaint request, whoever asked for it.
        let requests = std::sync::Arc::new(AtomicUsize::new(0));
        let counter = std::sync::Arc::clone(&requests);
        ctx.set_request_repaint_callback(move |_| {
            counter.fetch_add(1, Ordering::Relaxed);
        });
        // Let egui's own startup repaints settle: the context must be idle before the
        // theme changes, so the only repaint left is the one the theme asks for.
        let mut settled = false;
        for _ in 0..8 {
            ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
            if !ctx.has_requested_repaint() {
                settled = true;
                break;
            }
        }
        assert!(settled, "the context must be idle before the theme changes");
        let before = requests.load(Ordering::Relaxed);
        let previous = super::is_dark();
        super::set_dark(!previous);
        let dark = super::is_dark();
        let expected = super::visuals(dark);
        // The theme is applied outside a pass: inside one egui schedules repaints of its
        // own, and the request of the theme would hide among them.
        super::apply(&ctx);
        super::set_dark(previous);
        assert!(requests.load(Ordering::Relaxed) > before, "a theme change must ask for a repaint");
        assert!(ctx.has_requested_repaint(), "a theme change must leave a repaint pending");
        let theme = if dark { egui::Theme::Dark } else { egui::Theme::Light };
        assert_eq!(ctx.style_of(theme).visuals, expected, "the new theme's visuals must be in place");
    }

    #[test]
    fn preferences_foreground_pairs_hold_small_text_contrast() {
        for dark in [false, true] {
            for vision in ColorVision::ALL {
                let t = Tokens::themed(dark, vision);
                for (ink_name, ink, surface_name, surface) in [
                    ("pref_note", t.pref_note, "pref_note_fill", t.pref_note_fill),
                    ("pref_ok", t.pref_ok, "pref_ok_fill", t.pref_ok_fill),
                    ("pref_on_accent", t.pref_on_accent, "figure_accent", t.figure_accent),
                    ("figure_accent", t.figure_accent, "figure_card", t.figure_card),
                    ("figure_accent", t.figure_accent, "selected_bg", t.selected_bg),
                ] {
                    let contrast = contrast_ratio(ink, surface);
                    assert!(contrast >= 4.5, "dark={dark} {vision:?}: {ink_name} on {surface_name}: {contrast:.2}");
                }
                assert_eq!(t.figure_highlight, Color32::WHITE, "a model highlight stays light in either theme");
                assert_eq!(t.figure_shadow, Color32::BLACK, "a model shadow stays dark in either theme");
            }
        }
    }

    /// #36534: the text drawn on the view reads on its fill in every theme, also one with a faint dim
    /// text on a middling panel (#606060 on #c0c0c0), a see-through panel or one text colour that
    /// reads on neither; and a theme whose dim text reads keeps it.
    #[test]
    fn text_on_the_view_reads_whatever_the_theme() {
        let mut themes: Vec<Tokens> =
            [false, true].into_iter().flat_map(|dark| ColorVision::ALL.map(|vision| Tokens::themed(dark, vision))).collect();
        for t in &themes {
            assert_eq!(t.text_on_view().1, t.text_dim);
        }
        let grey = Color32::from_gray;
        for (panel, dim, text) in [
            (grey(0xc0), grey(0x60), grey(0)),
            (Color32::from_rgba_unmultiplied(0x76, 0x76, 0x76, 0), grey(0x76), grey(0x80)),
            (Color32::from_rgba_unmultiplied(20, 20, 30, 90), grey(0x76), grey(0xf0)),
        ] {
            let mut t = Tokens::themed(true, ColorVision::ALL[0]);
            (t.panel, t.text_dim, t.text) = (panel, dim, text);
            themes.push(t);
        }
        for t in themes {
            let (fill, ink) = t.text_on_view();
            assert!(fill.is_opaque() && contrast_ratio(ink, fill) >= 4.5, "{ink:?} on {fill:?}");
        }
    }

    #[test]
    fn file_view_foreground_pairs_hold_small_text_contrast_without_changing_accent() {
        for dark in [false, true] {
            for vision in super::ColorVision::ALL {
                let t = super::Tokens::themed(dark, vision);
                for (ink, surface) in [
                    (t.file_rail_ink, t.file_rail),
                    (t.file_rail_ink, t.file_rail_hover),
                    (t.file_primary_ink, t.file_primary),
                    (t.file_primary_ink, t.file_background),
                    (t.file_recovery_ink, t.file_recovery),
                    (t.form_ink, t.file_surface),
                    (t.file_dim, t.file_surface),
                    (t.file_dim, t.file_background),
                    (t.file_dim, t.file_primary),
                ] {
                    assert!(super::contrast_ratio(ink, surface) >= 4.5, "dark={dark}: {ink:?} on {surface:?}");
                }
            }
        }
    }

    #[test]
    fn tab_accents_map_explicit_tokens_without_changing_model() {
        for dark in [false, true] {
            for vision in super::ColorVision::ALL {
                let t = super::Tokens::themed(dark, vision);
                // Explicit palette tints and text replace the old gamma lerps. They can be
                // overridden independently by theme files and hold small-text contrast.
                for (ramp, color, ink, soft) in [
                    (super::AccentRamp::Sketch, t.sketch_accent, t.sketch_ink, t.sketch_soft),
                    (super::AccentRamp::Surface, t.surface_fill, t.surface_ink, t.surface_soft),
                    (super::AccentRamp::Mesh, t.mesh_fill, t.mesh_ink, t.mesh_soft),
                    (super::AccentRamp::Form, t.form_fill, t.form_tab_ink, t.form_soft),
                    (super::AccentRamp::Sheet, t.sheet_fill, t.sheet_ink, t.sheet_soft),
                    (super::AccentRamp::Render, t.render_fill, t.render_ink, t.render_soft),
                ] {
                    let accent = super::TabAccent::for_ramp(&t, ramp);
                    assert_eq!(accent, super::TabAccent { color, ink, soft });
                    assert_ne!(accent.soft, color);
                    assert_ne!(accent.soft, t.panel);
                }
                assert_eq!(
                    super::TabAccent::for_ramp(&t, super::AccentRamp::Main),
                    super::TabAccent { color: t.accent, ink: t.selected_ink, soft: t.accent_soft }
                );
            }
        }
    }

    #[test]
    fn a_tab_table_resolves_listed_tabs_by_their_ramp_and_others_by_the_main_one() {
        use super::{AccentRamp, TabAccent, TabStyle, TabTable};
        const TABLE: TabTable = TabTable::new(&[
            TabStyle { name: "Tab A", ramp: AccentRamp::Main, icon_accent: None },
            TabStyle { name: "Tab B", ramp: AccentRamp::Surface, icon_accent: Some("ramp_b") },
            TabStyle { name: "Tab C", ramp: AccentRamp::Render, icon_accent: None },
        ]);
        let t = super::Tokens::light();
        assert_eq!(TABLE.names().collect::<Vec<_>>(), ["Tab A", "Tab B", "Tab C"]);
        assert_eq!(TABLE.accent(&t, "Tab B"), TabAccent::for_ramp(&t, AccentRamp::Surface));
        assert_eq!(TABLE.accent(&t, "Tab C"), TabAccent::for_ramp(&t, AccentRamp::Render));
        assert_eq!(TABLE.icon_accent("Tab B"), Some("ramp_b"));
        for unlisted in ["Tab A", "tab b", "", "unknown"] {
            assert_eq!(TABLE.accent(&t, unlisted), TabAccent::for_ramp(&t, AccentRamp::Main), "{unlisted}");
            assert_eq!(TABLE.icon_accent(unlisted), None);
        }
        assert!(TABLE.contains("Tab A") && !TABLE.contains("tab b"));
    }

    #[test]
    fn the_first_installed_tab_table_stays_installed() {
        use super::{AccentRamp, TabStyle, TabTable};
        const FIRST: TabTable = TabTable::new(&[TabStyle { name: "Tab A", ramp: AccentRamp::Sketch, icon_accent: None }]);
        const SECOND: TabTable = TabTable::new(&[TabStyle { name: "Tab B", ramp: AccentRamp::Mesh, icon_accent: None }]);
        assert!(super::install_tabs(FIRST));
        assert!(super::install_tabs(FIRST));
        assert!(!super::install_tabs(SECOND));
        assert_eq!(super::installed_tabs(), FIRST);
    }

    #[test]
    fn tab_accents_match_approved_palette() {
        let rgb = |hex: u32| egui::Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8);
        use super::AccentRamp::{Form, Mesh, Render, Sheet, Sketch, Surface};
        for (ramp, light, dark) in [
            (Sketch, [0x057f45, 0x057f45, 0xedf7f1], [0x128d45, 0x46be78, 0x1f3b2b]),
            (Surface, [0xa45000, 0xa45000, 0xfbebd8], [0xb26a14, 0xe0914a, 0x45331e]),
            (Mesh, [0xe0b200, 0x8a6d00, 0xfff8dc], [0xc6a800, 0xd4b726, 0x41391a]),
            (Form, [0x7349cd, 0x7349cd, 0xeee8fa], [0x8a6fcc, 0xb39bee, 0x372f4f]),
            (Sheet, [0x1e6f96, 0x1e6f96, 0xe1f0f7], [0x2a7fa8, 0x4fb3d9, 0x1f3a47]),
            (Render, [0xa8326e, 0xa8326e, 0xf8e6ef], [0xc8588f, 0xe074ae, 0x402336]),
        ] {
            for (t, values) in [(super::Tokens::light(), light), (super::Tokens::dark(), dark)] {
                let [color, ink, soft] = values.map(rgb);
                assert_eq!(super::TabAccent::for_ramp(&t, ramp), super::TabAccent { color, ink, soft }, "{ramp:?}");
            }
            let accent = super::TabAccent::for_ramp(&super::Tokens::light(), ramp);
            assert_eq!(accent.ink != accent.color, ramp == Mesh, "only light Mesh separates ink from fill");
        }
        // These existing Model values intentionally take precedence over the board's proposal.
        for (t, values) in [(super::Tokens::light(), [0x2678da, 0x1a507f, 0xd6e6fa]), (super::Tokens::dark(), [0x3a88ee, 0x9cc7f5, 0x2a466e])] {
            let [color, ink, soft] = values.map(rgb);
            assert_eq!(super::TabAccent::for_ramp(&t, super::AccentRamp::Main), super::TabAccent { color, ink, soft });
        }
    }

    #[test]
    fn a_fill_deepens_only_as_far_as_its_ink_needs() {
        let dark = super::Tokens::dark();
        let deeper = super::deepened_for(dark.on_accent, dark.accent).expect("Dark's accent deepens for its white ink");
        assert_ne!(deeper, dark.accent);
        assert!(super::contrast_ratio(dark.on_accent, deeper) >= 4.5);
        assert!(super::contrast_ratio(dark.on_accent, super::darkened(dark.accent, 0.3)) >= super::contrast_ratio(dark.on_accent, deeper));
        let light = super::Tokens::light();
        assert_eq!(super::deepened_for(light.on_accent, light.form_primary_fill), Some(light.form_primary_fill), "a readable pair keeps its fill");
        let pale = egui::Color32::from_rgb(250, 250, 250);
        assert_eq!(super::deepened_for(egui::Color32::WHITE, pale), None, "a pale fill is not darkened out of its look");
    }

    #[test]
    fn tab_pills_keep_white_ink_except_on_yellow() {
        let dark = super::Tokens::dark();
        let sketch = super::TabAccent::for_ramp(&dark, super::AccentRamp::Sketch);
        assert_eq!(sketch.pill(&dark), (egui::Color32::from_rgb(0x11, 0x87, 0x42), dark.on_accent), "Dark's green deepens slightly for white");
        for (is_dark, t) in [(false, super::Tokens::light()), (true, dark)] {
            for tab in super::AccentRamp::ALL {
                let accent = super::TabAccent::for_ramp(&t, tab);
                let (fill, ink) = accent.pill(&t);
                let ratio = super::contrast_ratio(ink, fill);
                assert!(ratio >= 4.5, "{tab:?} dark={is_dark}: pill text is {ratio:.2}:1");
                if tab == super::AccentRamp::Mesh {
                    assert_eq!((fill, ink), (accent.color, accent.on_fill(&t)), "dark={is_dark}: the yellow pill keeps its colour and dark ink");
                } else {
                    assert_eq!(ink, t.on_accent, "{tab:?} dark={is_dark}: the pill keeps the on-accent ink");
                }
            }
        }
    }

    #[test]
    fn tab_accents_hold_wcag_small_text_contrast_in_both_themes() {
        for (dark, t) in [(false, super::Tokens::light()), (true, super::Tokens::dark())] {
            for tab in super::AccentRamp::ALL {
                let accent = super::TabAccent::for_ramp(&t, tab);
                let card = if dark { t.panel } else { egui::Color32::WHITE };
                for (name, ink, ground) in [
                    ("ink on card", accent.ink, card),
                    ("ink on panel", accent.ink, t.panel),
                    ("ink on soft", accent.ink, accent.soft),
                    ("text on fill", accent.on_fill(&t), accent.color),
                ] {
                    let ratio = super::contrast_ratio(ink, ground);
                    assert!(ratio >= 4.5, "{tab:?} dark={dark}: {name} is {ratio:.4}:1 ({ink:?} on {ground:?})");
                }
                let white_ok = super::contrast_ratio(t.on_accent, accent.color) >= 4.5;
                assert_eq!(accent.on_fill(&t), if white_ok { t.on_accent } else { t.tab_on_fill_dark });
            }
        }
    }

    /// The Preferences accent reads `#rrggbb` and nothing else, as the colour field's hex box does (#22089).
    /// A `+` before five hex digits was read as a colour (`#+fffff` as `#0fffff`). The other inputs were
    /// refused already and stay refused: a short one, a `-`, a space, and non-ASCII digits that are six
    /// bytes long.
    #[test]
    fn an_accent_with_a_sign_or_a_non_hex_digit_after_the_hash_is_refused() {
        let taken: Vec<_> =
            ["#+fffff", "#+FFFFF", "#+0000f", "#+ffff", "#-fffff", "# fffff", "#ffff\u{e9}", "#\u{660}\u{660}\u{660}", "#\u{ff10}\u{ff10}"]
                .into_iter()
                .filter_map(|s| super::parse_accent(s).map(|c| (s, c)))
                .collect();
        assert!(taken.is_empty(), "taken as an accent: {taken:?}");
        assert_eq!(super::parse_accent("#3B82F6"), Some(egui::Color32::from_rgb(0x3b, 0x82, 0xf6)));
        assert_eq!(super::parse_accent(""), None);
    }

    #[test]
    fn concurrent_ui_renderers_keep_their_own_theme_and_vision() {
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            for (dark, vision) in [(false, super::ColorVision::Off), (true, super::ColorVision::Protan)] {
                let barrier = &barrier;
                scope.spawn(move || {
                    super::set_dark(dark);
                    super::set_vision(vision);
                    barrier.wait();
                    assert_eq!(super::is_dark(), dark);
                    assert_eq!(super::vision(), vision);
                    assert_eq!(super::Tokens::get().sketch_accent, super::Tokens::themed(dark, vision).sketch_accent);
                });
            }
        });
    }

    /// A 3D view set to the other side's colours (#4146): the view's colours come from the other
    /// side and everything else stays the window's, in every colour vision mode. A view as dark as
    /// the window gives the window's tokens unchanged.
    #[test]
    fn a_view_on_the_other_side_takes_its_colours() {
        use super::{ColorVision, Tokens};
        for mode in ColorVision::ALL {
            super::set_vision(mode);
            for window in [false, true] {
                super::set_dark(window);
                for same in [None, Some(window)] {
                    super::set_viewport_dark(same);
                    assert_eq!(super::viewport_dark(), window);
                    assert_eq!(Tokens::get(), Tokens::themed(window, mode), "{mode:?} {window} {same:?}");
                    assert_eq!(Tokens::view(), Tokens::get(), "{mode:?} {window} {same:?}");
                }
                super::set_viewport_dark(Some(!window));
                assert_eq!(super::viewport_dark(), !window);
                let (t, w, v) = (Tokens::get(), Tokens::themed(window, mode), Tokens::themed(!window, mode));
                // What is drawn straight onto the view takes all of its side's colours.
                assert_eq!(Tokens::view(), v);
                // The two sides differ, so the checks below tell them apart.
                assert_ne!((w.viewport_top, w.panel), (v.viewport_top, v.panel));
                // The view's: background and grid, bodies, selection and hover, sketches with their
                // dimensions and glyphs, the origin, the navigator and triads, box selection, analysis.
                assert_eq!((t.viewport_top, t.viewport_bottom, t.grid, t.grid_major), (v.viewport_top, v.viewport_bottom, v.grid, v.grid_major));
                assert_eq!(
                    (t.body, t.body_edge, t.body_selected, t.sel_face, t.sel_edge, t.hover_edge),
                    (v.body, v.body_edge, v.body_selected, v.sel_face, v.sel_edge, v.hover_edge)
                );
                assert_eq!(
                    (t.sketch, t.sketch_fixed, t.dimension, t.glyph_bg, t.glyph_text, t.profile_fill),
                    (v.sketch, v.sketch_fixed, v.dimension, v.glyph_bg, v.glyph_text, v.profile_fill)
                );
                assert_eq!(
                    (t.origin_plane, t.axis_x, t.navigator_face, t.navigator_text, t.axis_y, t.axis_z),
                    (v.origin_plane, v.axis_x, v.navigator_face, v.navigator_text, v.axis_y, v.axis_z)
                );
                assert_eq!(
                    (t.box_window, t.section_cap, t.preview_add, t.sketch_construction, t.continuity),
                    (v.box_window, v.section_cap, v.preview_add, v.sketch_construction, v.continuity)
                );
                assert_eq!((t.joint_manipulator, t.joint_axis), (v.joint_manipulator, v.joint_axis));
                assert_eq!(t.analysis, v.analysis);
                assert_eq!(t.kernel_kinds, v.kernel_kinds);
                // The window's: panels, text, accents, dialogs, and the chips over the view with
                // their borders and icons.
                assert_eq!(
                    (t.panel, t.text, t.border, t.accent, t.accent_soft, t.icon),
                    (w.panel, w.text, w.border, w.accent, w.accent_soft, w.icon)
                );
                assert_eq!(
                    (t.overlay, t.hover, t.dialog_bg, t.field, t.timeline, t.app_bar),
                    (w.overlay, w.hover, w.dialog_bg, w.field, w.timeline, w.app_bar)
                );
            }
        }
        super::set_viewport_dark(None);
    }

    /// A host with no theme system draws with the built-in tokens, sets a palette of its own and scopes another one,
    /// all through this crate.
    #[test]
    fn a_host_sets_and_reads_tokens_without_an_app() {
        assert_eq!((is_dark(), vision(), custom()), (true, ColorVision::Off, None), "a new thread starts dark, Off, built in");
        assert_eq!(Tokens::get(), Tokens::dark());
        set_dark(false);
        assert_eq!(Tokens::get(), Tokens::light());
        set_dark(true);
        let host = Tokens { accent: Color32::from_rgb(1, 2, 3), panel: Color32::from_rgb(4, 5, 6), ..Tokens::dark() };
        assert!(set_custom(Some(Custom { dark: true, tokens: host })));
        assert!(!set_custom(Some(Custom { dark: true, tokens: host })), "setting the same palette changes nothing");
        assert_eq!(Tokens::get(), host);
        {
            let _panel = scoped_panel_tokens(Tokens::light());
            assert_eq!(Tokens::get(), Tokens::light());
        }
        assert_eq!(Tokens::get(), host);
        assert!(set_custom(None));
        {
            let _scoped = scoped_tokens(host);
            assert_eq!(Tokens::get(), host);
        }
        assert_eq!(Tokens::get(), Tokens::dark());
        assert_eq!(TabAccent::current(&egui::Context::default()), TabAccent::for_ramp(&Tokens::dark(), super::AccentRamp::Main));
    }

    /// Move triad axis highlights (#23225) keep each axis's own hue and colour family while
    /// visibly brightening it in both dark and light themes and every colour vision mode.
    #[test]
    fn axis_highlight_preserves_axis_hue_and_brightens_in_both_themes() {
        let hue_diff = |a: f32, b: f32| {
            let d = (a - b).abs();
            d.min(1.0 - d)
        };
        for dark in [false, true] {
            for mode in ColorVision::ALL {
                let t = Tokens::themed(dark, mode);
                let highlighted = [0, 1, 2].map(|i| t.axis_highlight(i));
                assert_ne!(highlighted[0], highlighted[1]);
                assert_ne!(highlighted[1], highlighted[2]);
                assert_ne!(highlighted[0], highlighted[2]);
                for (i, (base, hi)) in t.axes().into_iter().zip(highlighted).enumerate() {
                    assert_ne!(hi, t.accent, "dark={dark} {mode:?} axis {i}: must not fall back to accent");
                    assert!(
                        panel_luminance(hi) > panel_luminance(base),
                        "dark={dark} {mode:?} axis {i}: highlight {hi:?} must be brighter than {base:?}"
                    );
                    let base_hsv = egui::ecolor::HsvaGamma::from(base);
                    let hi_hsv = egui::ecolor::HsvaGamma::from(hi);
                    assert!(hue_diff(base_hsv.h, hi_hsv.h) < 0.02, "dark={dark} {mode:?} axis {i}: hue drifted from {} to {}", base_hsv.h, hi_hsv.h);
                    // X stays red-dominant, Y green-dominant, Z blue-dominant.
                    match i {
                        0 => assert!(hi.r() > hi.g() && hi.r() > hi.b(), "X stays red: {hi:?}"),
                        1 => assert!(hi.g() > hi.r() && hi.g() > hi.b(), "Y stays green: {hi:?}"),
                        _ => assert!(hi.b() > hi.r() && hi.b() > hi.g(), "Z stays blue: {hi:?}"),
                    }
                }
            }
        }
        // Full-value saturated primaries and pure black still brighten without losing identity.
        for base_tokens in [Tokens::light(), Tokens::dark()] {
            let primaries = Tokens {
                axis_x: Color32::from_rgb(255, 0, 0),
                axis_y: Color32::from_rgb(0, 255, 0),
                axis_z: Color32::from_rgb(0, 0, 255),
                ..base_tokens
            };
            for i in 0..3 {
                let base = primaries.axes()[i];
                let hi = primaries.axis_highlight(i);
                assert!(panel_luminance(hi) > panel_luminance(base), "primary axis {i}: {base:?} -> {hi:?}");
            }
            let mono = Tokens { axis_x: Color32::BLACK, ..base_tokens };
            assert!(panel_luminance(mono.axis_highlight(0)) > panel_luminance(Color32::BLACK));
        }
    }

    /// Tooltips show while the pointer is still moving and after a short wait (#7679): the egui
    /// defaults (still pointer only, half a second) kept the first tooltip from appearing while
    /// the mouse travelled across a toolbar. The grace time between tooltips stays, so the next
    /// one after a shown tooltip is instant.
    #[test]
    fn tooltips_show_while_moving_and_after_a_short_wait() {
        for dark in [false, true] {
            set_dark(dark);
            let ctx = egui::Context::default();
            let interaction = |ctx: &egui::Context| {
                let i = &ctx.global_style().interaction;
                (i.show_tooltips_only_when_still, i.tooltip_delay, i.tooltip_grace_time)
            };
            let (_before_still, before_delay, before_grace) = interaction(&ctx);
            apply(&ctx);
            let (still, delay, grace) = interaction(&ctx);
            assert!(!still, "{dark}: a moving pointer still gets its tooltip");
            assert!(delay < before_delay, "{dark}: quicker than the egui default");
            assert_eq!(grace, before_grace, "{dark}: the next tooltip stays instant");
        }
        set_dark(true);
    }
}
