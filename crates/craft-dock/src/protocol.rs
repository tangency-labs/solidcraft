//! The methods and notes of the presentation and feature layers (docs/docking-protocol.md,
//! Presentation and Features), each by its name, and the types they carry. They travel inside the
//! [envelope](crate::envelope); the [session](crate::session) agrees which features a session has.
//!
//! The channel never carries pixels or design data: pixels cross as shared GPU textures, design
//! data stays in the apps' own files.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::session::{CORE, Empty, compose, messages};

/// Feature `frames`: the desktop's shared textures, frames, size, visibility and input. A desktop
/// host requires it.
pub const FRAMES: (&str, u32) = ("frames", 1);

/// Feature `tool_sets`: the guest's tool sets (`tool_sets` in `session.hello`), the host's choice
/// (`tool_sets.set`) and the user's from inside the guest (`tool_sets.changed`).
pub const TOOL_SETS: (&str, u32) = ("tool_sets", 1);

/// Feature `document`: the host's File › Save reaches the guest (`document.save`), and the guest
/// says whether it has unsaved changes (`document.modified`).
pub const DOCUMENT: (&str, u32) = ("document", 2);

/// Feature `surfaces`: the guest offers parts of its interface it can draw on their own (`parts`
/// in `session.hello`), and the host places the ones it wants (`part.placed`, `part.removed`).
/// Each placed part has its own textures, frames and pointer input, named by [`Surface::Part`].
pub const SURFACES: (&str, u32) = ("surfaces", 1);

/// Feature `popups`: a placed part's menus and tooltips reach past the part. The host gives each
/// part its `room` (`part.placed`), the guest lays the part's popups out inside it and draws them
/// to [`Surface::Popups`], and says where (`popups.shown`).
pub const POPUPS: (&str, u32) = ("popups", 1);

/// Feature `layer3d`, version 1: the host's camera (`layer3d.camera`) and the guest's scene drawn
/// from it into the `Layer3d` part, which the host composites over its own view, in front of it
/// (the depth texture is version 2).
pub const LAYER3D: (&str, u32) = ("layer3d", 1);

/// Feature `commands`: the catalogues and runs both ways ([`crate::commands`]).
pub use crate::commands::COMMANDS;

/// Feature `design`: the host names its open design's file as the guest's geometry (`design.open`,
/// `design.change`, `design.close`). The file is named, never sent.
pub const DESIGN: (&str, u32) = ("design", 3);

/// Feature `view`: one view of the design in both apps (`view.set`, `view.changed`).
pub const VIEW: (&str, u32) = ("view", 1);

/// Feature `look`: the host's look as it resolved it, which the guest takes as its own (`look.set`).
pub const LOOK: (&str, u32) = ("look", 1);

/// Feature `keys`: the host's keyboard shortcuts for the actions both apps have, which the guest
/// follows while docked (`keys.set`; the actions are [`crate::keys::actions`]).
pub const KEYS: (&str, u32) = ("keys", 1);

/// Feature `clipboard`: what the user copies in the guest goes to the host's clipboard
/// (`clipboard.copied`), and a paste into the guest brings the host's (`clipboard.paste`).
pub const CLIPBOARD: (&str, u32) = ("clipboard", 1);

/// Feature `iframe`: the presentation on the web, the guest's own page in the host's `iframe`.
/// What a host on the web requires; the guest there lists it and none of the desktop's
/// presentation (`frames`, `surfaces`, `popups`, `layer3d`).
pub const IFRAME: (&str, u32) = ("iframe", 1);

/// Every feature this crate speaks, at the version it speaks: what a host lists.
pub const ALL: &[(&str, u32)] = &[
    CORE,
    FRAMES,
    TOOL_SETS,
    CLIPBOARD,
    DOCUMENT,
    SURFACES,
    POPUPS,
    LAYER3D,
    COMMANDS,
    DESIGN,
    VIEW,
    LOOK,
    KEYS,
    crate::undock::UNDOCK,
    crate::mcp::MCP,
];

/// What a host speaks in the browser: [`ALL`] with the `iframe` presentation for `frames` and
/// what goes with it (`clipboard`, `fences`, `ime`: the browser does that work), and without
/// `layer3d`: a page shares no depth with its host (docs/docking-protocol.md, "On the web").
/// `mcp`, `surfaces` and `popups` are not built on the web yet.
pub const WEB: &[(&str, u32)] = &[CORE, IFRAME, SURFACES, POPUPS, TOOL_SETS, DOCUMENT, COMMANDS, DESIGN, VIEW, LOOK, KEYS, crate::undock::UNDOCK];

/// What a host in the browser requires of a guest: its own page in the host's `iframe`.
pub const WEB_PRESENTATION: &[(&str, u32)] = &[IFRAME];

/// What a desktop host requires of a guest: it shows it through shared textures only.
pub const DESKTOP_PRESENTATION: &[(&str, u32)] = &[FRAMES];

/// The features' failure codes.
pub mod codes {
    /// `document.save`: the guest's save failed.
    pub const WRITE_FAILED: &str = "document.write_failed";
    /// `design.open`, `design.change`: the guest cannot read the design.
    pub const DESIGN_UNREADABLE: &str = "design.unreadable";
    /// `commands.run`: the command ran and failed.
    pub const COMMAND_FAILED: &str = "commands.failed";
    /// `commands.run`: the command cannot run now (`enabled` says why).
    pub const COMMAND_DISABLED: &str = "commands.disabled";
    /// `commands.run`: the side has no such command.
    pub const UNKNOWN_COMMAND: &str = "commands.unknown";
    /// `look.set`: the guest cannot take the look.
    pub const LOOK_REFUSED: &str = "look.refused";
    /// `look.set`: a newer look arrived before the guest took this one; the newer one is taken.
    pub const LOOK_REPLACED: &str = "look.replaced";
    /// `undock.out`: the guest cannot open a window of its own here.
    pub const UNDOCK_REFUSED: &str = "undock.refused";
    /// `mcp.tools`, `mcp.call`: the guest serves no tools.
    pub const MCP_NO_TOOLS: &str = "mcp.no_tools";
    /// `mcp.call`: the guest runs [`crate::mcp::MAX_CALLS`] calls already.
    pub const MCP_BUSY: &str = "mcp.busy";
    /// `mcp.call`: the call's roots are not folders the guest can keep it to.
    pub const MCP_ROOTS: &str = "mcp.roots";
    /// `keys.set`: a newer set arrived before the guest took this one; the newer one is taken.
    pub const KEYS_REPLACED: &str = "keys.replaced";
}

/// What a part of the guest's interface is, which says where a host puts it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Role {
    /// The tools of the tool set the host shows: the guest's ribbon (its tabs and buttons) without
    /// its workspace switcher, which is the host's. A host puts it in its own ribbon card.
    Ribbon,
    /// The guest's 3D scene only, from the host's camera, on a transparent background (feature
    /// `layer3d`). A host lays it over its own 3D view.
    Layer3d,
}

/// A part the guest can draw on its own.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    pub role: Role,
    /// One line a person or an agent reads.
    pub name: String,
}

/// Which of the guest's surfaces a message is about: the panel (its whole interface, less the
/// parts the host placed), or a placed part.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Surface {
    #[default]
    Panel,
    Part(Role),
    /// The open menus and tooltips of placed part `Role`, drawn on their own (feature `popups`).
    Popups(Role),
}

/// A size in physical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

/// The host's camera, for the `Layer3d` part: column-major 4 × 4 matrices. `view` maps the
/// design's coordinates in millimetres to eye space, `projection` eye space to clip space as the
/// host draws (wgpu's 0 to 1 depth); `reversed_z`: the near plane is at depth 1. On the wire each
/// matrix is 16 numbers, column by column, and `clear` a `Rect`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Camera {
    /// One more than the last camera's: the layer frames drawn from it name it.
    pub serial: u32,
    #[serde(with = "wire::matrix")]
    pub view: [[f32; 4]; 4],
    #[serde(with = "wire::matrix")]
    pub projection: [[f32; 4]; 4],
    pub reversed_z: bool,
    /// The part of the layer the host's own controls leave uncovered, `[x, y, width, height]` in
    /// the layer's points: where the guest puts what it draws besides its scene (a legend). The
    /// whole layer when absent.
    #[serde(default, with = "wire::rect", skip_serializing_if = "Option::is_none")]
    pub clear: Option<[f32; 4]>,
}

/// The host's look as it resolved it: dark or light, and every table a theme file sets, in the
/// theme file's own form (`solidcraft_ui_kit::theme_files`). `colors` holds every colour of the
/// shared kit's tokens by its theme-file name, each `#rrggbb` or `#rrggbbaa` (a list for the tokens
/// that hold several); `radii` the corner radii in points; `borders` and `icon_palette` the border
/// roles and icon colours. Each as a theme file writes it. A guest takes the names it knows and keeps its own
/// value for any it was not sent, so either side may know a name the other does not.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Look {
    pub dark: bool,
    pub colors: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub radii: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub borders: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub icon_palette: BTreeMap<String, Value>,
}

/// A key and the modifiers held with it, as a keyboard shortcut names it (feature `keys`). `key` is
/// the W3C `KeyboardEvent.key` value of the key pressed with no modifier; `command` is the
/// platform's command key (Command on macOS, Control elsewhere), `ctrl` Control held besides it
/// on macOS. [`crate::input::chord_of`] and [`crate::input::shortcut_of`] convert egui's.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Chord {
    pub key: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub command: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ctrl: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub alt: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shift: bool,
}

/// The keys of each action the host has, by the action's id ([`crate::keys::actions`]): all its
/// keys, the first the one menus show; none when the user took its key away.
pub type Bindings = BTreeMap<String, Vec<Chord>>;

/// Which world axis is up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum UpAxis {
    #[default]
    Z,
    Y,
}

/// How the design is drawn: the host's visual styles, in its order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VisualStyle {
    #[default]
    ShadedWithEdges,
    Shaded,
    Wireframe,
    ShadedWithHiddenEdges,
}

/// The origin plane the workspace grid lies on, in the up axis's frame. The ground unless the view
/// is nearly edge-on to it; then the upright plane facing the view (`solidcraft_engine::view::
/// grid_plane`, which both apps run: the plane last drawn is what its hysteresis needs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum GridPlane {
    #[default]
    Ground,
    /// Facing a Front or Back view.
    Xz,
    /// Facing a Left or Right view.
    Yz,
}

/// The workspace grid: whether it shows and where. Its spacing, levels and fading are not sent:
/// both apps compute them from the view with the same rules (`solidcraft_viewport::grid`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Grid {
    pub shown: bool,
    pub plane: GridPlane,
    /// The plane turns upright when the ground is seen edge-on (`plane` is the one last drawn);
    /// off, the grid stays on the ground.
    #[serde(default)]
    pub follows_view: bool,
    /// The box the host's picture keeps in view, `[min, max]` in the view's unit: its far plane, by
    /// which the grid fades out, comes from it and the camera (`solidcraft_viewport::Camera::
    /// clip_bounds`), so the guest fades the grid where the host would at any view. `None`: the
    /// guest's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<[[f64; 3]; 2]>,
}

/// One view of the design: an orbit camera, how the design is drawn, and the grid. Lengths are in
/// the host's unit, `unit` metres each (0.001: millimetres).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViewState {
    /// The point the view orbits about.
    pub target: [f64; 3],
    /// Radians: about the up axis from the front, above the ground plane, about the line of sight.
    pub yaw: f64,
    pub pitch: f64,
    pub roll: f64,
    /// Target to eye.
    pub distance: f64,
    /// Vertical field of view, radians; 0: orthographic, half as high as 0.4 × `distance`.
    pub fov: f64,
    pub up: UpAxis,
    pub style: VisualStyle,
    pub grid: Grid,
    /// Metres per length unit.
    pub unit: f64,
}

/// How a save the host asked for ended, when it did not fail.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SaveOutcome {
    /// Its work is on disk, at `path`.
    Saved { path: String },
    /// Its work had no file yet and the user cancelled choosing one.
    Cancelled,
}

/// Identifies the GPU the host renders on. The guest must open the same one: a texture can only
/// be shared between two devices on the same physical adapter.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdapterId {
    /// `wgpu::Backend` as text (`Vulkan`, `Metal`, `Dx12`).
    pub backend: String,
    pub vendor: u32,
    pub device: u32,
    pub name: String,
}

impl AdapterId {
    pub fn of(adapter: &wgpu::Adapter) -> Self {
        let info = adapter.get_info();
        Self { backend: format!("{:?}", info.backend), vendor: info.vendor, device: info.device, name: info.name }
    }
}

/// A named group of tools a guest can show or hide. The guest defines them; the host picks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSet {
    pub id: String,
    pub name: String,
    /// One line an agent (or a person) reads to decide whether to switch the set on.
    pub description: String,
}

/// A shared texture's pixel format.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Format {
    /// Colour, alpha premultiplied ([`crate::surface::FORMAT`]).
    Bgra8Unorm,
}

/// How one shared texture reaches the other process.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextureHandle {
    /// Linux: Vulkan memory exported as an opaque file descriptor, which travels beside the
    /// message (SCM_RIGHTS).
    VulkanMemory { allocation_size: u64, memory_type_index: u32 },
    /// Windows: a Direct3D 12 shared NT handle, as its value in the guest's handle table. The
    /// host duplicates it out of the guest process, which it started and so holds a handle to.
    Dx12Resource { handle: u64 },
    /// macOS: the id of a global IOSurface.
    IoSurfaceGlobal { id: u32 },
}

/// A pointer button.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Button {
    Primary,
    Secondary,
    Middle,
    Back,
    Forward,
}

/// What a scroll's `delta` counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScrollUnit {
    Points,
    Lines,
    Pages,
}

/// What the pointer did, at positions in points of the surface.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum PointerEvent {
    Enter { pos: [f32; 2] },
    Leave,
    Move { pos: [f32; 2] },
    Button { pos: [f32; 2], button: Button, pressed: bool },
    Scroll { delta: [f32; 2], unit: ScrollUnit },
    Pinch { factor: f32 },
}

/// The modifier keys held. The guest maps them to its own command key (meta on macOS, ctrl
/// elsewhere).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub meta: bool,
}

/// What the guest's features add to `session.hello`: its tool sets (feature `tool_sets`) and the
/// parts it can draw on their own (feature `surfaces`), each present when it lists the feature.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelloFields {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_sets: Option<Vec<ToolSet>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parts: Option<Vec<Part>>,
}

/// What the presentation adds to the answer to `session.hello`: the panel as the guest first draws
/// it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WelcomeFields {
    pub display: Display,
}

/// The panel as the guest first draws it. `adapter` is the GPU the host draws on, on the desktop.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Display {
    pub size: Size,
    pub scale: f32,
    pub dark: bool,
    pub shown: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapter: Option<AdapterId>,
}

/// A feature's handshake fields as the JSON object the session carries.
pub fn fields_of<T: Serialize>(fields: &T) -> crate::Result<serde_json::Map<String, Value>> {
    match serde_json::to_value(fields) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(other) => Err(crate::Error(format!("handshake fields must be an object, not {other}"))),
        Err(e) => Err(crate::Error(format!("handshake fields did not write: {e}"))),
    }
}

/// A feature's handshake fields read from the JSON object the session carries.
pub fn read_fields<T: serde::de::DeserializeOwned>(fields: &serde_json::Map<String, Value>) -> Result<T, String> {
    serde_json::from_value(Value::Object(fields.clone())).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------------------------
// Params
// ---------------------------------------------------------------------------------------------

/// `surface.resize`: the panel's new size, numbered so the frame drawn for it can name it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Resize {
    pub serial: u32,
    pub size: Size,
    pub scale: f32,
    /// The part of the panel the host's own controls leave uncovered, `[x, y, width, height]` in
    /// the panel's points; the whole panel when absent.
    #[serde(default, with = "wire::rect", skip_serializing_if = "Option::is_none")]
    pub clear: Option<[f32; 4]>,
    /// Where the panel lies in the guest's page, `[x, y]` in points from the page's top-left (the
    /// `iframe` presentation, whose one page holds the panel and every placed part); at the page's
    /// corner when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[f32; 2]>,
}

/// `surface.shown`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shown {
    pub shown: bool,
}

/// `texture.added`: a texture the guest made, by an id of its choosing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextureAdded {
    pub id: u32,
    pub size: Size,
    pub format: Format,
    pub handle: TextureHandle,
}

/// `texture.removed` and `texture.released`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextureId {
    pub id: u32,
}

/// `frame.ready`: from the host's next frame on, `surface` shows texture `texture`, whose top-left
/// `size` the frame fills.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameReady {
    pub surface: Surface,
    pub texture: u32,
    pub size: Size,
    /// The serial of the last `surface.resize` (or `part.placed`) the guest drew for, 0 before any.
    pub size_for: u32,
    /// The camera a `Layer3d` frame was drawn from; 0 on every other surface.
    #[serde(default)]
    pub camera: u32,
}

/// `frame.next`: the host's frame time, in milliseconds of an arbitrary start.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameNext {
    pub time_ms: u32,
}

/// `part.placed`: the host shows part `role` on its own, at `size` and `scale`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartPlaced {
    pub role: Role,
    pub serial: u32,
    pub size: Size,
    pub scale: f32,
    /// Where the part's popups may go (feature `popups`): `[x, y, width, height]` in the part's
    /// points, from its top-left corner, around the part. The part alone when absent.
    #[serde(default, with = "wire::rect", skip_serializing_if = "Option::is_none")]
    pub room: Option<[f32; 4]>,
    /// Where the part lies in the guest's page, `[x, y]` in points from the page's top-left (the
    /// `iframe` presentation: the guest draws the part there in its page). Absent where each
    /// surface has frames of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[f32; 2]>,
}

/// `part.removed`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartRemoved {
    pub role: Role,
}

/// `popups.shown`: part `role`'s open menus and tooltips cover `rect`, in the part's points; none
/// is open when absent.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PopupsShown {
    pub role: Role,
    #[serde(default, with = "wire::rect", skip_serializing_if = "Option::is_none")]
    pub rect: Option<[f32; 4]>,
}

/// `view.set` and `view.changed`. In `view.changed`, `serial` is the last `view.set` the guest took.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViewSet {
    pub serial: u32,
    pub view: ViewState,
}

/// `tool_sets.set` and `tool_sets.changed`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSets {
    pub enabled: Vec<String>,
}

/// `document.modified`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Modified {
    pub modified: bool,
}

/// `design.open`: the design the guest's geometry comes from now, by its name, and the bodies the
/// user works on (empty: all). Its file's `size` bytes travel beside the message, on every
/// platform; `path` is where the host keeps that file on the same computer (the desktop), for the
/// guest's model to refer to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesignOpen {
    pub name: String,
    pub bodies: Vec<String>,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// `design.change`: the same design changed; take it again (its file beside the message, as with
/// `design.open`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesignChange {
    pub bodies: Vec<String>,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// `look.set`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LookSet {
    pub look: Look,
}

/// `keys.pressed`: a key of `action`, whose command the host owns, was pressed in the guest; the host
/// runs the action as if the key had been pressed in its own window.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyPressed {
    pub action: String,
}

/// `keys.set`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeysSet {
    pub bindings: Bindings,
}

/// The answer to `keys.set`: the actions the guest bound to the host's keys, and the ones it has
/// no command for, each with why.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeysTaken {
    pub applied: Vec<String>,
    pub refused: BTreeMap<String, String>,
}

/// `input.pointer`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PointerInput {
    pub surface: Surface,
    pub event: PointerEvent,
    pub modifiers: Modifiers,
}

/// `input.key`: `code` the physical key and `key` the logical key, as the W3C UI Events
/// `KeyboardEvent.code` and `KeyboardEvent.key` values.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyInput {
    pub code: String,
    pub key: String,
    pub pressed: bool,
    pub repeat: bool,
    pub modifiers: Modifiers,
}

/// `input.text`: typed text outside an input method's composition.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextInput {
    pub text: String,
}

/// `clipboard.copied` and `clipboard.paste`: the text copied, or pasted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Clipboard {
    pub text: String,
}

/// `input.focus`: whether the guest has the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Focus {
    pub focused: bool,
}

// ---------------------------------------------------------------------------------------------
// The messages each side sends
// ---------------------------------------------------------------------------------------------

messages! {
    /// The notes a host sends.
    pub enum HostNote {
        "tool_sets.set" (TOOL_SETS) => ToolSetsSet(ToolSets),
        // Every presentation's (`frames` and `iframe` alike), so every session's.
        "surface.resize" (CORE) => Resize(Resize),
        "surface.shown" (CORE) => Shown(Shown),
        "texture.released" (FRAMES) => TextureReleased(TextureId),
        "frame.next" (FRAMES) => FrameNext(FrameNext),
        "input.pointer" (FRAMES) => Pointer(PointerInput),
        "input.key" (FRAMES) => Key(KeyInput),
        "input.text" (FRAMES) => Text(TextInput),
        "input.focus" (FRAMES) => Focus(Focus),
        "part.placed" (SURFACES) => PartPlaced(PartPlaced),
        "part.removed" (SURFACES) => PartRemoved(PartRemoved),
        "layer3d.camera" (LAYER3D) => Camera(Camera),
        "view.set" (VIEW) => ViewSet(ViewSet),
        "design.close" (DESIGN) => DesignClose(Empty),
        "clipboard.paste" (CLIPBOARD) => Paste(Clipboard),
    }
}

messages! {
    /// The notes a guest sends.
    pub enum GuestNote {
        "tool_sets.changed" (TOOL_SETS) => ToolSetsChanged(ToolSets),
        "texture.added" (FRAMES) => TextureAdded(TextureAdded),
        "texture.removed" (FRAMES) => TextureRemoved(TextureId),
        "frame.ready" (FRAMES) => FrameReady(FrameReady),
        "frame.request" (FRAMES) => FrameRequest(Empty),
        "popups.shown" (POPUPS) => PopupsShown(PopupsShown),
        "view.changed" (VIEW) => ViewChanged(ViewSet),
        "document.modified" (DOCUMENT) => Modified(Modified),
        "clipboard.copied" (CLIPBOARD) => Copied(Clipboard),
        "keys.pressed" (KEYS) => KeyPressed(KeyPressed),
        // Every presentation's: the guest has drawn the host's surfaces once since the session
        // began (its first frame of them), so the host may show it.
        "surface.drawn" (CORE) => Drawn(Empty),
    }
}

messages! {
    /// The requests a host sends.
    pub enum HostRequest {
        "document.save" (DOCUMENT) => Save(Empty) -> SaveOutcome,
        "design.open" (DESIGN) => DesignOpen(DesignOpen) -> Empty,
        "design.change" (DESIGN) => DesignChange(DesignChange) -> Empty,
        "look.set" (LOOK) => LookSet(LookSet) -> Empty,
        "keys.set" (KEYS) => KeysSet(KeysSet) -> KeysTaken,
    }
}

compose! {
    /// Everything a host may send a guest as a request: what a guest's side reads.
    pub enum AnyHostRequest {
        Base(HostRequest),
        Commands(crate::commands::Request),
        Undock(crate::undock::HostRequest),
        Mcp(crate::mcp::HostRequest),
    }
}

compose! {
    /// Everything a host may send a guest as a note.
    pub enum AnyHostNote {
        Base(HostNote),
        Commands(crate::commands::Note),
    }
}

compose! {
    /// Everything a guest may send a host as a request: what a host's side reads.
    pub enum AnyGuestRequest {
        Commands(crate::commands::Request),
    }
}

compose! {
    /// Everything a guest may send a host as a note.
    pub enum AnyGuestNote {
        Base(GuestNote),
        Commands(crate::commands::Note),
        Undock(crate::undock::GuestNote),
        Mcp(crate::mcp::GuestNote),
    }
}

/// How the wire writes what the crate keeps in plain arrays.
pub(crate) mod wire {
    /// A column-major 4 × 4 matrix as its 16 numbers, column by column.
    pub mod matrix {
        use serde::{Deserialize, Deserializer, Serialize, Serializer};

        pub fn serialize<S: Serializer>(matrix: &[[f32; 4]; 4], serializer: S) -> Result<S::Ok, S::Error> {
            matrix.as_flattened().serialize(serializer)
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<[[f32; 4]; 4], D::Error> {
            let flat = <[f32; 16]>::deserialize(deserializer)?;
            Ok(std::array::from_fn(|column| std::array::from_fn(|row| flat[column * 4 + row])))
        }
    }

    /// `[x, y, width, height]` as a `Rect`, `{ x, y, width, height }`.
    pub mod rect {
        use serde::{Deserialize, Deserializer, Serialize, Serializer};

        #[derive(Serialize, Deserialize)]
        struct Rect {
            x: f32,
            y: f32,
            width: f32,
            height: f32,
        }

        pub fn serialize<S: Serializer>(rect: &Option<[f32; 4]>, serializer: S) -> Result<S::Ok, S::Error> {
            rect.map(|[x, y, width, height]| Rect { x, y, width, height }).serialize(serializer)
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<[f32; 4]>, D::Error> {
            Ok(Option::<Rect>::deserialize(deserializer)?.map(|Rect { x, y, width, height }| [x, y, width, height]))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use serde_json::Value;

    use super::{AnyGuestNote, AnyGuestRequest, AnyHostNote, AnyHostRequest, HelloFields, WelcomeFields, fields_of, read_fields};
    use crate::envelope::{self, Cancel, Envelope, Note, Progress, Request, Response};
    use crate::session::{self, Empty, Goodbye, Hello, Message, SessionError, Welcome};

    /// The protocol's document, whose wire examples follow the `wire-examples` marker.
    const DOCUMENT: &str = include_str!("../../../docs/docking-protocol.md");

    /// `value` read as `T` and written again.
    fn again<T: serde::Serialize + serde::de::DeserializeOwned>(value: Value) -> Result<Value, String> {
        let typed: T = serde_json::from_value(value).map_err(|e| e.to_string())?;
        serde_json::to_value(typed).map_err(|e| e.to_string())
    }

    /// A hello read with its features' fields typed, and written again.
    fn hello_again(params: Value) -> Result<Value, String> {
        let mut hello: Hello = serde_json::from_value(params).map_err(|e| e.to_string())?;
        hello.fields = fields_of(&read_fields::<HelloFields>(&hello.fields)?).map_err(|e| e.0)?;
        serde_json::to_value(hello).map_err(|e| e.to_string())
    }

    /// A welcome read with its features' fields typed, and written again.
    fn welcome_again(result: Value) -> Result<Value, String> {
        let mut welcome: Welcome = serde_json::from_value(result).map_err(|e| e.to_string())?;
        welcome.fields = fields_of(&read_fields::<WelcomeFields>(&welcome.fields)?).map_err(|e| e.0)?;
        serde_json::to_value(welcome).map_err(|e| e.to_string())
    }

    /// A request's params read as `sender`'s method and written again.
    fn params_again(sender: &str, method: &str, params: Value) -> Result<Value, String> {
        match method {
            session::HELLO => hello_again(params),
            session::CLOSE | session::PING => again::<Empty>(params),
            _ if sender == "host" => AnyHostRequest::decode(method, params).map_err(|e| format!("{e:?}"))?.params().map_err(|e| e.0),
            _ => AnyGuestRequest::decode(method, params).map_err(|e| format!("{e:?}"))?.params().map_err(|e| e.0),
        }
    }

    /// A note's params read as `sender`'s note and written again.
    fn note_again(sender: &str, note: &str, params: Value) -> Result<Value, String> {
        match note {
            envelope::CANCEL => again::<Cancel>(params),
            envelope::PROGRESS => again::<Progress>(params),
            session::GOODBYE => again::<Goodbye>(params),
            session::ERROR => again::<SessionError>(params),
            _ if sender == "host" => AnyHostNote::decode(note, params).map_err(|e| format!("{e:?}"))?.params().map_err(|e| e.0),
            _ => AnyGuestNote::decode(note, params).map_err(|e| format!("{e:?}"))?.params().map_err(|e| e.0),
        }
    }

    /// A result read as the result of `asker`'s `method` and written again.
    fn result_again(asker: &str, method: &str, result: Value) -> Result<Value, String> {
        match method {
            session::HELLO => welcome_again(result),
            session::CLOSE | session::PING => again::<Empty>(result),
            _ if asker == "host" => AnyHostRequest::result_again(method, result).ok_or("an unknown method")?,
            _ => AnyGuestRequest::result_again(method, result).ok_or("an unknown method")?,
        }
    }

    /// Every line of the document's version 2 session is a message its sender sends, exactly as it
    /// sends it: read as the method or note it names (a response as the result of the request it
    /// answers) and written again, it comes out the same.
    #[test]
    fn the_examples_in_the_document_are_messages() {
        let after = DOCUMENT.split_once("<!-- wire-examples -->").expect("the document's wire examples").1;
        let block = after.split_once("```\n").and_then(|(_, rest)| rest.split_once("```")).expect("the block after the marker").0;
        // The open requests of each side, by id: a response is read as its method's result.
        let mut open: HashMap<(&str, u64), String> = HashMap::new();
        let mut count = 0;
        for line in block.lines() {
            let (sender, json) = line.split_once(' ').expect("a sender and a message");
            assert!(sender == "host" || sender == "guest", "{line}: `{sender}` sends nothing");
            let json = json.trim_start();
            let written: Value = serde_json::from_str(json).unwrap_or_else(|e| panic!("{line}: {e}"));
            let envelope: Envelope = serde_json::from_str(json).unwrap_or_else(|e| panic!("{line}: {e}"));
            let again = match envelope {
                Envelope::Request(Request { req, method, params, timeout_ms }) => {
                    let params = params_again(sender, &method, params).unwrap_or_else(|e| panic!("{line}: {e}"));
                    open.insert((sender, req), method.clone());
                    Envelope::Request(Request { req, method, params, timeout_ms })
                }
                Envelope::Note(Note { note, params }) => {
                    let params = note_again(sender, &note, params).unwrap_or_else(|e| panic!("{line}: {e}"));
                    Envelope::Note(Note { note, params })
                }
                Envelope::Response(Response { res, outcome }) => {
                    let asker = if sender == "guest" { "host" } else { "guest" };
                    let method = open.remove(&(asker, res)).unwrap_or_else(|| panic!("{line}: answers no open request"));
                    let outcome = outcome.map(|result| result_again(asker, &method, result).unwrap_or_else(|e| panic!("{line}: {e}")));
                    Envelope::response(res, outcome)
                }
            };
            assert_eq!(serde_json::to_value(again).expect("an envelope writes"), written, "{line}");
            count += 1;
        }
        assert!(open.is_empty(), "requests left unanswered: {open:?}");
        assert!(count > 10, "the session has {count} messages");
    }
}
