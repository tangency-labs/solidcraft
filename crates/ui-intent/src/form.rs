//! Semantic tool forms. Hosts read stable field identities and edit only their bound draft
//! values. A button records an intent. The tool controller handles that intent after rendering.
//! Sections contain ordinary fields, including when a host elects to collapse the section.
pub mod registration;
pub mod weld;

use std::ops::RangeInclusive;
mod hole;
pub use hole::{HoleDimension, HoleSection};

/// A named, bound field. Its ID is unique among siblings and independent of locale or position.
/// The host may interpret help and target aliases for accessibility and automation.
pub struct Field<'a> {
    pub id: &'a str,
    pub element: Element<'a>,
    pub help: Option<&'a str>,
    pub enabled: bool,
    pub target: Option<&'a str>,
    /// The geometry picks this control shows, by their labels (Extent Type shows To Object). The
    /// host presents each one right under the control, not among the tool's other picks.
    pub reveals: &'a [&'a str],
}

/// The dimension of a bound expression. Hosts use the same label, value and unit semantics.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Quantity {
    Length,
    Angle,
    Unitless,
}

/// Why the user may need to inspect a reference when the tool opens.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReferenceAttention {
    None,
    Edited,
    Review,
    /// Preserve the initial disclosure of an existing definition.
    Fixed(bool),
}

/// The complete vocabulary a host handles. Every editable control borrows an explicit draft
/// value. Choices and action buttons write only their selected value or event output.
pub enum Element<'a> {
    Expression {
        label: &'a str,
        value: &'a mut String,
        hint: &'a str,
        positive: bool,
        quantity: Option<Quantity>,
    },
    Step {
        label: &'a str,
        value: &'a mut String,
        hint: &'a str,
        step: &'a str,
        advance: &'a dyn Fn(&str, i64) -> Option<String>,
    },

    Text {
        label: &'a str,
        value: &'a mut String,
        placeholder: &'a str,
        changed: Option<&'a mut bool>,
    },
    Choice {
        label: &'a str,
        selected: &'a mut usize,
        options: &'a [&'a str],
        targets: Option<&'a [&'a str]>,
        /// An explicit pick also fires when the selected option is chosen again.
        picked: Option<&'a mut bool>,
        /// A value of the user's own can be typed in the same box: it stands while `selected` is past the options.
        typed: Option<Typed<'a>>,
    },
    Binary {
        label: &'a str,
        value: &'a mut bool,
        options: [&'a str; 2],
    },
    Toggle(&'a str, &'a mut bool),
    Action {
        row_label: Option<&'a str>,
        label: &'a str,
        enabled: bool,
        clicked: &'a mut bool,
    },
    Hint(&'a str),
    Status(&'a str, ResultSeverity),
    Value(&'a str, &'a str),
    Section {
        label: &'a str,
        expanded: bool,
        reveal: bool,
        children: Vec<Field<'a>>,
    },
    /// Settings and actions owned by a selected reference. Its ID survives reordering.
    Reference {
        label: &'a str,
        icon: Option<&'a str>,
        attention: ReferenceAttention,
        hovered: Option<&'a mut bool>,
        children: Vec<Field<'a>>,
        delete: Option<CardDelete<'a>>,
    },
    /// An authored group inside the parent reference, such as a segment of a selected edge.
    Group {
        label: &'a str,
        children: Vec<Field<'a>>,
        delete: CardDelete<'a>,
    },
    Accessory(Accessory<'a>),
    Numeric(Numeric<'a>),
    Content(Content<'a>),
    Control(Control<'a>),
}

/// The value typed in the box of a choice.
pub struct Typed<'a> {
    pub value: &'a mut String,
    /// It is a value with units or parameters, not a name.
    pub expression: bool,
}

pub struct CardDelete<'a> {
    pub tooltip: &'a str,
    pub target: &'a str,
    pub clicked: &'a mut bool,
}

impl<'a> Field<'a> {
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    pub fn content(id: &'a str, value: Content<'a>) -> Self {
        Self::new(id, Element::Content(value))
    }
    fn new(id: &'a str, element: Element<'a>) -> Self {
        Self { id, element, enabled: true, help: None, target: None, reveals: &[] }
    }
    /// The geometry picks this control shows (see [`Field::reveals`]).
    pub fn reveals(mut self, picks: &'a [&'a str]) -> Self {
        self.reveals = picks;
        self
    }
    pub fn with_help(mut self, help: &'a str) -> Self {
        self.help = Some(help);
        self
    }
    pub fn target(mut self, target: &'a str) -> Self {
        self.target = Some(target);
        self
    }
    pub fn expr(id: &'a str, label: &'a str, value: &'a mut String, hint: &'a str) -> Self {
        Self::new(id, Element::Expression { label, value, hint, positive: false, quantity: None })
    }
    pub fn positive(id: &'a str, label: &'a str, value: &'a mut String, hint: &'a str) -> Self {
        Self::new(id, Element::Expression { label, value, hint, positive: true, quantity: None })
    }
    pub fn with_quantity(mut self, dimension: Quantity) -> Self {
        if let Element::Expression { quantity, .. } = &mut self.element {
            *quantity = Some(dimension);
        }
        self
    }
    pub fn binary(id: &'a str, label: &'a str, value: &'a mut bool, options: [&'a str; 2]) -> Self {
        Self::new(id, Element::Binary { label, value, options })
    }
    pub fn toggle(id: &'a str, label: &'a str, value: &'a mut bool) -> Self {
        Self::new(id, Element::Toggle(label, value))
    }
    pub fn choice(id: &'a str, label: &'a str, selected: &'a mut usize, options: &'a [&'a str]) -> Self {
        Self::new(id, Element::Choice { label, selected, options, targets: None, picked: None, typed: None })
    }
    /// A list whose box also takes a typed value: `selected` is then past the options.
    pub fn typed_choice(
        id: &'a str,
        label: &'a str,
        selected: &'a mut usize,
        options: &'a [&'a str],
        value: &'a mut String,
        expression: bool,
    ) -> Self {
        Self::new(id, Element::Choice { label, selected, options, targets: None, picked: None, typed: Some(Typed { value, expression }) })
    }
    pub fn segments(id: &'a str, label: &'a str, selected: &'a mut usize, options: &'a [&'a str], targets: &'a [&'a str]) -> Self {
        Self::new(id, Element::Choice { label, selected, options, targets: Some(targets), picked: None, typed: None })
    }
    pub fn segments_picked(id: &'a str, label: &'a str, selected: &'a mut usize, options: &'a [&'a str], picked: &'a mut bool) -> Self {
        Self::new(id, Element::Choice { label, selected, options, targets: Some(&[]), picked: Some(picked), typed: None })
    }
    pub fn step(
        id: &'a str,
        label: &'a str,
        value: &'a mut String,
        hint: &'a str,
        step: &'a str,
        advance: &'a dyn Fn(&str, i64) -> Option<String>,
    ) -> Self {
        Self::new(id, Element::Step { label, value, hint, step, advance })
    }
    pub fn pick_choice(id: &'a str, label: &'a str, selected: &'a mut usize, options: &'a [&'a str], picked: &'a mut bool) -> Self {
        Self::new(id, Element::Choice { label, selected, options, targets: None, picked: Some(picked), typed: None })
    }
    pub fn text(id: &'a str, label: &'a str, value: &'a mut String, placeholder: &'a str) -> Self {
        Self::new(id, Element::Text { label, value, placeholder, changed: None })
    }
    pub fn tracked_text(id: &'a str, label: &'a str, value: &'a mut String, placeholder: &'a str, changed: &'a mut bool) -> Self {
        Self::new(id, Element::Text { label, value, placeholder, changed: Some(changed) })
    }
    pub fn warning(id: &'a str, text: &'a str) -> Self {
        Self::new(id, Element::Status(text, ResultSeverity::Warning))
    }
    pub fn error_status(id: &'a str, text: &'a str) -> Self {
        Self::new(id, Element::Status(text, ResultSeverity::Error))
    }
    pub fn status(id: &'a str, text: &'a str) -> Self {
        Self::new(id, Element::Status(text, ResultSeverity::Normal))
    }
    pub fn hint(id: &'a str, text: &'a str) -> Self {
        Self::new(id, Element::Hint(text))
    }
    pub fn value(id: &'a str, label: &'a str, text: &'a str) -> Self {
        Self::new(id, Element::Value(label, text))
    }
    pub fn section(id: &'a str, label: &'a str, expanded: bool, children: Vec<Self>) -> Self {
        Self::new(id, Element::Section { label, expanded, reveal: false, children })
    }
    pub fn options(id: &'a str, children: Vec<Self>) -> Self {
        Self::section(id, "Options", true, children)
    }
    pub fn advanced(id: &'a str, children: Vec<Self>) -> Self {
        Self::section(id, "Advanced", false, children)
    }
    /// Open a disclosure once when a command specifically requests its contents.
    pub fn reveal(mut self, requested: bool) -> Self {
        if let Element::Section { reveal, .. } = &mut self.element {
            *reveal = requested;
        }
        self
    }
    pub fn action(id: &'a str, label: &'a str, enabled: bool, clicked: &'a mut bool) -> Self {
        Self::new(id, Element::Action { row_label: None, label, enabled, clicked })
    }
    pub fn labeled_action(id: &'a str, row_label: &'a str, label: &'a str, enabled: bool, clicked: &'a mut bool) -> Self {
        Self::new(id, Element::Action { row_label: Some(row_label), label, enabled, clicked })
    }
    /// Retain the requested initial disclosure of an existing reference definition.
    pub fn reference_card(id: &'a str, label: &'a str, icon: &'a str, expanded: bool, children: Vec<Self>) -> Self {
        let mut field = Self::reference(id, label, children).with_reference_icon(icon);
        if let Element::Reference { attention, .. } = &mut field.element {
            *attention = ReferenceAttention::Fixed(expanded);
        }
        field
    }

    pub fn reference(id: &'a str, label: &'a str, children: Vec<Self>) -> Self {
        Self::new(id, Element::Reference { label, icon: None, attention: ReferenceAttention::None, children, hovered: None, delete: None })
    }

    pub fn removable_group(id: &'a str, label: &'a str, children: Vec<Self>, delete: CardDelete<'a>) -> Self {
        Self::new(id, Element::Group { label, children, delete })
    }

    pub fn with_reference_icon(mut self, summary: &'a str) -> Self {
        if let Element::Reference { icon, .. } = &mut self.element {
            *icon = Some(summary);
        }
        self
    }

    /// This reference has authored settings or needs attention before completion.
    pub fn with_reference_attention(mut self, requested: bool) -> Self {
        if let Element::Reference { attention, .. } = &mut self.element {
            *attention = if requested { ReferenceAttention::Edited } else { ReferenceAttention::None };
        }
        self
    }

    /// Ask the user to review automatically proposed settings for this reference.
    pub fn for_review(mut self) -> Self {
        if let Element::Reference { attention, .. } = &mut self.element {
            *attention = ReferenceAttention::Review;
        }
        self
    }

    /// Report heading hover when a card can highlight related viewport geometry.
    pub fn with_card_hover(mut self, output: &'a mut bool) -> Self {
        if let Element::Reference { hovered, .. } = &mut self.element {
            *hovered = Some(output);
        }
        self
    }

    /// Show the shared delete affordance in this card's header.
    pub fn with_card_delete(mut self, action: CardDelete<'a>) -> Self {
        if let Element::Reference { delete, .. } = &mut self.element {
            *delete = Some(action);
        }
        self
    }
    pub fn accessory(id: &'a str, value: Accessory<'a>) -> Self {
        Self::new(id, Element::Accessory(value))
    }
    pub fn numeric(id: &'a str, control: Numeric<'a>) -> Self {
        Self::new(id, Element::Numeric(control))
    }
    pub fn control(id: &'a str, control: Control<'a>) -> Self {
        Self::new(id, Element::Control(control))
    }
}

/// Numeric values together with their unit, precision or admissible range. Length values
/// are always bound in model millimetres, independent of the requested display unit.
pub enum Numeric<'a> {
    BoundedLength(&'a str, &'a mut f64, &'a str, u8, RangeInclusive<f64>, f64),
    Continuous(&'a str, &'a mut f64, RangeInclusive<f64>),
    Number(&'a str, &'a mut f64, RangeInclusive<f64>, f64, &'a str),
    /// [`Self::Number`] with a small button beside it that asks for the usual value again; the
    /// last two: whether the value is the user's own, and the button clicked.
    Resettable(&'a str, &'a mut f64, RangeInclusive<f64>, f64, &'a str, bool, &'a mut bool),
    Integer(&'a str, &'a mut i64, RangeInclusive<i64>, &'a str),
    Unsigned(&'a str, &'a mut u32, RangeInclusive<u32>, f64, &'a str),
}

/// One illustrated choice, either shown directly or inside its group in the overflow menu.
pub struct PaletteItem<'a> {
    pub key: &'a str,
    pub label: &'a str,
    pub icon: &'a str,
    pub group: &'a str,
    pub badge: Option<&'a str>,
    pub featured: bool,
}

/// A selectable resource, optionally deletable or illustrated by a renderer-provided image.
pub struct CatalogItem {
    pub key: String,
    pub label: String,
    pub tip: String,
    pub target: String,
    pub image: Option<String>,
    pub color: Option<[u8; 3]>,
    pub removable: bool,
}

/// A row of [`Accessory::Grouped`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GroupedOption {
    pub key: String,
    pub label: String,
    /// Shown dimmed at the end of the row, such as a material's density.
    pub detail: String,
    /// The heading it is under; empty for none. Rows of one heading come together.
    pub heading: String,
}

pub struct Swatch {
    pub key: String,
    pub rgba: [u8; 4],
    pub tip: String,
    pub enabled: bool,
    pub selected: bool,
    pub target: Option<String>,
}

/// A viewport selection slot. The controller resolves references and handles returned intentions.
pub struct GeometryPick<'a> {
    pub label: &'a str,
    pub prompt: &'a str,
    pub help: &'a str,
    pub active: bool,
    pub filled: bool,
    pub available: bool,
    pub clearable: bool,
    pub expanded: Option<bool>,
    pub chain: Option<bool>,
    /// Descriptions are resolved on demand for the range presented by the host.
    pub listed: Option<PickList<'a>>,
    /// A strip beside the box and its rows in the colour its picks are drawn with in the view.
    pub colour: Option<PickColour>,
}
/// The view colour a box's picks are drawn in, which the host takes from its theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickColour {
    /// The selected-face colour.
    Selection,
    /// The first principal axis' colour.
    FirstAxis,
    /// The third principal axis' colour.
    ThirdAxis,
}
/// Visual tone of a row in a picked-item list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PickTone {
    #[default]
    Normal,
    Warning,
    Error,
}

pub struct PickList<'a> {
    pub count: usize,
    pub label: &'a dyn Fn(usize) -> String,
    /// Optional secondary detail shown alongside `label` (or indented on a continuation line when
    /// narrow), such as a picked feature's body count or a missing-body status.
    pub detail: Option<&'a dyn Fn(usize) -> Option<String>>,
    /// Visual tone for a row when it is not already counted in `missing` (e.g. a suppressed or
    /// 0-body feature in `Warning`, or a missing body/feature in `Error`).
    pub tone: Option<&'a dyn Fn(usize) -> PickTone>,
    /// The first `missing` rows are saved picks that no longer find their geometry: drawn as errors.
    pub missing: usize,
    /// The row whose item is lit from the view (under the pointer there, or clicked again): drawn
    /// lit and scrolled into sight.
    pub lit: Option<usize>,
    /// A row's own turn in degrees, for a row that has one (a Frame Member's path line): shown in an angle box with
    /// a button that turns it another 90°.
    pub turn: Option<&'a dyn Fn(usize) -> Option<f64>>,
    /// The turn's button flips the row's item half a turn (⇅: an Endplate Connector's plate), not a quarter.
    pub flip: bool,
    /// How many rows show before the list scrolls; None: ten.
    pub rows: Option<u8>,
}
#[derive(Default)]
pub struct PickOutcome {
    /// The host presented the pick (a collapsed group presents none of its fields).
    pub shown: bool,
    pub activate: bool,
    /// `activate` or `clear` came from the keyboard, which stays on the pick field.
    pub by_keyboard: bool,
    pub chip_hovered: bool,
    pub clear: bool,
    pub toggle: bool,
    pub chain: Option<bool>,
    pub hovered: Option<usize>,
    pub removed: Option<usize>,
    /// A row's own turn set, in degrees.
    pub turned: Option<(usize, f64)>,
}
/// Which typeface-preview set a searchable font dropdown renders for its rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontPreview {
    /// Sketch text and plugin font fields (`Liberation Sans` built-in + installed families).
    Sketch,
    /// Weld symbol look (`Default`, `Proportional`, `Monospace` + installed families).
    Weld,
}

pub enum Accessory<'a> {
    TextAction {
        label: &'a str,
        value: &'a mut String,
        hint: &'a str,
        action: &'a str,
        target: &'a str,
        clicked: &'a mut bool,
    },
    IconChoice {
        label: &'a str,
        options: Vec<(&'a str, &'a str)>,
        selected: &'a mut usize,
    },
    ImageChoice {
        label: &'a str,
        titles: Vec<String>,
        images: Vec<Option<String>>,
        selected: &'a mut Option<usize>,
        placeholder: &'a str,
        search_hint: &'a str,
        preview: bool,
    },
    FilteredChoice {
        highlighted: &'a mut Option<String>,
        label: &'a str,
        value: &'a mut String,
        placeholder: &'a str,
        options: Vec<(&'a str, &'a str)>,
        pending: Option<&'a str>,
        font_preview: Option<FontPreview>,
    },
    /// A searchable list under headings. Its rows are made only while it is open.
    Grouped {
        label: &'a str,
        /// The text shown while it is closed.
        current: &'a str,
        /// The key of the row chosen now: two rows may show one text.
        current_key: &'a str,
        options: &'a dyn Fn() -> Vec<GroupedOption>,
        /// The key of the row the user picks.
        selected: &'a mut Option<String>,
    },
    Scroll {
        visible_rows: usize,
        children: Vec<Field<'a>>,
    },
    CheckRow {
        label: &'a str,
        items: Vec<(&'a str, &'a mut bool)>,
    },
    InitialFocus {
        label: &'a str,
        text: &'a mut String,
        expression: bool,
    },
    GeometryPick(&'a GeometryPick<'a>, &'a mut PickOutcome),

    /// The modes a tool works in, side by side over the form's width, each with its own explanation.
    Modes {
        label: &'a str,
        selected: &'a mut usize,
        options: Vec<ModeOption<'a>>,
    },
    Readouts {
        namespace: &'a str,
        /// Names that wrap to the width instead of a name and its value on one line: for names too
        /// long to cut short (a refusal's faces).
        wrapped: bool,
        /// The label of a [`Readout::action`] whose room each row has after Copy, with the button or
        /// without, so that the values of several readouts line up; empty for no such room.
        room: &'a str,
        rows: Vec<Readout>,
        chosen: &'a mut Option<usize>,
        hovered: &'a mut Option<usize>,
        /// The row whose [`Readout::action`] was pressed.
        acted: &'a mut Option<usize>,
    },
    ValidatedExpression {
        label: &'a str,
        value: &'a mut String,
        placeholder: &'a str,
        warning: Option<&'a str>,
        focused: &'a mut bool,
    },
    HoleChoices {
        label: &'a str,
        selected: &'a mut usize,
        options: &'a [&'a str],
        preview: &'a dyn Fn(usize) -> Option<HoleSection>,
    },
    HoleFigure {
        section: HoleSection,
        dimensions: Vec<(HoleDimension, &'a str, &'a mut String)>,
    },
    Dimension {
        label: Option<&'a str>,
        value: &'a mut String,
        placeholder: &'a str,
        unit: &'a str,
        focus: bool,
    },
    Palette {
        items: Vec<PaletteItem<'a>>,
        current: &'a str,
        more: &'a str,
        hint: &'a str,
        open: &'a mut bool,
        chosen: &'a mut Option<String>,
    },
    Notice {
        message: &'a str,
        icon: &'a str,
        severity: ResultSeverity,
        inspected: &'a mut bool,
        actions: Vec<(String, String)>,
        chosen: &'a mut Option<usize>,
    },
    List {
        items: Vec<CatalogItem>,
        selected: Option<&'a str>,
        chosen: &'a mut Option<String>,
        /// Set when the row was chosen by a double-click.
        activated: &'a mut bool,
        visible_rows: usize,
    },
    /// A named preset can be recalled, or the edited parameters saved over the selected entry.
    SavedChoice {
        label: &'a str,
        display: &'a str,
        count: usize,
        /// A host requests option captions when opening the list. Closed controls only read display.
        with_caption: &'a dyn Fn(usize, &mut dyn FnMut(&str)),
        active: Option<usize>,
        selected: &'a mut Option<usize>,
        /// Accessible action label, automation target, enabled state and save intent.
        save: Option<(&'a str, &'a str, bool, &'a mut bool)>,
    },
    Catalog {
        label: &'a str,
        current: &'a str,
        placeholder: &'a str,
        items: Vec<CatalogItem>,
        selected: &'a mut Option<String>,
        removed: &'a mut Option<String>,
        open: &'a mut bool,
    },
    PickList {
        label: &'a str,
        selected: &'a mut usize,
        choices: &'a [(&'a str, &'a str)],
    },
    Managed {
        locked: bool,
        children: Vec<Field<'a>>,
    },
    Swatches {
        items: Vec<Swatch>,
        chosen: &'a mut Option<String>,
        dragged: &'a mut Option<String>,
    },
    /// Samples in the middle of the panel, the last one a picker of a colour of the user's own.
    ColourGrid {
        items: Vec<Swatch>,
        chosen: &'a mut Option<String>,
        own: &'a mut [u8; 3],
        own_selected: bool,
        own_tip: &'a str,
    },
    ColorWheel {
        label: &'a str,
        rgb: &'a mut [u8; 3],
        activated: &'a mut bool,
    },
    ColorWheelToggle {
        label: &'a str,
        caption: &'a str,
        rgb: &'a mut [u8; 3],
        automatic: &'a mut bool,
        activated: &'a mut bool,
    },
    Paint {
        rgb: &'a mut [u8; 3],
        alpha: Option<&'a mut f64>,
        label: &'a str,
        caption: &'a str,
    },

    Checked {
        label: &'a str,
        value: &'a mut String,
        hint: &'a str,
        flagged: bool,
    },
    WeldSize(weld::SizeSection<'a>),
    /// A side view to scale with its dimensions, drawn by the host.
    Drawing(&'a Drawing),
    /// Choices told by small drawings, in a grid that scrolls.
    Tiles {
        tiles: Vec<Tile<'a>>,
        chosen: &'a mut Option<usize>,
    },
    /// Buttons in a row that wraps, by key and caption, one of them or none selected.
    Buttons {
        buttons: Vec<(&'a str, String)>,
        selected: Option<usize>,
        chosen: &'a mut Option<usize>,
    },
    WeldTexture {
        label: &'a str,
        pattern: Option<usize>,
        note: &'a str,
    },
    SpotLooks {
        labels: &'a [&'a str],
        selected: &'a mut usize,
        /// The looks greyed, which cannot be chosen now.
        off: &'a [usize],
    },
    /// A weld symbol's reference line between its two sides' fields: the arrow at its left end,
    /// the tail at its right, and an identification line (dashed) below it (`Some(true)`), above
    /// it (`Some(false)`) or none.
    WeldReferenceLine {
        dashed_below: Option<bool>,
        /// The leader ends in half an arrowhead, on one side of it, not in a whole one.
        half_arrow: bool,
        /// Whether the line has a tail.
        tail: bool,
    },
    GroupHeading(&'a str),
    InactiveGroup(&'a str),
    Disclosure {
        label: &'a str,
        expanded: &'a mut bool,
    },
    /// A three-dimensional object in the host's standard model viewer, with its ground grid
    /// and hover feedback. Section profiles and dimensioned drawings use their diagram elements.
    ModelPreview {
        resource: &'a str,
        fallback: &'a str,
    },
    LabeledToggle {
        label: &'a str,
        caption: &'a str,
        value: &'a mut bool,
    },
    BelowNote {
        label: &'a str,
        text: &'a str,
    },
    Removable {
        label: &'a str,
        summary: &'a str,
        tip: &'a str,
        remove: &'a mut bool,
    },
    CountedSection {
        label: &'a str,
        expanded: bool,
        count: usize,
        children: Vec<Field<'a>>,
    },
}

/// One choice of [`Accessory::Tiles`].
pub struct Tile<'a> {
    pub key: &'a str,
    pub name: &'a str,
    /// Told with the name when the pointer rests on it; empty: nothing.
    pub note: &'a str,
    pub selected: bool,
}

/// What [`Accessory::Drawing`] shows: outlines and dimensions in mm, x to the right and y up.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drawing {
    pub outlines: Vec<DrawingOutline>,
    pub dimensions: Vec<DrawingDimension>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DrawingInk {
    #[default]
    Part,
    Base,
    Weld,
    Hidden,
}

/// A closed outline is a convex piece and filled; pieces of one ink that touch are drawn as one shape. An open one is a line.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DrawingOutline {
    pub points: Vec<[f64; 2]>,
    pub closed: bool,
    pub ink: DrawingInk,
}

/// A dimension from one point to another. `offset` is the lane its line stands in: 1 is the nearest, a negative one is on the
/// other side; the host sets the lanes as far apart as its text needs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DrawingDimension {
    pub from: [f64; 2],
    pub to: [f64; 2],
    pub offset: f64,
    pub text: String,
}

/// Status, editable source text, and structured validation reports.
pub enum Content<'a> {
    /// A single choice in a long catalogue with localized section headings.
    GroupedChoice {
        label: &'a str,
        selected: &'a mut usize,
        options: &'a [&'a str],
        headings: &'a [(usize, &'a str)],
    },
    Disclosure {
        label: &'a str,
        default_open: bool,
        expanded: &'a mut bool,
    },
    Caption(&'a str),
    Note(&'a str),
    Error(&'a str),
    Divider,
    Heading(&'a str),
    ReadOnly(&'a str),
    Link {
        label: &'a str,
        url: &'a str,
    },
    Report(&'a [Report]),
    ReportSection {
        label: &'a str,
        rows: &'a dyn Fn() -> Vec<Report>,
    },
    Multiline {
        label: &'a str,
        value: &'a mut String,
        rows: usize,
        limit: usize,
        changed: &'a mut bool,
    },
    /// Filters the current results. Search keystrokes belong to this field, including Enter and Escape.
    Filter {
        label: &'a str,
        query: &'a mut String,
        placeholder: &'a str,
    },
}

#[derive(Clone, Debug)]
pub enum Report {
    Line(String, String),
    Error(String),
    Note(String, String),
    Section { id: String, label: String, expanded: bool, rows: Vec<Report> },
}

impl Report {
    pub fn line(id: &str, text: impl Into<String>) -> Self {
        Self::Line(id.to_owned(), text.into())
    }
}

/// One of a tool's [`Accessory::Modes`].
pub struct ModeOption<'a> {
    pub label: &'a str,
    pub target: &'a str,
    pub help: &'a str,
}

/// A named value that can be copied, selected or linked to an object under the pointer.
#[derive(Default)]
pub struct Readout {
    pub key: String,
    pub name: String,
    pub value: String,
    /// The value in a second unit, under it.
    pub secondary: Option<String>,
    pub copy_text: String,
    pub selected: Option<bool>,
    pub copy: bool,
    /// Drawn in the error colour: a row standing for something refused (a face the view rings
    /// in that colour while the row is under the pointer).
    pub flagged: bool,
    /// The row's own button at its end, such as Keep.
    pub action: Option<ReadoutAction>,
    /// A line under the row, such as why it has no value: in the error colour when `flagged`.
    pub note: Option<String>,
}

/// A button at the end of a [`Readout`]'s row. `{namespace}:{key}:{row key}` names it for
/// automation.
pub struct ReadoutAction {
    pub key: &'static str,
    pub label: String,
    /// Drawn in place of the label.
    pub icon: Option<&'static str>,
    /// What it does, or why it is off.
    pub help: String,
    pub enabled: bool,
}

/// Compound controls for selection, value groups, text formatting and tool options.
/// A choice illustrated by normalized line paths and discs, rendered by any host.
pub struct SymbolOption {
    pub key: String,
    pub label: String,
    pub help: String,
    pub lines: Vec<Vec<[f32; 2]>>,
    pub dots: Vec<([f32; 2], f32)>,
}

/// A grouped two-column result table with explanations for individual values.
#[derive(Default)]
pub struct ResultGroup {
    pub key: String,
    pub label: String,
    pub severity: ResultSeverity,
    pub rows: Vec<ResultRow>,
    /// Closed until it is opened: rows that need no attention.
    pub folded: bool,
}
#[derive(Default)]
pub struct ResultRow {
    pub label: String,
    pub value: String,
    pub help: String,
    /// What the two cells do not say, on a line of its own under them.
    pub note: Option<String>,
    /// The severity of this row, where it is not its group's.
    pub severity: Option<ResultSeverity>,
    /// What a click on the row picks ([`Control::Results`]); `None`: the row can't be picked.
    pub pick: Option<usize>,
}
/// The list of a [`Control::Results`].
pub struct ResultList<'a> {
    pub id: &'a str,
    /// Which answer this is, for a list that is filled again: another one starts at its top, with its
    /// groups as they come.
    pub answer: u64,
    pub columns: [&'a str; 2],
    /// The columns' shares of the width.
    pub widths: [f32; 2],
    pub groups: Vec<ResultGroup>,
    /// The row picked, by its [`ResultRow::pick`]; `None`: a list to read only.
    pub picked: Option<&'a mut Option<usize>>,
    /// Set when a row is clicked, also the one picked already.
    pub clicked: Option<&'a mut bool>,
    /// Whether to scroll to the picked row, as one picked for the user; off once it is seen.
    pub reveal: Option<&'a mut bool>,
}
impl Default for ResultList<'_> {
    fn default() -> Self {
        ResultList { id: "", answer: 0, columns: [""; 2], widths: [1.5, 1.0], groups: Vec::new(), picked: None, clicked: None, reveal: None }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ResultSeverity {
    #[default]
    Normal,
    Warning,
    Error,
}

/// User intents from time-based controls.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    Start,
    Back,
    Play,
    Stop,
    Forward,
    End,
}

/// A secondary operation on the current choice. Its reserved space aligns the options
/// even when the operation is hidden for another choice in the same group.
pub struct IconAction<'a> {
    pub icon: &'a str,
    pub label: &'a str,
    pub target: &'a str,
    pub visible: bool,
    pub clicked: &'a mut bool,
}

pub enum Control<'a> {
    Actions {
        buttons: Vec<(&'a str, &'a str, bool, &'a mut bool)>,
    },
    Playback {
        playing: bool,
        action: &'a mut Option<Transport>,
    },
    TimeSlider {
        label: &'a str,
        value: &'a mut f64,
        last: u32,
        changed: &'a mut bool,
        dragged: &'a mut bool,
    },
    Keyframes {
        label: &'a str,
        keys: Vec<u32>,
        last: u32,
        now: u32,
    },
    Plot {
        xs: &'a [f64],
        ys: &'a [f64],
        unit: &'a str,
        last: u32,
        now: f64,
        bands: &'a [[f64; 2]],
        seek: &'a mut Option<f64>,
    },
    SymbolChoices {
        label: &'a str,
        choices: Vec<SymbolOption>,
        selected: &'a mut usize,
    },
    Results(ResultList<'a>),
    FocusedExpression {
        id: &'a str,
        label: &'a str,
        value: &'a mut String,
        select_all: &'a mut bool,
    },
    Slider {
        label: &'a str,
        value: &'a mut f64,
        range: RangeInclusive<f64>,
        logarithmic: bool,
        format: fn(f64) -> String,
        changed: &'a mut bool,
    },
    Scrub {
        value: &'a mut f64,
        range: RangeInclusive<f64>,
        target: &'a str,
        changed: &'a mut bool,
    },
    MixedIcons {
        label: &'a str,
        options: Vec<(&'static str, &'static str, String)>,
        states: &'a [bool],
        caption: &'a str,
        chosen: &'a mut Option<usize>,
    },
    OptionRow {
        key: &'a str,
        label: &'a str,
        checked: bool,
        clicked: &'a mut bool,
    },
    Multiline {
        label: &'a str,
        value: &'a mut String,
        focus_all: &'a mut bool,
        help: &'a str,
        keyboard_hint: &'a str,
        handle: &'a str,
    },
    Search {
        id: &'a str,
        label: &'a str,
        current: &'a str,
        filter: &'a mut String,
        options: Vec<(&'a str, &'a str, Option<&'a str>)>,
        custom: Option<&'a str>,
        pending: Option<&'a str>,
        font_preview: Option<FontPreview>,
        chosen: &'a mut Option<String>,
    },
    Emphasis {
        label: &'a str,
        bold: &'a mut bool,
        italic: &'a mut bool,
        names: [&'a str; 2],
    },
    TextAlignment {
        label: &'a str,
        vertical: bool,
        selected: &'a mut usize,
        names: &'a [&'a str],
        targets: &'a [&'a str],
    },
    Pick {
        label: &'a str,
        text: &'a str,
        active: bool,
        filled: bool,
        tip: &'a str,
        clear_tip: &'a str,
        handles: [&'a str; 2],
        pick: &'a mut bool,
        clear: &'a mut bool,
    },
    Count {
        label: &'a str,
        value: &'a mut String,
        range: RangeInclusive<i64>,
        evaluate: &'a dyn Fn(&str) -> Option<f64>,
    },
    Pair {
        label: &'a str,
        values: [&'a mut String; 2],
        axes: [&'a str; 2],
        names: Option<[&'a str; 2]>,
    },
    TextPair {
        label: &'a str,
        captions: [&'a str; 2],
        values: [&'a mut String; 2],
        names: [&'a str; 2],
        hints: [&'a str; 2],
    },
    Icons {
        leading: Option<IconAction<'a>>,
        label: &'a str,
        selected: &'a mut usize,
        labels: &'a [&'static str],
        icons: &'a [&'static str],
        /// One option greyed, and why (its hover text): it takes no click.
        off: Option<(usize, &'a str)>,
    },
    Toggles {
        label: &'a str,
        items: Vec<(&'a str, &'a str, &'a mut bool)>,
    },
    /// Unlabelled segmented selector that spans the full form width (opt-in so existing
    /// labelled/unlabelled `Field::segments` rows keep their standard control-column layout).
    FullWidthSegments {
        selected: &'a mut usize,
        options: &'a [&'a str],
        targets: &'a [&'a str],
    },
}

/// Child fields keep their own identity scope under their parent.
impl<'a> Field<'a> {
    pub fn children(&self) -> &[Self] {
        match &self.element {
            Element::Section { children, .. }
            | Element::Reference { children, .. }
            | Element::Group { children, .. }
            | Element::Accessory(
                Accessory::Scroll { children, .. } | Accessory::CountedSection { children, .. } | Accessory::Managed { children, .. },
            ) => children,
            _ => &[],
        }
    }

    /// The child fields, to change.
    pub fn children_mut(&mut self) -> Option<&mut Vec<Self>> {
        match &mut self.element {
            Element::Section { children, .. }
            | Element::Reference { children, .. }
            | Element::Group { children, .. }
            | Element::Accessory(
                Accessory::Scroll { children, .. } | Accessory::CountedSection { children, .. } | Accessory::Managed { children, .. },
            ) => Some(children),
            _ => None,
        }
    }
}

/// Check an entire declaration, including initially collapsed groups, before displaying it.
/// The error identifies the parent path and offending ID. Local IDs may recur in distinct groups.
pub fn validate(fields: &[Field<'_>]) -> Result<(), String> {
    fn unique<'a>(ids: impl Iterator<Item = &'a str>, parent: &str) -> Result<(), String> {
        let mut seen = std::collections::BTreeSet::new();
        for id in ids {
            if id.trim().is_empty() || !seen.insert(id) {
                return Err(format!("invalid or repeated ID {id:?} in {parent:?}"));
            }
        }
        Ok(())
    }
    fn same_length(field: &str, values: usize, descriptions: usize, kind: &str) -> Result<(), String> {
        if values == descriptions { Ok(()) } else { Err(format!("field {field:?} declares {values} choices and {descriptions} {kind}")) }
    }
    fn check(fields: &[Field<'_>], path: &mut Vec<String>) -> Result<(), String> {
        let mut siblings = std::collections::BTreeSet::new();
        for field in fields {
            if field.id.trim().is_empty() {
                return Err(format!("empty field ID under {:?}", path));
            }
            if !siblings.insert(field.id) {
                return Err(format!("duplicate field ID {:?} under {:?}", field.id, path));
            }
            match &field.element {
                Element::Choice { options, targets: Some(targets), .. } if !targets.is_empty() => {
                    same_length(field.id, options.len(), targets.len(), "targets")?;
                    unique(targets.iter().copied(), field.id)?;
                }
                Element::Reference { label, .. } | Element::Group { label, .. } if label.trim().is_empty() => {
                    return Err(format!("group {:?} needs a label", field.id));
                }
                Element::Reference { delete: Some(action), .. } | Element::Group { delete: action, .. }
                    if action.target.trim().is_empty() || action.tooltip.trim().is_empty() =>
                {
                    return Err(format!("group {:?} needs a named delete action", field.id));
                }
                Element::Control(Control::Icons { labels, icons, leading, .. }) => {
                    same_length(field.id, labels.len(), icons.len(), "icons")?;
                    if leading.as_ref().is_some_and(|action| [action.icon, action.label, action.target].iter().any(|id| id.trim().is_empty())) {
                        return Err(format!("incomplete leading action for {:?}", field.id));
                    }
                }
                Element::Control(Control::MixedIcons { options, states, .. }) => same_length(field.id, options.len(), states.len(), "states")?,
                Element::Control(Control::Actions { buttons }) => unique(buttons.iter().map(|button| button.0), field.id)?,
                Element::Control(Control::FullWidthSegments { options, targets, .. }) if !targets.is_empty() => {
                    same_length(field.id, options.len(), targets.len(), "targets")?;
                    unique(targets.iter().copied(), field.id)?;
                }
                _ => {}
            }
            if !field.children().is_empty() {
                path.push(field.id.to_owned());
                check(field.children(), path)?;
                path.pop();
            }
        }
        Ok(())
    }
    check(fields, &mut Vec::new())
}
