//! The messages on the control channel. Each is one length-prefixed JSON value (see `channel`).
//!
//! The channel carries lifecycle, frame handoff, input and tool sets. It never carries pixels or
//! design data: pixels cross as shared GPU textures, design data stays in the apps' own files.

use serde::{Deserialize, Serialize};

/// Bumped on any incompatible change. Host and guest must agree exactly in this prototype.
pub const PROTOCOL_VERSION: u32 = 1;

/// Feature `document`, version 1: the host's File › Save reaches the guest (`Save` / `Saved`).
/// A guest lists the features it speaks in `Hello`; the host sends nothing of a feature the guest
/// did not list (docs/embedding-protocol.md, Features).
pub const DOCUMENT: (&str, u32) = ("document", 1);

/// Feature `surfaces`, version 1: the guest offers parts of its interface it can draw on their own
/// (`parts` in `Hello`), and the host places the ones it wants (`PartPlaced`, `PartRemoved`). Each
/// placed part has its own textures, frames and pointer input, named by [`Surface::Part`].
pub const SURFACES: (&str, u32) = ("surfaces", 1);

/// Feature `popups`, version 1: a placed part's menus and tooltips reach past the part. The host
/// gives each part its `room` (`PartPlaced`), the guest lays the part's popups out inside it and
/// draws them to [`Surface::Popups`], and says where (`PopupsShown`); the host shows them over
/// everything else and sends the pointer over them to the part.
pub const POPUPS: (&str, u32) = ("popups", 1);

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

/// Feature `layer3d`, version 1: the host's camera (`Camera`) and the guest's scene drawn from it
/// into the `Layer3d` part, which the host composites over its own view. This prototype's layer
/// has no depth texture yet: the host lays it in front.
pub const LAYER3D: (&str, u32) = ("layer3d", 1);

/// The host's camera, for the `Layer3d` part: column-major 4 × 4 matrices. `view` maps the
/// design's coordinates in millimetres to eye space, `projection` eye space to clip space as the
/// host draws (wgpu's 0 to 1 depth); `reversed_z`: the near plane is at depth 1.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Camera {
    /// One more than the last camera's: the layer frames drawn from it name it.
    #[serde(default)]
    pub serial: u32,
    pub view: [[f32; 4]; 4],
    pub projection: [[f32; 4]; 4],
    pub reversed_z: bool,
    /// The part of the layer the host's own controls leave uncovered, `[x, y, width, height]` in
    /// the layer's points: where the guest puts what it draws besides its scene (a legend). The
    /// whole layer when absent.
    #[serde(default)]
    pub clear: Option<[f32; 4]>,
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

/// Feature `commands`, version 1: the host runs one of the guest's own commands (`Run`), the way
/// the guest's control channel would, and gets its reply (`Ran`): one control layer for both apps.
pub const COMMANDS: (&str, u32) = ("commands", 1);

/// Feature `design`, version 1: the host names its open design's file as the guest's geometry
/// (`DesignOpened`, `DesignChanged`, `DesignClosed`), and the guest answers (`DesignTaken`,
/// `DesignRefused`). The file is named, never sent.
pub const DESIGN: (&str, u32) = ("design", 1);

/// Feature `view`, version 1: one view of the design in both apps. The host sends its view
/// (`View`) when the guest's viewport takes over and when the host changes it there; the guest sends
/// the user's changes back (`ViewChanged`), so going back to the host's design keeps the view.
pub const VIEW: (&str, u32) = ("view", 1);

/// Feature `look`, version 1: the host's look as it resolved it (its theme, the user's accent and
/// colour vision mode applied), which the guest takes as its own, so the two apps look one
/// (`Look`, `LookTaken`).
pub const LOOK: (&str, u32) = ("look", 1);

/// The host's look: dark or light, and every colour of the shared kit's tokens by the name a theme
/// file gives it (`solidcraft_ui_kit::theme_files::keys`), each as `#rrggbbaa` (a list for the
/// tokens that hold several). A guest takes the names it knows and keeps its own colour for any it
/// was not sent, so either side may know a token the other does not.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Look {
    pub dark: bool,
    pub colors: std::collections::BTreeMap<String, Vec<String>>,
}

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

/// How the guest answered `Save`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SaveOutcome {
    /// Its work is on disk, at `path`.
    Saved { path: String },
    /// Its work had no file yet and the user cancelled choosing one.
    Cancelled,
    /// It could not save, for `reason`.
    Failed { reason: String },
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

/// How one shared texture reaches the other process.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum SurfaceHandle {
    /// Linux: Vulkan memory exported as an opaque file descriptor. The descriptor itself travels
    /// beside the message (SCM_RIGHTS), in the same order as the handles.
    VulkanOpaqueFd { allocation_size: u64, memory_type_index: u32 },
    /// Windows: a Direct3D 12 shared NT handle, as its value in the guest's handle table. The
    /// host duplicates it out of the guest process, which it started and so holds a handle to.
    Dx12SharedHandle { handle: u64 },
    /// macOS: the id of a global IOSurface.
    IoSurface { id: u32 },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum GuestToHost {
    /// First message. The guest says who it is and what it offers.
    Hello {
        protocol: u32,
        app: String,
        tool_sets: Vec<ToolSet>,
        /// The features beyond the core messages the guest speaks, with their versions. Absent
        /// from guests older than the field, which speak none.
        #[serde(default)]
        features: Vec<(String, u32)>,
        /// The parts it can draw on their own (feature `surfaces`).
        #[serde(default)]
        parts: Vec<Part>,
    },
    /// The pool of shared textures the guest will draw into. Sent after `Welcome` and after every
    /// `Resize`. `generation` goes up by one each time; frames name the generation they belong to.
    SurfaceSet {
        /// The surface the pool belongs to; the panel for guests older than the field.
        #[serde(default)]
        surface: Surface,
        generation: u32,
        width: u32,
        height: u32,
        textures: Vec<SurfaceHandle>,
    },
    /// Texture `index` of `generation` holds a finished frame in its top-left `width` × `height`
    /// pixels (textures are made larger than the panel so a resize rarely needs new ones). The
    /// guest has waited for its GPU work to end and will not touch that texture again until the
    /// host releases it.
    FrameReady {
        #[serde(default)]
        surface: Surface,
        /// The serial of the camera a `Layer3d` frame was drawn from (feature `layer3d`); 0 for
        /// every other surface.
        #[serde(default)]
        camera: u32,
        generation: u32,
        index: u32,
        width: u32,
        height: u32,
    },
    /// The user changed the tool sets from inside the guest.
    ToolSetsChanged {
        enabled: Vec<String>,
    },
    Goodbye,
    /// The guest has something new to draw (an animation, input, a change) and asks for one
    /// `DrawNext`. It draws on the host's frames, not on a timer of its own.
    RequestFrame,
    /// The answer to `Save { serial }` (feature `document`).
    Saved {
        serial: u32,
        outcome: SaveOutcome,
    },
    /// The guest opened the design of `DesignOpened` or `DesignChanged` number `serial` (feature
    /// `design`).
    DesignTaken {
        serial: u32,
    },
    /// The guest could not open that design, for `reason` (feature `design`).
    DesignRefused {
        serial: u32,
        reason: String,
    },
    /// The answer to `Run { serial }` (feature `commands`): the command's reply, or its error.
    Ran {
        serial: u32,
        result: Result<serde_json::Value, String>,
    },
    /// Part `role`'s open menus and tooltips cover `rect`, `[x, y, width, height]` in the part's
    /// points inside its room, and are drawn to `Surface::Popups(role)` (feature `popups`); `None`:
    /// none is open. Sent when it changes, before the frame that draws the popups there.
    PopupsShown {
        role: Role,
        rect: Option<[f32; 4]>,
    },
    /// The guest took the host's `Look` number `serial` as its own, or could not, for `reason`
    /// (feature `look`).
    LookTaken {
        serial: u32,
        result: Result<(), String>,
    },
    /// The user changed the view in the guest's viewport (feature `view`). `serial` is the last
    /// `View` the guest had taken: a host that has sent a newer one since drops it.
    ViewChanged {
        serial: u32,
        view: ViewState,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum HostToGuest {
    /// Reply to `Hello`: everything the guest needs before its first frame.
    Welcome {
        protocol: u32,
        adapter: AdapterId,
        width: u32,
        height: u32,
        pixels_per_point: f32,
        dark_mode: bool,
        /// Tool sets to show. Empty means "the guest's own embedded default".
        tool_sets: Vec<String>,
    },
    Resize {
        width: u32,
        height: u32,
        pixels_per_point: f32,
        /// The part of the panel the host's own controls leave uncovered, `[x, y, width, height]`
        /// in the panel's points: the host lays its controls over the panel (a floating ribbon), so
        /// the guest's view fills the whole panel, as the host's own view fills its area, and the
        /// guest keeps what it draws over its view (cards, bars, a legend) inside this part. The
        /// whole panel when absent. A host sends `Resize` again when only this changes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clear: Option<[f32; 4]>,
    },
    /// The host no longer shows this texture; the guest may draw into it again.
    FrameRelease {
        #[serde(default)]
        surface: Surface,
        generation: u32,
        index: u32,
    },
    /// Input for one of the guest's surfaces, already in that surface's coordinates (points).
    Input {
        events: Vec<egui::Event>,
        focused: bool,
        #[serde(default)]
        surface: Surface,
    },
    ToolSetsSet {
        enabled: Vec<String>,
    },
    Close,
    /// The answer to `RequestFrame`, sent at the start of a host frame that shows the guest, so
    /// the guest draws once per host frame and in step with it. `time_ms` is the host's clock
    /// since it started the guest, for animation.
    DrawNext {
        time_ms: u32,
    },
    /// The user saved in the host: the guest saves its own work too, and answers `Saved` with the
    /// same `serial` (feature `document`). A guest with no file yet asks for one in its panel.
    Save {
        serial: u32,
    },
    /// The host shows part `role` on its own, at this size (physical pixels) and scale; sent again
    /// when that changes (feature `surfaces`). The guest draws it into its own textures from its next
    /// frame on, and no longer inside the panel.
    PartPlaced {
        role: Role,
        width: u32,
        height: u32,
        pixels_per_point: f32,
        /// Where the part's popups may go (feature `popups`): `[x, y, width, height]` in the part's
        /// points, from its top-left corner, around the part (the host's window). The part alone
        /// when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        room: Option<[f32; 4]>,
    },
    /// The host no longer shows part `role` on its own: the guest draws it inside the panel again.
    PartRemoved {
        role: Role,
    },
    /// The host's design file is the guest's geometry from now on (feature `design`): the saved
    /// file, or a copy the host wrote. `bodies`: the bodies the user works on (empty: all).
    DesignOpened {
        serial: u32,
        path: String,
        name: String,
        bodies: Vec<String>,
    },
    /// The design changed: take it again from `path` (feature `design`).
    DesignChanged {
        serial: u32,
        path: String,
        bodies: Vec<String>,
    },
    /// The host's design is gone; the guest keeps its model (feature `design`).
    DesignClosed,
    /// The host's camera for the `Layer3d` part, sent when it moves (feature `layer3d`). It also
    /// grants a frame, as `DrawNext` does: the guest draws from it at once.
    Camera(Camera),
    /// Whether the host shows the panel. A guest whose panel is hidden draws only its placed
    /// parts (a `Layer3d` over the host's view), and nothing into the panel.
    Shown {
        shown: bool,
    },
    /// Run the guest's command `command` (a method of its control channel, such as FieldCraft's
    /// `engine.execute`) with `params`, and answer `Ran` with the same serial (feature `commands`).
    Run {
        serial: u32,
        command: String,
        params: serde_json::Value,
    },
    /// The host's view, for the guest's viewport and the style of its layer (feature `view`).
    View {
        serial: u32,
        view: ViewState,
    },
    /// The host's look, which the guest takes as its own and answers with `LookTaken` (feature
    /// `look`). Sent when it changes: a theme, an accent or a colour vision mode chosen.
    Look {
        serial: u32,
        look: Look,
    },
}

#[cfg(test)]
mod tests {
    use super::{GuestToHost, HostToGuest};

    /// The protocol's document, whose wire examples follow the `wire-examples` marker.
    const DOCUMENT: &str = include_str!("../../../docs/embedding-protocol.md");

    /// Every line of the document's session on the wire is a message its sender sends, exactly as
    /// it sends it: read and written again, it comes out the same.
    #[test]
    fn the_examples_in_the_document_are_messages() {
        let after = DOCUMENT.split_once("<!-- wire-examples -->").expect("the document's wire examples").1;
        let block = after.split_once("```\n").and_then(|(_, rest)| rest.split_once("```")).expect("the block after the marker").0;
        let mut count = 0;
        for line in block.lines() {
            let (sender, json) = line.split_once(' ').expect("a sender and a message");
            let json = json.trim_start();
            let written: serde_json::Value = serde_json::from_str(json).unwrap_or_else(|e| panic!("{line}: {e}"));
            let again = match sender {
                "guest" => serde_json::to_value(serde_json::from_str::<GuestToHost>(json).unwrap_or_else(|e| panic!("{line}: {e}"))),
                "host" => serde_json::to_value(serde_json::from_str::<HostToGuest>(json).unwrap_or_else(|e| panic!("{line}: {e}"))),
                other => panic!("{line}: `{other}` sends nothing"),
            }
            .expect("a message writes");
            assert_eq!(again, written, "{line}");
            count += 1;
        }
        assert!(count > 10, "the session has {count} messages");
    }
}
