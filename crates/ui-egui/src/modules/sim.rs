//! SIM module workspace, ribbon tabs, tool panels and left WORKSPACE drawer panel.

use egui::{pos2, vec2, Color32, FontId, Rect, Sense};
use serde::{Deserialize, Serialize};

use crate::ribbon::{self, ButtonSize, GROUP_HEIGHT, ICON_GROUP_HEIGHT, TAB_ROW_HEIGHT};
use crate::toolbar::RibbonShape;
use crate::ui_kit::{self as kit, app_bar, Container, Surface};
use crate::SolveApp;
use solidcraft_theme::{TabAccent, Tokens};

/// Workspaces in the SIM module (FieldCraft pre-processor & solver stages).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SimWorkspace {
    #[default]
    Prepare,
    Model,
    Analysis,
    Results,
}

impl SimWorkspace {
    pub const ALL: [SimWorkspace; 4] = [
        SimWorkspace::Prepare,
        SimWorkspace::Model,
        SimWorkspace::Analysis,
        SimWorkspace::Results,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SimWorkspace::Prepare => "Prepare",
            SimWorkspace::Model => "Model",
            SimWorkspace::Analysis => "Analysis",
            SimWorkspace::Results => "Results",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            SimWorkspace::Prepare => "Open geometry and mesh it",
            SimWorkspace::Model => "Materials, sections, steps, loads and boundary conditions",
            SimWorkspace::Analysis => "Check the model, write decks and solve",
            SimWorkspace::Results => "Deformed shapes, contours, modes and probes",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            SimWorkspace::Prepare => "mesh.tet.generate",
            SimWorkspace::Model => "model.material.create",
            SimWorkspace::Analysis => "solve.run",
            SimWorkspace::Results => "results.contour",
        }
    }

    pub fn tabs(self) -> &'static [SimTab] {
        match self {
            SimWorkspace::Prepare => &[SimTab::Geometry, SimTab::Mesh, SimTab::Tools],
            SimWorkspace::Model => &[
                SimTab::Properties,
                SimTab::Assembly,
                SimTab::Steps,
                SimTab::Loads,
                SimTab::Interactions,
                SimTab::Tools,
            ],
            SimWorkspace::Analysis => &[SimTab::Solve, SimTab::Tools],
            SimWorkspace::Results => &[SimTab::Results, SimTab::Tools],
        }
    }

    pub fn tabs_summary(self) -> &'static str {
        match self {
            SimWorkspace::Prepare => "Geometry · Mesh · Tools",
            SimWorkspace::Model => "Properties · Assembly · Steps · Loads & BCs · Interactions · Tools",
            SimWorkspace::Analysis => "Solve · Tools",
            SimWorkspace::Results => "Results · Tools",
        }
    }
}

/// Tabs in the SIM module.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SimTab {
    #[default]
    Geometry,
    Mesh,
    Properties,
    Assembly,
    Steps,
    Loads,
    Interactions,
    Solve,
    Results,
    Tools,
}

impl SimTab {
    pub fn id(self) -> &'static str {
        match self {
            SimTab::Geometry => "geometry",
            SimTab::Mesh => "mesh",
            SimTab::Properties => "properties",
            SimTab::Assembly => "assembly",
            SimTab::Steps => "steps",
            SimTab::Loads => "loads",
            SimTab::Interactions => "interactions",
            SimTab::Solve => "solve",
            SimTab::Results => "results",
            SimTab::Tools => "tools",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SimTab::Geometry => "Geometry",
            SimTab::Mesh => "Mesh",
            SimTab::Properties => "Properties",
            SimTab::Assembly => "Assembly",
            SimTab::Steps => "Steps",
            SimTab::Loads => "Loads & BCs",
            SimTab::Interactions => "Interactions",
            SimTab::Solve => "Solve",
            SimTab::Results => "Results",
            SimTab::Tools => "Tools",
        }
    }
}

/// A tool entry in the SIM module ribbon.
#[derive(Clone, Copy, Debug)]
pub struct SimTool {
    pub id: &'static str,
    pub label: &'static str,
    pub tab: SimTab,
    pub panel: &'static str,
    pub tip: &'static str,
    pub icon: &'static str,
}

/// Active state for the SIM module.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SimState {
    pub workspace: SimWorkspace,
    pub tab: SimTab,
    pub drawer_open: bool,
    pub open_menu: Option<String>,
    pub active_tool: Option<String>,
}

impl Default for SimState {
    fn default() -> Self {
        Self {
            workspace: SimWorkspace::Prepare,
            tab: SimTab::Geometry,
            drawer_open: false,
            open_menu: None,
            active_tool: None,
        }
    }
}

pub static SIM_TOOLS: &[SimTool] = &[
    // ---- Geometry ----
    SimTool { id: "geometry.open", label: "Open Design", tab: SimTab::Geometry, panel: "Import", tip: "Open a SolidCraft design or CAD file (STEP, IGES, FreeCAD, Rhino)", icon: "geometry.open" },
    SimTool { id: "geometry.import.mesh", label: "Triangle Mesh", tab: SimTab::Geometry, panel: "Import", tip: "Read a triangle surface (3MF, STL, OBJ, PLY, glTF)", icon: "geometry.import.mesh" },
    SimTool { id: "geometry.bodies", label: "Bodies", tab: SimTab::Geometry, panel: "Inspect", tip: "List the open design's bodies, volumes and named faces", icon: "geometry.bodies" },
    SimTool { id: "geometry.tessellate", label: "Tessellate", tab: SimTab::Geometry, panel: "Inspect", tip: "Tessellate a body into a face-tagged boundary surface", icon: "geometry.tessellate" },
    SimTool { id: "geometry.check", label: "Check Geometry", tab: SimTab::Geometry, panel: "Inspect", tip: "Short edges, small and sliver faces check", icon: "geometry.check" },
    SimTool { id: "mesh.surface.check", label: "Check Surface", tab: SimTab::Geometry, panel: "Inspect", tip: "Weld, closed, manifold, orientation checks", icon: "mesh.surface.check" },
    SimTool { id: "geometry.datum", label: "Datum Plane", tab: SimTab::Geometry, panel: "Prepare", tip: "A datum plane: principal plane and offset", icon: "geometry.datum" },
    SimTool { id: "geometry.datum.axis", label: "Datum Axis", tab: SimTab::Geometry, panel: "Prepare", tip: "A datum axis: principal axis, two points", icon: "geometry.datum.axis" },
    SimTool { id: "geometry.datum.point", label: "Datum Point", tab: SimTab::Geometry, panel: "Prepare", tip: "A datum point: coordinates, mesh vertex", icon: "geometry.datum.point" },
    SimTool { id: "geometry.partition", label: "Partition", tab: SimTab::Geometry, panel: "Prepare", tip: "Cut bodies into cells by a datum plane", icon: "geometry.partition" },
    SimTool { id: "geometry.faces.merge", label: "Merge Faces", tab: SimTab::Geometry, panel: "Prepare", tip: "Mesh adjacent faces as one", icon: "geometry.faces.merge" },
    SimTool { id: "geometry.face.absorb", label: "Absorb Faces", tab: SimTab::Geometry, panel: "Prepare", tip: "Absorb tiny and sliver faces into a neighbour", icon: "geometry.face.absorb" },
    SimTool { id: "geometry.face.split", label: "Split Face", tab: SimTab::Geometry, panel: "Prepare", tip: "Split a face along a datum plane for meshing", icon: "geometry.face.split" },
    SimTool { id: "geometry.defeature", label: "Defeature", tab: SimTab::Geometry, panel: "Prepare", tip: "Take small holes, fillets, chamfers out for meshing", icon: "geometry.defeature" },
    SimTool { id: "geometry.stitch", label: "Stitch", tab: SimTab::Geometry, panel: "Prepare", tip: "Close an imported surface's gaps under tolerance", icon: "geometry.stitch" },

    // ---- Mesh ----
    SimTool { id: "mesh.size.global", label: "Global Size", tab: SimTab::Mesh, panel: "Size", tip: "One element size for the whole part", icon: "mesh.size.global" },
    SimTool { id: "mesh.seed.edge", label: "Seed Edges", tab: SimTab::Mesh, panel: "Size", tip: "Element counts or sizes per design edge", icon: "mesh.seed.edge" },
    SimTool { id: "mesh.size.set", label: "Local Size", tab: SimTab::Mesh, panel: "Size", tip: "Element size on faces or bodies", icon: "mesh.size.set" },
    SimTool { id: "mesh.size.adapt", label: "Curvature", tab: SimTab::Mesh, panel: "Size", tip: "Refine by curvature and proximity", icon: "mesh.size.adapt" },
    SimTool { id: "mesh.tet.generate", label: "Tet Mesh", tab: SimTab::Mesh, panel: "Tet", tip: "Quality tet4 or tet10 mesh of a body", icon: "mesh.tet.generate" },
    SimTool { id: "mesh.order.quadratic", label: "Quadratic", tab: SimTab::Mesh, panel: "Tet", tip: "Second-order elements with mid-side nodes", icon: "mesh.order.quadratic" },
    SimTool { id: "mesh.delaunay.points", label: "Delaunay Points", tab: SimTab::Mesh, panel: "Tet", tip: "Delaunay tetrahedralization of point list", icon: "mesh.delaunay.points" },
    SimTool { id: "mesh.planar", label: "2D Mesh", tab: SimTab::Mesh, panel: "2D", tip: "Quad or triangle mesh of a planar face", icon: "mesh.planar" },
    SimTool { id: "mesh.quad.faces", label: "Quad Faces", tab: SimTab::Mesh, panel: "Structured Hex", tip: "All-quad meshes of faces on shared edge nodes", icon: "mesh.quad.faces" },
    SimTool { id: "mesh.hex.generate", label: "Hex Mesh", tab: SimTab::Mesh, panel: "Structured Hex", tip: "Structured hex mesh of a body", icon: "mesh.hex.generate" },
    SimTool { id: "mesh.cells", label: "Partitioned Mesh", tab: SimTab::Mesh, panel: "Structured Hex", tip: "One mesh of a partitioned part", icon: "mesh.cells" },
    SimTool { id: "mesh.hex.extrude", label: "Extrude to Surface", tab: SimTab::Mesh, panel: "Structured Hex", tip: "Hex layers from a section to curved target surface", icon: "mesh.hex.extrude" },
    SimTool { id: "mesh.plan", label: "Mesh Plan", tab: SimTab::Mesh, panel: "Structured Hex", tip: "Hex-meshing plan from features", icon: "mesh.plan" },
    SimTool { id: "mesh.block", label: "Mesh Block", tab: SimTab::Mesh, panel: "Structured Hex", tip: "Mapped block of hex, wedge or quad elements", icon: "mesh.block" },
    SimTool { id: "mesh.hex.decompose", label: "Decompose", tab: SimTab::Mesh, panel: "Structured Hex", tip: "Find sweepable and mappable regions", icon: "mesh.hex.decompose" },
    SimTool { id: "mesh.hex.octree", label: "Octree Hex", tab: SimTab::Mesh, panel: "Automatic Hex", tip: "Unstructured all-hex mesh of any part", icon: "mesh.hex.octree" },
    SimTool { id: "mesh.hex.dominant", label: "Hex-Dominant", tab: SimTab::Mesh, panel: "Automatic Hex", tip: "Hex-dominant mesh by recombining tets", icon: "mesh.hex.dominant" },
    SimTool { id: "mesh.hex.polycube", label: "Polycube", tab: SimTab::Mesh, panel: "Automatic Hex", tip: "Polycube hex mesh of blocky parts", icon: "mesh.hex.polycube" },
    SimTool { id: "mesh.smooth", label: "Smooth", tab: SimTab::Mesh, panel: "Improve", tip: "Smooth node positions keeping elements valid", icon: "mesh.smooth" },
    SimTool { id: "mesh.untangle", label: "Untangle", tab: SimTab::Mesh, panel: "Improve", tip: "Repair inverted elements", icon: "mesh.untangle" },
    SimTool { id: "mesh.layers", label: "Layers", tab: SimTab::Mesh, panel: "Improve", tip: "Boundary padding and layers through thin walls", icon: "mesh.layers" },
    SimTool { id: "mesh.node.relax", label: "Relax Nodes", tab: SimTab::Mesh, panel: "Improve", tip: "Relax nodes inside a sphere", icon: "mesh.node.relax" },
    SimTool { id: "mesh.node.move", label: "Move Nodes", tab: SimTab::Mesh, panel: "Improve", tip: "Drag nodes of the mesh", icon: "mesh.node.move" },
    SimTool { id: "mesh.node.add", label: "Node", tab: SimTab::Mesh, panel: "Edit", tip: "Add a node", icon: "mesh.node.add" },
    SimTool { id: "mesh.element.add", label: "Element", tab: SimTab::Mesh, panel: "Edit", tip: "Add an element on existing nodes", icon: "mesh.element.add" },
    SimTool { id: "mesh.mirror", label: "Mirror Mesh", tab: SimTab::Mesh, panel: "Edit", tip: "Mirror a body's mesh across a plane", icon: "mesh.mirror" },
    SimTool { id: "mesh.node.merge", label: "Merge Nodes", tab: SimTab::Mesh, panel: "Edit", tip: "Merge coincident nodes", icon: "mesh.node.merge" },
    SimTool { id: "mesh.region.remesh", label: "Remesh Region", tab: SimTab::Mesh, panel: "Edit", tip: "Remesh a region in place", icon: "mesh.region.remesh" },
    SimTool { id: "mesh.import.orphan", label: "Orphan Mesh", tab: SimTab::Mesh, panel: "Edit", tip: "Import a mesh without geometry", icon: "mesh.import.orphan" },
    SimTool { id: "mesh.quality", label: "Quality", tab: SimTab::Mesh, panel: "Verify", tip: "Quality metrics and validity check", icon: "mesh.quality" },
    SimTool { id: "mesh.quality.mark", label: "Mark Bad Elements", tab: SimTab::Mesh, panel: "Verify", tip: "Mark elements below quality limits", icon: "mesh.quality.mark" },
    SimTool { id: "mesh.verify", label: "Verify Set", tab: SimTab::Mesh, panel: "Verify", tip: "Quality metrics of one set's elements", icon: "mesh.verify" },
    SimTool { id: "mesh.export.stl", label: "Export STL", tab: SimTab::Mesh, panel: "Verify", tip: "Write mesh's outer surface as binary STL", icon: "mesh.export.stl" },
    SimTool { id: "mesh.tag", label: "Tag Geometry", tab: SimTab::Mesh, panel: "Verify", tip: "Tag elements, faces, edges and nodes", icon: "mesh.tag" },

    // ---- Properties ----
    SimTool { id: "model.material.create", label: "Material", tab: SimTab::Properties, panel: "Materials", tip: "Elastic isotropic/orthotropic material with density", icon: "model.material.create" },
    SimTool { id: "model.material.plasticity", label: "Plasticity", tab: SimTab::Properties, panel: "Materials", tip: "Von Mises plasticity", icon: "model.material.plasticity" },
    SimTool { id: "model.material.hyperelastic", label: "Hyperelastic", tab: SimTab::Properties, panel: "Materials", tip: "Rubber-like material for nonlinear steps", icon: "model.material.hyperelastic" },
    SimTool { id: "model.material.damage", label: "Damage", tab: SimTab::Properties, panel: "Materials", tip: "Johnson-Cook damage and element erosion", icon: "model.material.damage" },
    SimTool { id: "model.material.thermal", label: "Thermal", tab: SimTab::Properties, panel: "Materials", tip: "Conductivity, specific heat and expansion", icon: "model.material.thermal" },
    SimTool { id: "model.material.eos", label: "Equation of State", tab: SimTab::Properties, panel: "Materials", tip: "Equations of state", icon: "model.material.eos" },
    SimTool { id: "model.section.create", label: "Section", tab: SimTab::Properties, panel: "Sections", tip: "Solid, shell, beam, rod or 2D section", icon: "model.section.create" },
    SimTool { id: "model.section.composite", label: "Composite", tab: SimTab::Properties, panel: "Sections", tip: "Composite layups and continuum shells", icon: "model.section.composite" },
    SimTool { id: "model.orientation", label: "Orientation", tab: SimTab::Properties, panel: "Sections", tip: "Material orientations", icon: "model.orientation" },
    SimTool { id: "model.set.create", label: "Set", tab: SimTab::Properties, panel: "Sets", tip: "Set of nodes, elements and faces", icon: "model.set.create" },
    SimTool { id: "model.units", label: "Units", tab: SimTab::Properties, panel: "Model", tip: "Units the model is shown and typed in", icon: "model.units" },

    // ---- Assembly ----
    SimTool { id: "assembly.instance", label: "Instances", tab: SimTab::Assembly, panel: "Instances", tip: "Part instances placed from occurrences", icon: "assembly.instance" },

    // ---- Steps ----
    SimTool { id: "model.step.create", label: "Step", tab: SimTab::Steps, panel: "Steps", tip: "Linear or nonlinear static, frequency, heat or explicit step", icon: "model.step.create" },
    SimTool { id: "model.step.activate", label: "Activate", tab: SimTab::Steps, panel: "Steps", tip: "Choose which loads and boundary conditions act", icon: "model.step.activate" },
    SimTool { id: "model.activity", label: "Step Table", tab: SimTab::Steps, panel: "Steps", tip: "Step by load and boundary condition table", icon: "model.activity" },
    SimTool { id: "model.amplitude", label: "Amplitude", tab: SimTab::Steps, panel: "Procedures", tip: "Time and frequency amplitudes", icon: "model.amplitude" },
    SimTool { id: "model.step.nonlinear", label: "Nonlinear", tab: SimTab::Steps, panel: "Procedures", tip: "Nonlinear static step: large deformation, increments", icon: "model.step.nonlinear" },
    SimTool { id: "model.step.explicit", label: "Explicit", tab: SimTab::Steps, panel: "Procedures", tip: "Explicit dynamic step: impact and fast transients", icon: "model.step.explicit" },
    SimTool { id: "model.step.heat", label: "Heat Transfer", tab: SimTab::Steps, panel: "Procedures", tip: "Steady or transient heat transfer step", icon: "model.step.heat" },

    // ---- Loads ----
    SimTool { id: "model.boundary_condition.create", label: "Boundary Condition", tab: SimTab::Loads, panel: "Boundary Conditions", tip: "Fixed, displacement or symmetry condition", icon: "model.boundary_condition.create" },
    SimTool { id: "model.load.create", label: "Load", tab: SimTab::Loads, panel: "Loads", tip: "Force, moment, pressure, traction, gravity", icon: "model.load.create" },
    SimTool { id: "model.fluid_domain.create", label: "Fluid Domain", tab: SimTab::Loads, panel: "Flow", tip: "Box of fluid cells and obstacle bodies", icon: "model.fluid_domain.create" },
    SimTool { id: "model.fluid_domain.boundary", label: "Inlet & Outlet", tab: SimTab::Loads, panel: "Flow", tip: "Velocity inlets, pressure outlets, walls", icon: "model.fluid_domain.boundary" },

    // ---- Interactions ----
    SimTool { id: "model.reference_point.create", label: "Reference Point", tab: SimTab::Interactions, panel: "Constraints", tip: "Reference point for couplings, loads and BCs", icon: "model.reference_point.create" },
    SimTool { id: "model.coupling.create", label: "Coupling", tab: SimTab::Interactions, panel: "Constraints", tip: "Kinematic or distributing coupling", icon: "model.coupling.create" },
    SimTool { id: "interaction.tie", label: "Tie", tab: SimTab::Interactions, panel: "Constraints", tip: "Tie non-matching meshes together", icon: "interaction.tie" },
    SimTool { id: "interaction.contact.general", label: "General Contact", tab: SimTab::Interactions, panel: "Contact", tip: "Contact between everything that may touch", icon: "interaction.contact.general" },
    SimTool { id: "interaction.contact.pair", label: "Contact Pair", tab: SimTab::Interactions, panel: "Contact", tip: "Contact between two surfaces", icon: "interaction.contact.pair" },
    SimTool { id: "interaction.contact.find", label: "Find Contacts", tab: SimTab::Interactions, panel: "Contact", tip: "Find parts of the mesh that touch", icon: "interaction.contact.find" },
    SimTool { id: "interaction.rigid_wall", label: "Rigid Wall", tab: SimTab::Interactions, panel: "Contact", tip: "Fixed rigid plane a set's nodes cannot pass", icon: "interaction.rigid_wall" },
    SimTool { id: "interaction.bolt", label: "Bolt Load", tab: SimTab::Interactions, panel: "Connectors", tip: "Bolt pretension", icon: "interaction.bolt" },
    SimTool { id: "model.spring.create", label: "Spring", tab: SimTab::Interactions, panel: "Connectors", tip: "Spring or dashpot to ground or between points", icon: "model.spring.create" },
    SimTool { id: "model.mass.create", label: "Point Mass", tab: SimTab::Interactions, panel: "Connectors", tip: "Point mass and rotary inertia", icon: "model.mass.create" },
    SimTool { id: "interaction.connector", label: "Connector", tab: SimTab::Interactions, panel: "Connectors", tip: "Connector elements between points", icon: "interaction.connector" },
    SimTool { id: "interaction.fsi", label: "FSI Interface", tab: SimTab::Interactions, panel: "Coupled", tip: "Fluid-structure interface", icon: "interaction.fsi" },

    // ---- Solve ----
    SimTool { id: "solve.run", label: "Solve", tab: SimTab::Solve, panel: "Run", tip: "Solve every step in order and show results", icon: "solve.run" },
    SimTool { id: "model.check", label: "Check Model", tab: SimTab::Solve, panel: "Check", tip: "Check for missing or bad definitions", icon: "model.check" },
    SimTool { id: "deck.write.abaqus", label: "Abaqus Input", tab: SimTab::Solve, panel: "Decks", tip: "Write an Abaqus input file (.inp)", icon: "deck.write.abaqus" },
    SimTool { id: "deck.write.nastran", label: "Nastran Deck", tab: SimTab::Solve, panel: "Decks", tip: "Write Nastran bulk data (SOL 101, 103)", icon: "deck.write.nastran" },
    SimTool { id: "deck.write.lsdyna", label: "LS-DYNA Deck", tab: SimTab::Solve, panel: "Decks", tip: "Write an LS-DYNA keyword file", icon: "deck.write.lsdyna" },
    SimTool { id: "deck.read", label: "Read Deck", tab: SimTab::Solve, panel: "Decks", tip: "Read an Abaqus input deck's model data", icon: "deck.read" },
    SimTool { id: "solve.static", label: "Static", tab: SimTab::Solve, panel: "Implicit", tip: "Linear static solve of a step", icon: "solve.static" },
    SimTool { id: "solve.frequency", label: "Frequency", tab: SimTab::Solve, panel: "Implicit", tip: "Natural frequencies and mode shapes", icon: "solve.frequency" },
    SimTool { id: "solve.explicit", label: "Explicit", tab: SimTab::Solve, panel: "Explicit", tip: "Transient dynamics of explicit step", icon: "solve.explicit" },
    SimTool { id: "solve.blast", label: "Blast & Impact", tab: SimTab::Solve, panel: "Explicit", tip: "EOS-driven fluids with FSI", icon: "solve.blast" },
    SimTool { id: "solve.fluid", label: "Lattice Boltzmann", tab: SimTab::Solve, panel: "Fluids", tip: "Lattice Boltzmann flow of a fluid step", icon: "solve.fluid" },
    SimTool { id: "solve.fsi", label: "Fluid–Structure", tab: SimTab::Solve, panel: "Fluids", tip: "Coupled fluid and structure solve", icon: "solve.fsi" },

    // ---- Results ----
    SimTool { id: "results.deformed", label: "Deformed", tab: SimTab::Results, panel: "Display", tip: "Deformed shape of solved step", icon: "results.deformed" },
    SimTool { id: "results.contour", label: "Contours", tab: SimTab::Results, panel: "Display", tip: "Contours of displacement and stress", icon: "results.contour" },
    SimTool { id: "results.modes", label: "Mode Shapes", tab: SimTab::Results, panel: "Display", tip: "Mode shapes and frequencies", icon: "results.modes" },
    SimTool { id: "results.animate", label: "Animate", tab: SimTab::Results, panel: "Display", tip: "Animate deformed shape or mode", icon: "results.animate" },
    SimTool { id: "solve.probe", label: "Probe", tab: SimTab::Results, panel: "Query", tip: "Displacement, rotation, reaction and stress at nodes", icon: "solve.probe" },
    SimTool { id: "results.reactions", label: "Reactions", tab: SimTab::Results, panel: "Query", tip: "Reaction force and moment sums per set", icon: "results.reactions" },
    SimTool { id: "results.fluid.measure", label: "Fluid Measurements", tab: SimTab::Results, panel: "Query", tip: "Saved-frame face averages, flow and heat rates", icon: "results.fluid.measure" },
    SimTool { id: "results.linearize", label: "Linearize", tab: SimTab::Results, panel: "Query", tip: "Membrane, bending and peak stresses", icon: "results.linearize" },
    SimTool { id: "results.free_body", label: "Free Body", tab: SimTab::Results, panel: "Query", tip: "Free-body forces across a cut", icon: "results.free_body" },
    SimTool { id: "results.xy", label: "XY Plot", tab: SimTab::Results, panel: "Plots", tip: "Plot quantity against load factor/time", icon: "results.xy" },
    SimTool { id: "results.path", label: "Path Plot", tab: SimTab::Results, panel: "Plots", tip: "Interpolate solid nodal field along path", icon: "results.path" },
    SimTool { id: "results.cut", label: "Cut", tab: SimTab::Results, panel: "Plots", tip: "Section cuts through model", icon: "results.cut" },
    SimTool { id: "results.display_group", label: "Display Group", tab: SimTab::Results, panel: "Plots", tip: "Show and hide parts of model", icon: "results.display_group" },
    SimTool { id: "results.streamlines", label: "Streamlines", tab: SimTab::Results, panel: "Plots", tip: "Fluid velocity, pressure or temperature", icon: "results.streamlines" },
    SimTool { id: "results.export.vtu", label: "Export VTU", tab: SimTab::Results, panel: "Files", tip: "Write VTU unstructured grid", icon: "results.export.vtu" },

    // ---- Tools ----
    SimTool { id: "tools.measure", label: "Measure", tab: SimTab::Tools, panel: "Tools", tip: "Measure distance, angle and properties", icon: "solve.probe" },
    SimTool { id: "tools.section_analysis", label: "Section Analysis", tab: SimTab::Tools, panel: "Tools", tip: "Cross-section cuts and properties", icon: "results.cut" },
];

/// Renders the WORKSPACE drawer popup anchored cleanly below the switcher button `ws_rect`.
pub(crate) fn render_sim_workspace_drawer(app: &mut SolveApp, ui: &mut egui::Ui, ws_rect: Rect) {
    let t = Tokens::get();
    let is_dark = solidcraft_theme::is_dark();
    let accent_color = solidcraft_theme::TabAccent::current(ui.ctx()).color;

    let width = 360.0;
    let anchor_pos = pos2(ws_rect.left(), ws_rect.bottom() + 4.0);

    egui::Area::new(egui::Id::unique("sim_workspace_drawer"))
        .order(egui::Order::Foreground)
        .fixed_pos(anchor_pos)
        .show(ui.ctx(), |ui| {
            let height = 480.0;
            let rect = Rect::from_min_size(anchor_pos, vec2(width, height));

            let frame_bg = if is_dark { Color32::from_rgb(24, 32, 42) } else { Color32::from_rgb(240, 244, 248) };
            let border_color = if is_dark { Color32::from_rgb(44, 58, 74) } else { Color32::from_rgb(215, 225, 235) };

            ui.painter().rect_filled(rect, 8.0, frame_bg);
            ui.painter().rect_stroke(rect, 8.0, egui::Stroke::new(1.0, border_color), egui::StrokeKind::Inside);

            let mut inner_ui = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(12.0)));
            inner_ui.vertical(|ui| {
                ui.label(egui::RichText::new("WORKSPACE").font(FontId::proportional(11.0)).strong().color(t.text_dim));
                ui.add_space(8.0);

                let current_ws = app.ui.sim_state.workspace;

                for ws in SimWorkspace::ALL {
                    let is_current = ws == current_ws;
                    let card_h = if ws == SimWorkspace::Model { 96.0 } else { 82.0 };
                    let (card_rect, response) = ui.allocate_exact_size(vec2(width - 24.0, card_h), Sense::click());
                    let is_hovered = response.hovered();

                    if is_hovered {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }

                    let card_bg = if is_current {
                        if is_dark { Color32::from_rgb(32, 44, 56) } else { Color32::from_rgb(225, 235, 245) }
                    } else if is_hovered {
                        if is_dark { Color32::from_rgb(28, 38, 50) } else { Color32::from_rgb(235, 242, 250) }
                    } else {
                        if is_dark { Color32::from_rgb(20, 27, 36) } else { Color32::from_rgb(248, 250, 252) }
                    };

                    let card_stroke = if is_current {
                        egui::Stroke::new(1.5, accent_color)
                    } else if is_hovered {
                        egui::Stroke::new(1.0, accent_color)
                    } else {
                        egui::Stroke::new(1.0, border_color)
                    };

                    ui.painter().rect_filled(card_rect, 6.0, card_bg);
                    ui.painter().rect_stroke(card_rect, 6.0, card_stroke, egui::StrokeKind::Inside);

                    if is_current {
                        let indicator_rect = Rect::from_min_size(card_rect.left_top(), vec2(4.0, card_rect.height()));
                        ui.painter().rect_filled(indicator_rect, 2.0, accent_color);
                    }

                    let content_rect = card_rect.shrink(10.0);
                    let mut card_ui = ui.new_child(egui::UiBuilder::new().max_rect(content_rect));
                    card_ui.horizontal(|ui| {
                        let icon_size = vec2(28.0, 28.0);
                        let (icon_rect, _) = ui.allocate_exact_size(icon_size, Sense::hover());
                        kit::icons::paint_icon(ui.painter(), icon_rect, ws.icon(), 1.0);

                        ui.add_space(10.0);

                        ui.vertical(|ui| {
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                            ui.set_max_width(content_rect.width() - 40.0);

                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(ws.label()).font(FontId::proportional(14.0)).strong().color(t.text));

                                if is_current {
                                    ui.add_space(6.0);
                                    let pill_bg = Color32::from_rgb(15, 150, 140);
                                    let (pill_rect, _) = ui.allocate_exact_size(vec2(48.0, 18.0), Sense::hover());
                                    ui.painter().rect_filled(pill_rect, 9.0, pill_bg);
                                    ui.painter().text(
                                        pill_rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        "Current",
                                        FontId::proportional(11.0),
                                        Color32::WHITE,
                                    );
                                }
                            });

                            ui.label(egui::RichText::new(ws.about()).font(FontId::proportional(11.5)).color(t.text));
                            ui.label(egui::RichText::new(ws.tabs_summary()).font(FontId::proportional(10.5)).color(t.text_dim));
                        });
                    });

                    let row_clicked = response.clicked() || (is_hovered && ui.input(|i| i.pointer.primary_clicked()));
                    if row_clicked {
                        app.ui.sim_state.workspace = ws;
                        app.ui.sim_state.tab = ws.tabs()[0];
                        app.ui.sim_state.drawer_open = false;
                    }

                    ui.add_space(6.0);
                }

                ui.add_space(8.0);
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                ui.set_max_width(width - 24.0);
                ui.label(
                    egui::RichText::new("Each workspace holds the tabs for one stage of an analysis")
                        .font(FontId::proportional(11.0))
                        .color(t.text_dim),
                );
            });
        });
}

/// Main entry point for SIM module ribbon & workspace header.
pub(crate) fn sim_ribbon_contents(app: &mut SolveApp, ui: &mut egui::Ui, shape: RibbonShape) -> Option<bool> {
    // Install SIM icons set into installed IconSet
    super::sim_icons::install();

    let t = Tokens::get();
    let is_dark = solidcraft_theme::is_dark();
    let layout = crate::toolbar::shell_layout(app);
    let host = Container::for_layout(layout, Surface::Chrome);
    let labels = app.preferences.ribbon_labels;
    let _group_height = if labels { GROUP_HEIGHT } else { ICON_GROUP_HEIGHT };
    let RibbonShape { floating, cards, r, ws, folded: _ } = shape;

    let ribbon_left = if floating { cards.ribbon.left() } else { ws.right() };
    if floating {
        for card in [ws, cards.ribbon] {
            let frame = host.frame(ui.ctx(), t.toolbar, crate::frame::Side::Left);
            host.paint_background(ui.painter(), frame, card);
            ui.interact(card, ui.scope_id().with(("shell_card", card.left().to_bits())), Sense::click_and_drag());
        }
    }
    app.shell.cards = vec![ws, Rect::from_min_max(pos2(ribbon_left, r.top()), r.max)];

    // 1. Workspace Switcher Box (top left card `ws`)
    let current_ws = app.ui.sim_state.workspace;
    let switcher = app_bar::Switcher {
        name: current_ws.label(),
        caption: "Workspace",
        icon: current_ws.icon(),
        tip: "Change workspace",
        open: app.ui.sim_state.drawer_open,
        floating,
        labels,
        folded: false,
        stage: false,
        accent: t.accent,
        handle_rect: "workspace_switcher",
        handle_target: "ribbon:workspace",
    };

    let click = app_bar::switcher(ui, &switcher, ws);
    if click.picked {
        app.ui.sim_state.drawer_open = !app.ui.sim_state.drawer_open;
    }

    // 2. Render Left WORKSPACE drawer popup anchored at switcher box `ws`
    if app.ui.sim_state.drawer_open {
        render_sim_workspace_drawer(app, ui, ws);
    }

    // 3. Ribbon Tab Row (top row of ribbon card)
    let tabs = current_ws.tabs();
    let current_tab = app.ui.sim_state.tab;
    let accent = TabAccent::current(ui.ctx());

    let row = ribbon::Tabs {
        tabs: tabs
            .iter()
            .map(|tab| ribbon::Tab {
                id: tab.id(),
                label: tab.label(),
                accent,
                contextual: false,
                aliases: &[],
            })
            .collect(),
        active: current_tab.id(),
        add: None,
        menu_open_from: &|_| false,
        search_width: 140.0,
        buttons: Vec::new(),
        floating: host.floating(),
        underline: None,
        handles: ribbon::TabHandles {
            tab: "sim_tab:",
            tab_rect: "sim_tab_rect:",
            add: "sim_tab_add",
            action: "sim_tab_action:",
        },
    };

    let row_rect = Rect::from_min_max(pos2(ribbon_left, r.top()), pos2(r.right(), r.top() + TAB_ROW_HEIGHT));
    let tabs_out = ribbon::tabs(ui, &row, row_rect);

    for action in tabs_out.actions {
        if let ribbon::TabAction::Select { index, .. } = action
            && let Some(&tab) = tabs.get(index)
        {
            app.ui.sim_state.tab = tab;
        }
    }

    // 4. Ribbon Panels and Tool Buttons for Active Tab
    let active_tab = app.ui.sim_state.tab;
    let tools_for_tab: Vec<&SimTool> = SIM_TOOLS.iter().filter(|tool| tool.tab == active_tab).collect();

    let mut panels_map: Vec<(&'static str, Vec<&SimTool>)> = Vec::new();
    for tool in tools_for_tab {
        if let Some((_, list)) = panels_map.iter_mut().find(|(panel, _)| *panel == tool.panel) {
            list.push(tool);
        } else {
            panels_map.push((tool.panel, vec![tool]));
        }
    }

    let painter = ui.painter().clone();
    let top = r.top() + TAB_ROW_HEIGHT;

    let groups: Vec<ribbon::Group> = panels_map
        .iter()
        .map(|(panel_name, tools)| {
            let widths: Vec<f32> = tools
                .iter()
                .map(|t_tool| {
                    let w = painter.layout_no_wrap(t_tool.label.to_string(), kit::type_face::semibold(t.font_button), t.text).size().x;
                    (w + 32.0).max(ribbon::BUTTON_MIN_WIDTH)
                })
                .collect();

            let label_width = painter.layout_no_wrap(panel_name.to_string(), kit::type_face::semibold(t.font_caption), t.text_dim).size().x;
            let need = label_width + 24.0;
            let row_w = widths.iter().sum::<f32>() + widths.len().saturating_sub(1) as f32 * ribbon::BUTTON_GAP + 8.0;
            let extra = if widths.is_empty() { 0.0 } else { (need - row_w).max(0.0) / widths.len() as f32 };

            let is_open = app.ui.sim_state.open_menu.as_deref() == Some(*panel_name);

            ribbon::Group {
                key: panel_name,
                name: panel_name,
                label: panel_name,
                tip: panel_name,
                buttons: tools
                    .iter()
                    .zip(&widths)
                    .map(|(tool, width)| ribbon::Button {
                        id: tool.id,
                        run: tool.id,
                        label: tool.label,
                        name: tool.label,
                        icon: tool.icon,
                        size: ButtonSize { width: width + extra, min_width: ribbon::BUTTON_MIN_WIDTH + extra },
                        enabled: true,
                        planned: false,
                        pressed: app.ui.sim_state.active_tool.as_deref() == Some(tool.id),
                        exit: false,
                        split: None,
                        app_paints: false,
                        covers: &[],
                    })
                    .collect(),
                cells: Vec::new(),
                commands: tools.iter().map(|t_tool| t_tool.id).collect(),
                icon: tools.first().map(|t_tool| t_tool.icon),
                enabled: true,
                open: is_open,
                running: None,
                more: Vec::new(),
            }
        })
        .collect();

    let ribbon_handles = ribbon::Handles {
        button: &["sim_ribbon:"],
        button_rect: "sim_ribbon_rect:",
        split: "sim_ribbon_split:",
        cell: &["sim_ribbon_cell:"],
        collapsed: "sim_ribbon_collapsed:",
        section: "sim_ribbon_section:",
        section_target: "sim_ribbon_section_rect:",
        group: "sim_ribbon_group:",
        running: "sim_ribbon_running:",
        reveal: "sim_ribbon_reveal",
        more: "sim_ribbon_more",
        more_row: "sim_ribbon_more:",
        collapsed_count: "sim_ribbon_collapsed_count",
        more_count: "sim_ribbon_more_count",
        trimmed_count: "sim_ribbon_trimmed_count",
        drag: "sim_ribbon_drag",
        drag_remove: "sim_ribbon_drag_remove",
    };

    let ribbon_row = ribbon::Row {
        groups,
        labels: true,
        small_icons: false,
        accent,
        exit: false,
        reveal: None,
        more_tip: "More toolbar panels",
        handles: ribbon_handles,
    };

    let mut get_more_items = |group_idx: usize| -> Option<Vec<kit::Item>> {
        let (_panel_name, tools) = panels_map.get(group_idx)?;
        let items: Vec<kit::Item> = tools
            .iter()
            .map(|t| {
                let mut item = kit::Item::action(t.id, t.label, t.icon);
                item.tip = Some(t.tip.to_string());
                item
            })
            .collect();
        Some(items)
    };

    let out = ribbon::show(ui, &ribbon_row, Rect::from_min_max(pos2(ribbon_left, top), r.max), &mut get_more_items);

    // 5. Process Ribbon Actions (Button Run & Panel Open/Toggle)
    for action in &out.actions {
        match action {
            ribbon::Action::Run { id, .. } => {
                app.ui.sim_state.active_tool = Some((*id).to_string());
                app.ui.sim_state.open_menu = None;
            }
            ribbon::Action::Section { group } | ribbon::Action::Open { group } => {
                if let Some((panel_name, _)) = panels_map.get(*group) {
                    if app.ui.sim_state.open_menu.as_deref() == Some(*panel_name) {
                        app.ui.sim_state.open_menu = None;
                    } else {
                        app.ui.sim_state.open_menu = Some((*panel_name).to_string());
                    }
                }
            }
            _ => {}
        }
    }

    // 6. Render Open Panel Dropdown Menu Popover
    if let Some(open_panel_name) = app.ui.sim_state.open_menu.clone() {
        if let Some((group_idx, (_, tools))) = panels_map.iter().enumerate().find(|(_, (name, _))| *name == open_panel_name) {
            let group_out = out.groups.iter().find(|g| g.group == group_idx);
            let anchor_rect = group_out.map_or(Rect::NOTHING, |g| if g.collapsed { g.rect } else { g.label });

            if anchor_rect.is_positive() {
                let popup_pos = pos2(anchor_rect.left(), anchor_rect.bottom() + 4.0);
                let min_w = anchor_rect.width().max(160.0);

                egui::Area::new(egui::Id::unique(("sim_panel_dropdown", open_panel_name.clone())))
                    .order(egui::Order::Foreground)
                    .fixed_pos(popup_pos)
                    .show(ui.ctx(), |ui| {
                        let frame_bg = if is_dark { Color32::from_rgb(24, 32, 42) } else { Color32::from_rgb(240, 244, 248) };
                        let border_color = if is_dark { Color32::from_rgb(44, 58, 74) } else { Color32::from_rgb(215, 225, 235) };

                        let frame = egui::Frame::new()
                            .fill(frame_bg)
                            .stroke(egui::Stroke::new(1.0, border_color))
                            .corner_radius(6.0)
                            .inner_margin(6.0);

                        frame.show(ui, |ui| {
                            ui.set_min_width(min_w);
                            ui.spacing_mut().item_spacing.y = 2.0;

                            for tool in tools {
                                let (row_rect, row_resp) = ui.allocate_exact_size(vec2(ui.available_width().max(min_w), 28.0), Sense::click());
                                if row_resp.hovered() {
                                    ui.painter().rect_filled(row_rect, 4.0, if is_dark { Color32::from_rgb(38, 50, 64) } else { Color32::from_rgb(220, 230, 240) });
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                }

                                let mut row_ui = ui.new_child(egui::UiBuilder::new().max_rect(row_rect.shrink(4.0)));
                                row_ui.horizontal(|ui| {
                                    let icon_size = vec2(20.0, 20.0);
                                    let (icon_rect, _) = ui.allocate_exact_size(icon_size, Sense::hover());
                                    kit::icons::paint_icon(ui.painter(), icon_rect, tool.icon, 1.0);

                                    ui.add_space(6.0);
                                    ui.label(egui::RichText::new(tool.label).font(FontId::proportional(13.0)).color(t.text));
                                });

                                if row_resp.clicked() {
                                    app.ui.sim_state.active_tool = Some(tool.id.to_string());
                                    app.ui.sim_state.open_menu = None;
                                }
                            }
                        });
                    });
            }
        }
    }

    None
}
