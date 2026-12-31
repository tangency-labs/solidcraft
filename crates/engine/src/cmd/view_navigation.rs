//! Stateless camera commands shared by the view navigators and programmatic callers.
use cad_geom::det::DetMath;
use cad_geom::vector::{directions_aligned, with_sense_of};
use serde_json::{Value, json};
use solidcraft_geom::prelude::*;
use solidcraft_viewport::{Camera, StandardView};

use super::CommandSpec;
use crate::params::{bad, direction3, num, req_vec2, req_vec3};
use crate::schema::view_navigation::{
    AmbientOcclusionParams, AmbientOcclusionResult, BrowserTreeParams, BrowserTreeResult, CameraReply, DisplayToggleParams, DisplayToggleResult,
    FitHomeParams, FitHomeResult, GraphicsPreset, GraphicsPresetParams, GraphicsPresetResult, HistoryDock, HistoryLayoutParams, HistoryLayoutResult,
    LayoutMode, LayoutParams, LayoutResult, NavigateParams, NavigateResult, NavigationBarParams, NavigationBarResult, NavigationTool,
    NavigatorParams, NormalToParams, NormalToReply, PerspectiveParams, PerspectiveResult, PresetQuality, RenderBrowser, RenderFocus, RenderLive,
    RenderPanelVisibilityParams, RenderPanelVisibilityResult, RenderSelect, RenderStageParams, RenderStageResult, RibbonTabsOnly,
    RibbonTabsOnlyParams, StandardViewParams, TabStep, TabStepParams, TimelinePanelParams, TimelinePanelResult, ToolParams, ToolResult,
    ToolbarResetAll, ToolbarResetAllParams, VisualStyle, VisualStyleParams, VisualStyleResult, ZoomTool,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Sel, Session};

const ZOOM_TOOL_CONTRACT: TypedContract<ZoomTool> = TypedContract::new();
const GROUND_SHADOW_CONTRACT: TypedContract<crate::schema::view_navigation::GroundShadowParams> = TypedContract::new();
const DISPLAY_TOGGLE_CONTRACT: TypedContract<DisplayToggleParams> = TypedContract::new();
const NAVIGATION_BAR_CONTRACT: TypedContract<NavigationBarParams> = TypedContract::new();
const FOCUS_CONTRACT: TypedContract<RenderFocus> = TypedContract::new();
const NAVIGATOR_CONTRACT: TypedContract<NavigatorParams> = TypedContract::new();
const RENDER_LIVE_CONTRACT: TypedContract<RenderLive> = TypedContract::new();
const RENDER_PANEL_VISIBILITY_CONTRACT: TypedContract<RenderPanelVisibilityParams> = TypedContract::new();
const BROWSER_CONTRACT: TypedContract<RenderBrowserRequest> = TypedContract::new();
const TAB_STEP_CONTRACT: TypedContract<TabStepParams> = TypedContract::new();
const STANDARD_VIEW_CONTRACT: TypedContract<StandardViewParams> = TypedContract::new();
const NORMAL_TO_CONTRACT: TypedContract<NormalToParams> = TypedContract::new();
const RIBBON_TABS_ONLY_CONTRACT: TypedContract<RibbonTabsOnlyParams> = TypedContract::new();
const TOOLBAR_RESET_ALL_CONTRACT: TypedContract<ToolbarResetAllParams> = TypedContract::new();
const BROWSER_TREE_CONTRACT: TypedContract<BrowserTreeParams> = TypedContract::new();
const TIMELINE_PANEL_CONTRACT: TypedContract<TimelinePanelParams> = TypedContract::new();
const LAYOUT_CONTRACT: TypedContract<LayoutParams> = TypedContract::new();
const HISTORY_LAYOUT_CONTRACT: TypedContract<HistoryLayoutParams> = TypedContract::new();
const GRAPHICS_PRESET_CONTRACT: TypedContract<GraphicsPresetParams> = TypedContract::new();
const AMBIENT_OCCLUSION_CONTRACT: TypedContract<AmbientOcclusionParams> = TypedContract::new();
const ISOLATE_OTHERS_CONTRACT: TypedContract<crate::schema::view_navigation::IsolateOthersParams> = TypedContract::new();
const PERSPECTIVE_CONTRACT: TypedContract<PerspectiveParams> = TypedContract::new();
const NAVIGATE_CONTRACT: TypedContract<NavigateParams> = TypedContract::new();
const TOOL_CONTRACT: TypedContract<ToolParams> = TypedContract::new();
const BODY_STYLES_CONTRACT: TypedContract<crate::schema::view_navigation::BodyStylesParams> = TypedContract::new();
const VISUAL_STYLE_CONTRACT: TypedContract<VisualStyleParams> = TypedContract::new();
const ORIGIN_AXES_ACROSS_VIEW_CONTRACT: TypedContract<crate::schema::view_navigation::OriginAxesAcrossViewParams> = TypedContract::new();
const SCALE_BAR_CONTRACT: TypedContract<crate::schema::view_navigation::ScaleBarParams> = TypedContract::new();

// Both existing request forms share the Browser command and its published schema.
#[derive(serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(untagged)]
enum RenderBrowserRequest {
    Open(RenderBrowser),
    Controls(RenderBrowserControls),
}

#[derive(serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct RenderBrowserControls {
    #[serde(skip_serializing_if = "Option::is_none")]
    by_look: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    search: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    query: Option<String>,
}

const RENDER_SELECT: TypedContract<RenderSelect> = TypedContract::new();
const STATUS_ITEMS_CONTRACT: TypedContract<crate::schema::view_navigation::StatusItemsParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
CommandSpec::new("view.status_details", "Viewport Status Details", crate::checked!("view.status_details", status_details))
    .icon("list").noundo().doc_only()
    .contract(&STATUS_ITEMS_CONTRACT).output(output_schema_for::<crate::status_details::StatusDetails>)
    .params("no parameters → current effect settings/detail capabilities and retained per-seam Continuity diagnostics, with current geometry validity; read-only, no evaluation"),
CommandSpec::new("view.status_items", "Viewport Status Items", crate::checked!("view.status_items", status_items))
    .icon("list").noundo().doc_only()
    .contract(&STATUS_ITEMS_CONTRACT).output(output_schema_for::<crate::status_items::StatusItems>)
    .params("no parameters → {items}; persistent viewport effects, oldest slot first, with structured settings and executable clear requests; read-only, no model evaluation"),
CommandSpec::new("view.browser", "Browser Tree", crate::checked!("view.browser", browser_tree))
    .icon("list").noundo().doc_only()
    .contract(&BROWSER_TREE_CONTRACT).output(output_schema_for::<BrowserTreeResult>)
    .params("visible?: bool (omitted: toggle) → visible?; show or hide the Browser tree panel, the design's tree of components, bodies and sketches (window setting)"),
CommandSpec::new("view.timeline", "History Timeline", crate::checked!("view.timeline", timeline_panel))
    .icon("list").noundo().doc_only()
    .contract(&TIMELINE_PANEL_CONTRACT).output(output_schema_for::<TimelinePanelResult>)
    .params("visible?: bool (omitted: toggle) → visible?; show or hide the History timeline bar with the design's features (window setting)"),
CommandSpec::new("view.fit", "Fit", crate::checked!("view.fit", fit))
    // F6 also fits: the window handles it itself (`keymap::RESERVED`), so End is the key that can change.
    .icon("fit").key("End").noundo().doc_only().any_part()
    .contract(&FIT_HOME_CONTRACT).output(output_schema_for::<FitHomeResult>)
    .params("no parameters → frame the active canvas or selection (with a drawing open, its sheet); display only"),
CommandSpec::new("view.home", "Home View", crate::checked!("view.home", home))
    .icon("home").key("Home").noundo().doc_only().any_part()
    .contract(&FIT_HOME_CONTRACT).output(output_schema_for::<FitHomeResult>)
    .params("no parameters → home orientation framing the active canvas (with a drawing open, its whole sheet); display only"),
CommandSpec::new("view.level", "Level View", crate::checked!("view.level", level))
    .icon("camera").noundo().doc_only().any_part()
    .contract(&FIT_HOME_CONTRACT).output(output_schema_for::<FitHomeResult>)
    .params("no parameters → turn a rolled view about its line of sight until up (the design's own top, when it has one) is up on the screen; keeps the direction, target, zoom and projection; display only"),
CommandSpec::new("view.roll_left", "Roll View Left", crate::checked!("view.roll_left", roll_left))
    .icon("camera").key("Alt+Left").noundo().doc_only().any_part()
    .contract(&FIT_HOME_CONTRACT).output(output_schema_for::<FitHomeResult>)
    .params("no parameters → roll the view 15° counterclockwise about its line of sight; keeps the direction, target, zoom and projection; display only"),
CommandSpec::new("view.roll_right", "Roll View Right", crate::checked!("view.roll_right", roll_right))
    .icon("camera").key("Alt+Right").noundo().doc_only().any_part()
    .contract(&FIT_HOME_CONTRACT).output(output_schema_for::<FitHomeResult>)
    .params("no parameters → roll the view 15° clockwise about its line of sight; keeps the direction, target, zoom and projection; display only"),
CommandSpec::new("view.tool", "Navigation Tool", crate::checked!("view.tool", tool))
    .icon("orbit").noundo().doc_only().any_part()
    .contract(&TOOL_CONTRACT).output(output_schema_for::<ToolResult>)
    .params("tool: orbit|pan|zoom|none → tool; latch a camera tool, none releases it (a drawing's sheet pans and zooms)"),
CommandSpec::new("view.tool.zoom", "Drag to Zoom", crate::checked!("view.tool.zoom", zoom_tool))
    .icon("zoom").noundo().doc_only().any_part()
    .contract(&ZOOM_TOOL_CONTRACT).output(output_schema_for::<ZoomTool>)
    .params("on?: bool (omitted: toggle) → on?; latch the Zoom tool for left-button drags. A shortcut assigned in the UI zooms while held"),
CommandSpec::new("view.pan_mode", "Pan Mode", crate::checked!("view.pan_mode", pan_mode))
    .icon("pan").noundo().doc_only()
    .contract(&DISPLAY_TOGGLE_CONTRACT).output(output_schema_for::<DisplayToggleResult>)
    .params("on?: bool (omitted: toggle) → on?; moving the pointer over the view pans it, no button held, until turned off, another mode or Esc"),
CommandSpec::new("view.orbit_mode", "Orbit Mode", crate::checked!("view.orbit_mode", orbit_mode))
    .icon("orbit").noundo().doc_only()
    .contract(&DISPLAY_TOGGLE_CONTRACT).output(output_schema_for::<DisplayToggleResult>)
    .params("on?: bool (omitted: toggle) → on?; moving the pointer over the view orbits it, no button held, until turned off, another mode or Esc"),
CommandSpec::new("view.zoom_mode", "Zoom Mode", crate::checked!("view.zoom_mode", zoom_mode))
    .icon("zoom").noundo().doc_only()
    .contract(&DISPLAY_TOGGLE_CONTRACT).output(output_schema_for::<DisplayToggleResult>)
    .params("on?: bool (omitted: toggle) → on?; moving the pointer up over the view zooms in and down zooms out, no button held, until turned off, another mode or Esc"),
CommandSpec::new("view.spin", "Continuous Orbit", crate::checked!("view.spin", spin))
    .icon("spin").noundo().doc_only()
    .contract(&DISPLAY_TOGGLE_CONTRACT).output(output_schema_for::<DisplayToggleResult>)
    .params("on?: bool (omitted: toggle) → on?; continuous orbit until the next click or key"),
CommandSpec::new("view.visual_style", "Visual Style", crate::checked!("view.visual_style", visual_style))
    .icon("style").noundo().doc_only()
    .contract(&VISUAL_STYLE_CONTRACT).output(output_schema_for::<VisualStyleResult>)
    .params("style: shaded_with_edges|shaded|wireframe|shaded_with_hidden_edges|shaded_with_sharp_edges|shaded_with_faint_tangents → style, index (0..5 in that order)"),
CommandSpec::new("view.body_styles", "Use Body Styles", crate::checked!("view.body_styles", body_styles))
    .icon("style").noundo().doc_only()
    .contract(&BODY_STYLES_CONTRACT).output(output_schema_for::<crate::schema::view_navigation::BodyStylesResult>)
    .params("enabled: bool → enabled. Use saved body styles when true. False applies the view style to every body without clearing saved styles"),
CommandSpec::new("view.wireframe", "Toggle Wireframe", crate::checked!("view.wireframe", wireframe))
    .icon("style_wireframe").noundo().doc_only()
    .contract(&DISPLAY_TOGGLE_CONTRACT).output(output_schema_for::<DisplayToggleResult>)
    .params("on?: bool (omitted: toggle) → on?; switch between wireframe and this view's last shaded style"),
CommandSpec::new("view.grid", "Grid", crate::checked!("view.grid", grid))
    .icon("style").noundo().doc_only()
    .contract(&DISPLAY_TOGGLE_CONTRACT).output(output_schema_for::<DisplayToggleResult>)
    .params("on?: bool (omitted: toggle) → on?; show the viewport grid"),
CommandSpec::new("view.quick_measure", "Quick Measurement", crate::checked!("view.quick_measure", quick_measure))
    .icon("measure").noundo().doc_only()
    .contract(&DISPLAY_TOGGLE_CONTRACT).output(output_schema_for::<DisplayToggleResult>)
    .params("on?: bool (omitted: toggle) → on?; show measurements for the current selection in the bottom right corner of the view"),
CommandSpec::new("view.ground_shadow", "Ground Shadow", crate::checked!("view.ground_shadow", ground_shadow))
    .icon("style").noundo().doc_only()
    .contract(&GROUND_SHADOW_CONTRACT).output(output_schema_for::<crate::schema::view_navigation::GroundShadowReply>)
    .params("mode: off|ellipse|projected; or on?: bool (omitted: toggle) → mode? or on?; display only, independent of ambient occlusion"),
CommandSpec::new("view.navigation_bar", "Navigation Bar", crate::checked!("view.navigation_bar", navigation_bar))
    .icon("pan").noundo().doc_only()
    .contract(&NAVIGATION_BAR_CONTRACT).output(output_schema_for::<NavigationBarResult>)
    .params("visible?: bool (omitted: toggle) → visible?; show the navigation bar (window setting)"),
CommandSpec::new("view.review", "Review", crate::checked!("view.review", review))
    .at("SOLID", "INSPECT").icon("review_mark").noundo().doc_only()
    .contract(&NAVIGATION_BAR_CONTRACT).output(output_schema_for::<NavigationBarResult>)
    .params("visible?: bool (omitted: toggle) → visible?; show the Review list and the review pins on the model, and let M mark (window setting; the markups themselves are markup.*)"),
CommandSpec::new("view.navigator", "Custom View Navigator", crate::checked!("view.navigator", navigator))
    .icon("nav_settings").noundo().doc_only()
    .contract(&NAVIGATOR_CONTRACT).output(output_schema_for::<NavigatorParams>)
    .params("style?: axes|custom; body?: body name|null; texture?: themed|modeled; arrows?, home?: bool → the navigator as set; the app's view navigator, never saved in the design; never opens a dialog (a toolbar start opens the Custom View Navigator panel)"),
CommandSpec::new("view.ribbon_tabs_only", "Ribbon Tabs Only", crate::checked!("view.ribbon_tabs_only", ribbon_tabs_only))
    .icon("chevron").noundo().doc_only().contract(&RIBBON_TABS_ONLY_CONTRACT).output(output_schema_for::<RibbonTabsOnly>)
    .params("on?: bool (omitted: switch) → on?; fold the ribbon to its tab row, a tab click shows its panels over the view (window setting)"),
CommandSpec::new("view.parts_library", "Parts library", parts_library)
    .icon("folder").noundo().doc_only().params("visible?: bool (omitted: toggle) → visible?; show the parts library card (window setting)"),
CommandSpec::new("view.toolbar_reset_all", "Reset All Toolbar Tabs", crate::checked!("view.toolbar_reset_all", toolbar_reset_all))
    .icon("restore").noundo().doc_only().contract(&TOOLBAR_RESET_ALL_CONTRACT).output(output_schema_for::<ToolbarResetAll>)
    .params("{} → {}; put the buttons of every toolbar tab back to their defaults (window setting; hidden tabs stay hidden); never asks"),
CommandSpec::new("view.render_focus", "Render Focus View", crate::checked!("view.render_focus", render_focus))
    .icon("render_scene").noundo().doc_only()
    .contract(&FOCUS_CONTRACT).output(output_schema_for::<RenderFocus>)
    .params("on: bool → {on}; per-window UI state, never saved in the design; headless validation only"),
CommandSpec::new("view.render_frame", "Render Frame Guides", crate::checked!("view.render_frame", render_frame))
    .icon("camera").noundo().doc_only()
    .contract(&RENDER_FRAME_CONTRACT)
    .output(crate::schema::output_schema_for::<crate::schema::view_navigation::RenderFrame>)
    .params("aspect?: 16:9|3:2|1:1|4:5|9:16|custom; thirds?, safe_area?, centre_mark?: bool. At least one field. Validated transient overlay request, echoed headlessly; never saves guides, changes output size, evaluates geometry or opens a dialog"),
CommandSpec::new("view.render_browser", "Render Browser", crate::checked!("view.render_browser", render_browser))
    .icon("list").noundo().doc_only()
    .contract(&BROWSER_CONTRACT).output(output_schema_for::<RenderBrowserRequest>)
    .params("open: bool; or by_look?: bool; search?: bool; query?: string (up to 1024 bytes) → validated transient Browser controls; never edits the design or opens a dialog"),
CommandSpec::new("view.render_inspector", "Render Inspector", crate::checked!("view.render_inspector", render_inspector))
    .icon("inspect").noundo().doc_only().contract(&RENDER_PANEL_VISIBILITY_CONTRACT).output(output_schema_for::<RenderPanelVisibilityResult>)
    .params("visible: bool → {visible}; per-document Inspector visibility; never edits the design or opens a dialog"),
CommandSpec::new("view.render_live", "Pause or Resume Live Render", crate::checked!("view.render_live", render_live))
    .icon("render_image").noundo().doc_only()
    .contract(&RENDER_LIVE_CONTRACT).output(output_schema_for::<RenderLive>)
    .params("paused: bool → {paused}; pause or resume this document's live Render preview; headless validation only, never saves settings or changes a final image"),
CommandSpec::new("view.render_select", "Render selection", crate::checked!("view.render_select", render_select))
    .contract(&RENDER_SELECT).output(output_schema_for::<RenderSelect>)
    .icon("select").noundo().doc_only()
    .params("kind: nothing|environment|lighting|light|shot|output|wear|sampling|effects|check; id?: bounded nonempty string for light/shot → validated transient Browser focus; never edits the design or opens a dialog"),
CommandSpec::new("view.render_stage", "Render Stage", crate::checked!("view.render_stage", render_stage))
    .icon("render_scene").noundo().doc_only()
    .contract(&RENDER_STAGE_CONTRACT).output(output_schema_for::<RenderStageResult>)
    .params("stage: look|light|frame|output → {stage}; per-document UI state, never edits or evaluates the design; headless validation only"),
CommandSpec::new("view.shots_strip", "Shots Strip", crate::checked!("view.shots_strip", shots_strip))
    .icon("camera").noundo().doc_only().contract(&RENDER_PANEL_VISIBILITY_CONTRACT).output(output_schema_for::<RenderPanelVisibilityResult>)
    .params("visible: bool → {visible}; Render Shots strip UI preference. Headless echo only, no document edits or undo"),
CommandSpec::new("view.render_dock", "Move Render Dock", crate::checked!("view.render_dock", render_dock))
    .at("RENDER", "SCENE").icon("settings").noundo().doc_only()
    .contract(&RENDER_DOCK_CONTRACT)
    .output(crate::schema::output_schema_for::<crate::schema::view_navigation::RenderDock>)
    .params("panel: inspector|browser; side: left|right → {panel, side}; Render dock UI preference; headless echo only, no document edits or undo"),
CommandSpec::new("view.layout", "Workspace layout", crate::checked!("view.layout", layout))
    .icon("settings").noundo().doc_only().contract(&LAYOUT_CONTRACT).output(output_schema_for::<LayoutResult>).params("mode: floating|compact → validated workspace layout; display only, never opens a dialog"),
CommandSpec::new("view.history_layout", "History layout", crate::checked!("view.history_layout", history_layout))
    .icon("settings").noundo().doc_only().contract(&HISTORY_LAYOUT_CONTRACT).output(output_schema_for::<HistoryLayoutResult>).params("width?: 1..1000000; dock?: bottom|left|under_browser|browser (browser: the history in the browser, no timeline); collapsed?: bool → validated layout request; display only, never opens a dialog"),
CommandSpec::new("view.graphics_preset", "Graphics Preset", crate::checked!("view.graphics_preset", graphics_preset))
    .icon("settings").noundo().doc_only().contract(&GRAPHICS_PRESET_CONTRACT).output(output_schema_for::<GraphicsPresetResult>).params("preset: default|performance|quality → preset, enabled, display_quality, supersampling, supersampling_adaptive; Default: AO, Normal, no SSAA; Quality: AO, Fine, adaptive 2x SSAA; Performance: no AO, Normal, no SSAA"),
CommandSpec::new("view.ambient_occlusion", "Ambient Occlusion", crate::checked!("view.ambient_occlusion", ambient_occlusion))
    .icon("settings").noundo().doc_only().contract(&AMBIENT_OCCLUSION_CONTRACT).output(output_schema_for::<AmbientOcclusionResult>).params("enabled: bool → enabled; apply soft contact shading in the GPU viewport"),
CommandSpec::new("view.isolate_others", "Show Isolated-Away Parts", crate::checked!("view.isolate_others", isolate_others))
    .icon("isolate").noundo().doc_only().contract(&ISOLATE_OTHERS_CONTRACT).output(output_schema_for::<crate::schema::view_navigation::IsolateOthersResult>).params("show?: hidden|transparent|wireframe, pick?: bool (at least one) → what was set; how the view shows the parts an Isolate hid: not at all, see-through, or as their edges, and whether a click on them selects them (pick: true) or goes through them; display only, never opens a dialog"),
CommandSpec::new("view.origin_axes_across_view", "Origin Axes Across the Whole View", crate::checked!("view.origin_axes_across_view", origin_axes_across_view))
    .icon("origin").noundo().doc_only().contract(&ORIGIN_AXES_ACROSS_VIEW_CONTRACT).output(output_schema_for::<crate::schema::view_navigation::OriginAxesAcrossViewResult>).params("enabled: bool → enabled; extend the origin axes across the view, or keep the short axes when false; display only, never opens a dialog"),
CommandSpec::new("view.perspective", "Perspective view", crate::checked!("view.perspective", perspective))
    .icon("perspective").noundo().doc_only().contract(&PERSPECTIVE_CONTRACT).output(output_schema_for::<PerspectiveResult>).params("enabled: bool → enabled; draw the view in perspective, or orthographic when false; a sketch being edited is always shown orthographic"),
CommandSpec::new("view.scale_bar", "Scale Bar", crate::checked!("view.scale_bar", scale_bar))
    .icon("measure").noundo().doc_only().contract(&SCALE_BAR_CONTRACT).output(output_schema_for::<crate::schema::view_navigation::ScaleBarResult>).params("enabled: bool → enabled; show a bar in the view's bottom left corner and the round length it stands for in the design's units (at the view's centre in perspective), or hide it when false; display only, never opens a dialog"),
CommandSpec::new("view.angle_readout", "View Angles", crate::checked!("view.angle_readout", angle_readout))
    .icon("camera").noundo().doc_only().contract(&ANGLE_READOUT_CONTRACT).output(crate::schema::output_schema_for::<crate::schema::view_navigation::AngleReadoutResult>).params("enabled: bool → enabled; show the view's pitch, yaw and roll (degrees, as view.apply's camera in radians) and Ortho or Persp under the orientation gizmo; display only, never opens a dialog"),
CommandSpec::new("view.navigate", "Navigate View", crate::checked!("view.navigate", navigate))
    .icon("orbit")
    .noundo()
    .doc_only()
    .contract(&NAVIGATE_CONTRACT)
    .output(output_schema_for::<NavigateResult>)
    .params("camera: Camera; direction?: [x,y,z] in the camera's up-axis frame; or action: left|right|up|down|clockwise|counterclockwise|turn_around|level|home|fit, degrees?: 0..180 (how far left|right|up|down|clockwise|counterclockwise turn; default 90), fit?: bool (frame the whole model from the new direction as well, as home does; default false); or motion: pan|orbit|zoom, delta?: [dx,dy] (pixels, each ±10000), free_orbit?: bool (orbit through poles, default false), viewport?: [width,height] (1..1000000, required for pan or pivot), pivot?: [x,y,z] (also keeps a pivot fixed across direction or turn actions), factor?: 0.05..20 (required for zoom), anchor?: [x,y,z] → camera, fit, continuous?"),
CommandSpec::new("view.normal_to", "Normal to Selection", crate::checked!("view.normal_to", normal_to))
        .icon("camera")
        .noundo()
        .enabled(|s| normal_target(s).map(|_| ()).ok_or_else(|| normal_needs(s).into()))
        .contract(&NORMAL_TO_CONTRACT)
        .output(output_schema_for::<NormalToReply>)
        .params("camera?: Camera (default: current session camera or home view) → camera; look along a straight edge or normal to a planar edge, face, cut face of a section, plane, finished sketch curve or profile; use the mean radial direction on a cylinder segment and the normal at the original pick on other curved faces; aim at the circle center for rims and arcs, preferring a selected rim over its wall; a flat face or straight edge picked right after it sets the top of the view: the face's outward normal or the edge's direction points up on the screen, on both sides (ignored when it runs along the view); section?: a plane's id in the Section Analysis, hidden or not, or a saved section's name (its first plane), faced from its open side instead of the selection and centered on what it cuts (`cuts`: whether it cuts a visible body; if not, the view keeps looking where it did); repeat while aligned to flip the side; preserves scale and projection"),
CommandSpec::new("view.front", "Front View", crate::checked!("view.front", front)).icon("view_front").noundo().key("Ctrl+1").contract(&STANDARD_VIEW_CONTRACT).output(output_schema_for::<CameraReply>).params(STANDARD_PARAMS),
CommandSpec::new("view.back", "Back View", crate::checked!("view.back", back)).icon("view_back").noundo().key("Ctrl+2").contract(&STANDARD_VIEW_CONTRACT).output(output_schema_for::<CameraReply>).params(STANDARD_PARAMS),
CommandSpec::new("view.left", "Left View", crate::checked!("view.left", left)).icon("view_left").noundo().key("Ctrl+3").contract(&STANDARD_VIEW_CONTRACT).output(output_schema_for::<CameraReply>).params(STANDARD_PARAMS),
CommandSpec::new("view.right", "Right View", crate::checked!("view.right", right)).icon("view_right").noundo().key("Ctrl+4").contract(&STANDARD_VIEW_CONTRACT).output(output_schema_for::<CameraReply>).params(STANDARD_PARAMS),
CommandSpec::new("view.top", "Top View", crate::checked!("view.top", top)).icon("view_top").noundo().key("Ctrl+5").contract(&STANDARD_VIEW_CONTRACT).output(output_schema_for::<CameraReply>).params(STANDARD_PARAMS),
CommandSpec::new("view.bottom", "Bottom View", crate::checked!("view.bottom", bottom)).icon("view_bottom").noundo().key("Ctrl+6").contract(&STANDARD_VIEW_CONTRACT).output(output_schema_for::<CameraReply>).params(STANDARD_PARAMS),
CommandSpec::new("view.isometric", "Isometric View", crate::checked!("view.isometric", isometric)).icon("view_iso").noundo().key("Ctrl+7").contract(&STANDARD_VIEW_CONTRACT).output(output_schema_for::<CameraReply>).params(STANDARD_PARAMS),
CommandSpec::new("view.next_tab", "Next Tab", crate::checked!("view.next_tab", next_tab))
    .icon("chevron_right").noundo().doc_only().key("Ctrl+Tab").contract(&TAB_STEP_CONTRACT).output(output_schema_for::<TabStep>)
    .params("no parameters → step: 1; the window shows the design tab to the right of the shown one (after the last, the first); never edits the design or opens a dialog"),
CommandSpec::new("view.previous_tab", "Previous Tab", crate::checked!("view.previous_tab", previous_tab))
    .icon("chevron_right").noundo().doc_only().key("Ctrl+Shift+Tab").contract(&TAB_STEP_CONTRACT).output(output_schema_for::<TabStep>)
    .params("no parameters → step: -1; the window shows the design tab to the left of the shown one (before the first, the last); never edits the design or opens a dialog")];

const STANDARD_PARAMS: &str = "camera?: Camera (default: current session camera or home view) → camera; turns to that standard view as the axes navigator does, keeping target, distance and projection";

/// The standard view a `view.front` … `view.isometric` command turns to.
pub fn standard_view(id: &str) -> Option<StandardView> {
    Some(match id {
        "view.front" => StandardView::Front,
        "view.back" => StandardView::Back,
        "view.left" => StandardView::Left,
        "view.right" => StandardView::Right,
        "view.top" => StandardView::Top,
        "view.bottom" => StandardView::Bottom,
        "view.isometric" => StandardView::Iso,
        _ => return None,
    })
}

fn front(s: &mut Session, p: &Value) -> Result<Value> {
    turn_to(s, p, "view.front")
}
fn back(s: &mut Session, p: &Value) -> Result<Value> {
    turn_to(s, p, "view.back")
}
fn left(s: &mut Session, p: &Value) -> Result<Value> {
    turn_to(s, p, "view.left")
}
fn right(s: &mut Session, p: &Value) -> Result<Value> {
    turn_to(s, p, "view.right")
}
fn top(s: &mut Session, p: &Value) -> Result<Value> {
    turn_to(s, p, "view.top")
}
fn bottom(s: &mut Session, p: &Value) -> Result<Value> {
    turn_to(s, p, "view.bottom")
}
fn isometric(s: &mut Session, p: &Value) -> Result<Value> {
    turn_to(s, p, "view.isometric")
}

/// A view command's `camera` as its handler reads it: a [`Camera`] with finite fields, a positive
/// distance and a field of view in [0, π). None for anything else, which the handlers refuse as
/// "invalid camera" (and `CameraParam`, its contract type, too).
#[doc(hidden)]
pub fn camera_form(v: &Value) -> Option<Camera> {
    serde_json::from_value::<Camera>(v.clone()).ok().filter(usable_camera)
}

fn usable_camera(cam: &Camera) -> bool {
    cam.is_valid() && cam.fov.is_finite() && (0.0..std::f64::consts::PI).contains(&cam.fov)
}

/// The camera a view command turns: the one given, else the session's, else the home view.
fn given_camera(s: &Session, p: &Value) -> Result<Option<Camera>> {
    Ok(match p.get("camera") {
        Some(value) => camera_form(value),
        None => Some(match s.camera {
            Some(c) => c,
            None => crate::view::home_camera(s)?,
        })
        .filter(usable_camera),
    })
}

/// The reply of a view command that turned the camera to `camera`.
fn camera_reply(cmd: &str, camera: Camera) -> Result<Value> {
    serde_json::to_value(CameraReply { camera, param_warnings: Vec::new() }).map_err(|e| bad(cmd, e.to_string()))
}

fn turn_to(s: &mut Session, p: &Value, cmd: &str) -> Result<Value> {
    let view = standard_view(cmd).ok_or_else(|| bad(cmd, "not a standard view"))?;
    let mut cam = given_camera(s, p)?.ok_or_else(|| bad(cmd, "invalid camera"))?;
    cam.set_view(view);
    s.camera = Some(cam);
    camera_reply(cmd, cam)
}

const NORMAL_TO_NEEDS: &str =
    "select a planar face, a cut face of a section, a plane, a straight or planar edge, or a finished sketch curve or profile";

/// The cosine from which a second pick runs along the view: within 1e-5 of a radian.
const ALONG_VIEW: f64 = 1.0 - 5e-11;

/// On an exact cylinder the oriented unit normal is the signed radial
/// component of (point - origin) divided by R. This affine map commutes
/// with the area mean. The centroid itself is generally inside the wall.
fn cylinder_mean_pick(shape: &solidcraft_kernel::Body, index: usize) -> Option<cad_values::Vec3> {
    let c = solidcraft_kernel::exact_cylinder_face(shape, index)?;
    let (area, centroid) = shape.face_centroid(index).ok()??;
    if !area.is_finite() || area <= 0.0 || !centroid.is_finite() || !c.radius.is_finite() || c.radius <= shape.tolerance() {
        return None;
    }
    // A wide arc can still have a clear mean. Reject cancellation near the
    // axis (a complete wall), allowing for the centroid's relative accuracy.
    let gap = c.off(centroid);
    if !gap.is_finite() || gap + shape.tolerance().max(1e-5 * c.radius) >= c.radius {
        return None;
    }
    // The caller checks the trim and the material side at this point.
    solidcraft_kernel::FaceSurface::Cylinder { origin: c.axis_point, axis: c.axis, radius: c.radius }.nearest(centroid)
}

/// The point and normal Look At uses, and how many picks into the selection it found them.
fn normal_target(s: &Session) -> Option<(usize, cad_values::Vec3, cad_values::Vec3)> {
    let state = s.world_state().ok()?;
    for (at, pick) in s.selection.iter().enumerate() {
        let Sel::Face { body, index, point } = pick else {
            if let Some((point, normal)) = pick_target(s, pick) {
                return Some((at, point, normal));
            }
            continue;
        };
        let shape = &state.body(body)?.body;
        if !point.is_finite() || *index >= shape.face_count() {
            return None;
        }
        if let Some(plane) = shape.planar_face(*index) {
            return Some((at, *point, plane.normal()));
        }
        // A selected circular boundary still identifies the rim (#38907).
        if s.active_sketch.is_none()
            && let Some((center, axis)) = s.selection.iter().find_map(|item| {
                let Sel::Edge { body: name, index: edge, point: at } = item else { return None };
                if name != body || !at.is_finite() {
                    return None;
                }
                let (center, axis, _) = solidcraft_kernel::datum::edge_circle(shape, *edge).ok()?;
                solidcraft_kernel::face_edge_indices(shape, *index).contains(edge).then_some((center, axis))
            })
        {
            return Some((at, center, axis));
        }
        // Never skip an invalid face to look at an unrelated one. A later real
        // pick on the same face can supply the point missing from an earlier pick.
        let hit = if s.is_face_spot(pick) {
            s.selection.iter().find_map(|item| match item {
                Sel::Face { body: b, index: i, point: p } if b == body && i == index && !s.is_face_spot(item) => Some(*p),
                _ => None,
            })
        } else {
            Some(*point)
        };
        let target = |spot: cad_values::Vec3| {
            let normal = shape.face_normal_at(*index, spot).ok()??;
            normal.is_finite().then_some((spot, normal))
        };
        // Validate an explicit hit even when the segment determines the view.
        // On a whole cylinder the normals cancel, so keep the original hit.
        let picked = match hit {
            Some(spot) => Some(target(spot)?),
            None => None,
        };
        return cylinder_mean_pick(shape, *index).and_then(target).or(picked).map(|(point, normal)| (at, point, normal));
    }
    None
}

/// Where the pick after the one Look At faces puts the top of the screen (#38905): the way a flat
/// face looks, or a straight edge runs. An edge runs both ways (`true`). Any other pick there,
/// and every later one, says nothing.
fn top_pick(s: &Session, faced: usize) -> Option<(cad_values::Vec3, bool)> {
    let state = s.world_state().ok()?;
    match s.selection.get(faced.checked_add(1)?)? {
        Sel::Face { body, index, .. } => Some((state.body(body)?.body.planar_face(*index)?.normal(), false)),
        Sel::Edge { body, index, .. } if s.active_sketch.is_none() => {
            let (_, direction) = solidcraft_kernel::datum::edge_line(&state.body(body)?.body, *index).ok()?;
            Some((direction, true))
        }
        _ => None,
    }
}

/// `cam` seen from `direction`, with the top the second pick asks for, else as Look At turns
/// for one pick. Of the two ways an edge runs, the one that the shortest turn from `cam` brings
/// nearer the top.
fn facing(cam: &Camera, direction: cad_values::Vec3, top: Option<(cad_values::Vec3, bool)>) -> Camera {
    top.and_then(|(up, either_way)| {
        let up = if either_way {
            // Flipping the side, or facing it already, keeps the top there is. A top view stops a
            // hair short of vertical, so the shortest turn to its other side would tip it over.
            let along = directions_aligned(cam.back().into(), direction.into(), 0.999, true);
            let near = if along { cam.basis().1 } else { cam.turned_to(direction, false).basis().1 };
            with_sense_of(up.into(), near.into(), 1e-24).map_or(up, cad_values::Vec3::from)
        } else {
            up
        };
        cam.looking_from_with_top(direction, up)
    })
    .unwrap_or_else(|| cam.looking_from(direction))
}

/// The point and normal of a pick other than a face ([`normal_target`] takes those).
fn pick_target(s: &Session, selection: &Sel) -> Option<(cad_values::Vec3, cad_values::Vec3)> {
    let state = s.world_state().ok()?;
    match selection {
        // The section's own plane, its normal towards the side it hides: that is where its cut
        // face is seen from.
        Sel::CutFace { plane, point, .. } => Some((*point, s.cut_plane_at(*plane, *point)?.normal)),
        Sel::Edge { body, index, point } if s.active_sketch.is_none() && point.is_finite() => {
            let shape = &state.body(body)?.body;
            // A line has no unique supporting plane. Sight along it instead. For an
            // arc the centre of its underlying circle can lie well outside the trim.
            if let Ok((_, direction)) = solidcraft_kernel::datum::edge_line(shape, *index) {
                return Some((*point, direction));
            }
            if let Ok((center, axis, _)) = solidcraft_kernel::datum::edge_circle(shape, *index) {
                return Some((center, axis));
            }
            let plane = solidcraft_kernel::edge_wire_plane(shape, &[*index]).ok()??;
            Some((*point, plane.normal()))
        }
        // Sketch picks carry an entity id, not a hit point. Only planar entities
        // live in curves; a spatial wire must not inherit the sketch's base plane.
        Sel::ExternalSketchCurve { sketch, id } | Sel::SketchCurve { sketch: Some(sketch), id } if s.active_sketch.is_none() => {
            let solved = state.sketch(*sketch)?;
            let sk = &solved.sketch;
            let index = sk.curve_index(id)?;
            let at = sk.center(index).or_else(|| {
                // A bowed curve can lie entirely outside a tight view of its chord midpoint.
                match &sk.curves.get(index)?.kind {
                    // The control points of a closed spline need not lie on it.
                    solidcraft_sketch::CurveKind::Spline { .. } => sk.polyline(index).first().copied(),
                    solidcraft_sketch::CurveKind::Conic { a, .. } => sk.point(*a),
                    _ => Some(sk.line_or_arc_seg(index)?.mid()),
                }
            })?;
            Some((solved.plane.to_world(at), solved.plane.normal()))
        }
        Sel::Plane { name, feature: picked } => {
            // The design's world planes keep the precedence they always had: `XY` looks at the
            // design's XY plane before a construction plane of the same name answers (an older
            // design can hold one named `XY`) (#7313 review). A component origin key follows
            // its placement, with a construction plane of the same name still winning over it.
            let feature = || {
                crate::view::construction_planes(s).into_iter().find(|(f, n, _)| picked.map_or(n == name, |id| *f == id)).map(|(_, _, plane)| plane)
            };
            let plane = if picked.is_some() {
                feature()
            } else if crate::origins::datum(name).is_some() {
                feature().or_else(|| s.origin_plane(name))
            } else {
                cad_values::Plane::named(name).or_else(feature)
            };
            plane.map(|plane| (plane.origin, plane.normal()))
        }
        // A finished sketch over a face takes the click there, so its profile stands for the face
        // (#33732). Look At frames the whole of the sketch being edited instead.
        Sel::Profile { sketch, index } if s.active_sketch != Some(*sketch) => {
            let solved = state.sketch(*sketch)?;
            let profile = solved.profiles.get(*index)?;
            Some((solved.plane.to_world(profile.centroid), solved.plane.normal()))
        }
        _ => None,
    }
}

fn normal_needs(s: &Session) -> &'static str {
    if s.selection.iter().any(|item| matches!(item, Sel::Face { .. })) {
        "the selected face has no unique viewing direction without a valid surface point"
    } else {
        NORMAL_TO_NEEDS
    }
}

fn status_details(s: &mut Session, p: &Value) -> Result<Value> {
    let p = if p.is_null() { json!({}) } else { p.clone() };
    if !p.as_object().is_some_and(|object| object.is_empty()) {
        return Err(bad("view.status_details", "parameters must be an empty object"));
    }
    let _: crate::schema::view_navigation::StatusItemsParams = serde_json::from_value(p).map_err(|e| bad("view.status_details", e.to_string()))?;
    let items =
        s.status_items().into_iter().map(|source| crate::status_details::StatusDetailItem { has_details: source.has_details(), source }).collect();
    serde_json::to_value(crate::status_details::StatusDetails {
        document_id: s.document_id.clone(),
        items,
        continuity: s.continuity_details(),
        param_warnings: Vec::new(),
    })
    .map_err(|e| bad("view.status_details", e.to_string()))
}

fn normal_to(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "view.normal_to";
    let section = p.get("section").filter(|v| !v.is_null()).map(|v| super::section::faced_plane(s, v, cmd)).transpose()?;
    let picked = match section {
        Some(_) => None,
        None => Some(normal_target(s).ok_or_else(|| bad(cmd, normal_needs(s)))?),
    };
    let cam = given_camera(s, p)?
        .filter(|cam| cam.yaw.abs() <= 1e6 && cam.roll.abs() <= 1e6 && cam.pitch.abs() <= std::f64::consts::FRAC_PI_2)
        .ok_or_else(|| bad(cmd, "invalid camera"))?;
    // A section hides its normal's side, so its cut is seen from there. A plane that cuts nothing
    // keeps the view where it looked, on the plane.
    let middle = section.and_then(|c| crate::view::section_middle(s, &c));
    let faced = section.map(|c| {
        let looked_at = || cad_values::Plane::from_normal(c.origin, c.normal).map_or(cam.target, |on| on.to_world(on.to_local(cam.target)));
        (middle.unwrap_or_else(looked_at), c.normal)
    });
    let (point, normal) = faced.or(picked.map(|(_, point, normal)| (point, normal))).ok_or_else(|| bad(cmd, NORMAL_TO_NEEDS))?;
    // A second pick that runs along the view says nothing about its top.
    let top = picked.and_then(|(at, ..)| top_pick(s, at)).filter(|(up, _)| !directions_aligned(normal.into(), (*up).into(), ALONG_VIEW, true));
    let mut to = facing(&cam, normal, top);
    // Promoted from viewport::look_at_selection: asking again from the normal side flips it. Where
    // only the top changes, because a second pick was added, it turns the picture first.
    if cam.back().dot(normal) > 0.999 && (top.is_none() || directions_aligned(cam.basis().1.into(), to.basis().1.into(), 0.999, false)) {
        to = facing(&cam, -normal, top);
    }
    to.target = point;
    s.camera = Some(to);
    typed_reply(cmd, NormalToReply { camera: to, cuts: section.map(|_| middle.is_some()), param_warnings: Vec::new() })
}

// UI-owned settings follow the layout command: validate here, apply in the UI adapter.
fn view_params(p: &Value, cmd: &str, allowed: &[&str]) -> Result<()> {
    let object = p.as_object().ok_or_else(|| bad(cmd, "parameters must be an object"))?;
    if let Some(key) = object.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(bad(cmd, format!("unknown parameter: {key}")));
    }
    Ok(())
}

const FIT_HOME_CONTRACT: TypedContract<FitHomeParams> = TypedContract::new();

fn fit(_s: &mut Session, p: &Value) -> Result<Value> {
    view_params(p, "view.fit", &[])?;
    Ok(json!({}))
}

fn home(_s: &mut Session, p: &Value) -> Result<Value> {
    view_params(p, "view.home", &[])?;
    Ok(json!({}))
}

fn level(_s: &mut Session, p: &Value) -> Result<Value> {
    view_params(p, "view.level", &[])?;
    Ok(json!({}))
}

fn roll_left(_s: &mut Session, p: &Value) -> Result<Value> {
    view_params(p, "view.roll_left", &[])?;
    Ok(json!({}))
}

fn roll_right(_s: &mut Session, p: &Value) -> Result<Value> {
    view_params(p, "view.roll_right", &[])?;
    Ok(json!({}))
}

fn tool(_s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "view.tool";
    view_params(p, cmd, &["tool"])?;
    let tool = match p.get("tool").and_then(Value::as_str) {
        Some("orbit") => NavigationTool::Orbit,
        Some("pan") => NavigationTool::Pan,
        Some("zoom") => NavigationTool::Zoom,
        Some("none") => NavigationTool::None,
        _ => return Err(bad(cmd, "tool must be orbit, pan, zoom or none")),
    };
    typed_reply(cmd, ToolResult { tool, param_warnings: Vec::new() })
}

fn visual_style(_s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "view.visual_style";
    view_params(p, cmd, &["style"])?;
    let style = match p.get("style").and_then(Value::as_str) {
        Some("shaded_with_edges") => VisualStyle::ShadedWithEdges,
        Some("shaded") => VisualStyle::Shaded,
        Some("wireframe") => VisualStyle::Wireframe,
        Some("shaded_with_hidden_edges") => VisualStyle::ShadedWithHiddenEdges,
        Some("shaded_with_sharp_edges") => VisualStyle::ShadedWithSharpEdges,
        Some("shaded_with_faint_tangents") => VisualStyle::ShadedWithFaintTangents,
        _ => {
            return Err(bad(
                cmd,
                "style must be shaded_with_edges, shaded, wireframe, shaded_with_hidden_edges, shaded_with_sharp_edges or shaded_with_faint_tangents",
            ));
        }
    };
    typed_reply(cmd, VisualStyleResult { style, index: style.index(), param_warnings: Vec::new() })
}

fn body_styles(_s: &mut Session, p: &Value) -> Result<Value> {
    use crate::schema::view_navigation::{BodyStylesParams, BodyStylesResult};
    let cmd = "view.body_styles";
    view_params(p, cmd, &["enabled"])?;
    let BodyStylesParams { enabled } = crate::schema::read(cmd, p)?;
    typed_reply(cmd, BodyStylesResult { enabled, param_warnings: Vec::new() })
}

fn view_toggle(p: &Value, cmd: &str, key: &str) -> Result<Value> {
    view_params(p, cmd, &[key])?;
    match p.get(key) {
        Some(value) => value.as_bool().map(|on| json!({key: on})).ok_or_else(|| bad(cmd, format!("{key} must be a boolean"))),
        None => Ok(json!({})),
    }
}

fn zoom_tool(_s: &mut Session, p: &Value) -> Result<Value> {
    view_toggle(p, "view.tool.zoom", "on")
}

fn pan_mode(_s: &mut Session, p: &Value) -> Result<Value> {
    view_toggle(p, "view.pan_mode", "on")
}

fn orbit_mode(_s: &mut Session, p: &Value) -> Result<Value> {
    view_toggle(p, "view.orbit_mode", "on")
}

fn zoom_mode(_s: &mut Session, p: &Value) -> Result<Value> {
    view_toggle(p, "view.zoom_mode", "on")
}

fn spin(_s: &mut Session, p: &Value) -> Result<Value> {
    view_toggle(p, "view.spin", "on")
}
fn wireframe(_s: &mut Session, p: &Value) -> Result<Value> {
    view_toggle(p, "view.wireframe", "on")
}
fn grid(_s: &mut Session, p: &Value) -> Result<Value> {
    view_toggle(p, "view.grid", "on")
}
fn quick_measure(_s: &mut Session, p: &Value) -> Result<Value> {
    view_toggle(p, "view.quick_measure", "on")
}
fn ground_shadow(_s: &mut Session, p: &Value) -> Result<Value> {
    if let Some(mode) = p.get("mode") {
        view_params(p, "view.ground_shadow", &["mode"])?;
        return match mode.as_str() {
            Some(mode @ ("off" | "ellipse" | "projected")) => Ok(json!({"mode":mode})),
            _ => Err(bad("view.ground_shadow", "mode must be off, ellipse or projected")),
        };
    }
    view_toggle(p, "view.ground_shadow", "on")
}
fn navigation_bar(_s: &mut Session, p: &Value) -> Result<Value> {
    view_toggle(p, "view.navigation_bar", "visible")
}
fn review(_s: &mut Session, p: &Value) -> Result<Value> {
    view_toggle(p, "view.review", "visible")
}
fn parts_library(_s: &mut Session, p: &Value) -> Result<Value> {
    view_toggle(p, "view.parts_library", "visible")
}

/// `view.browser`: the Browser tree panel is a window setting, so the engine only checks the
/// request and echoes it. The window opens or closes the panel; the design is not changed.
fn browser_tree(_s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "view.browser";
    // The request is an object: serde would read a list as the fields in order, so a call
    // like `[]` would answer instead of being refused.
    let p = match p {
        Value::Null => json!({}),
        Value::Object(_) => p.clone(),
        _ => return Err(bad(cmd, "parameters must be an object")),
    };
    let request: BrowserTreeParams = serde_json::from_value(p).map_err(|e| bad(cmd, e.to_string()))?;
    serde_json::to_value(BrowserTreeResult { visible: request.visible, param_warnings: Vec::new() }).map_err(|e| bad(cmd, e.to_string()))
}

/// `view.timeline`: the History timeline bar is a window setting, so the engine only checks the
/// request and echoes it. The window opens or closes the panel; the design is not changed.
fn timeline_panel(_s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "view.timeline";
    let p = match p {
        Value::Null => json!({}),
        Value::Object(_) => p.clone(),
        _ => return Err(bad(cmd, "parameters must be an object")),
    };
    let request: TimelinePanelParams = serde_json::from_value(p).map_err(|e| bad(cmd, e.to_string()))?;
    serde_json::to_value(TimelinePanelResult { visible: request.visible, param_warnings: Vec::new() }).map_err(|e| bad(cmd, e.to_string()))
}

fn ribbon_tabs_only(_s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "view.ribbon_tabs_only";
    let p = match p {
        Value::Null => json!({}),
        Value::Object(_) => p.clone(),
        _ => return Err(bad(cmd, "parameters must be an object")),
    };
    let request: RibbonTabsOnlyParams = serde_json::from_value(p).map_err(|e| bad(cmd, e.to_string()))?;
    serde_json::to_value(RibbonTabsOnly { on: request.on, param_warnings: Vec::new() }).map_err(|e| crate::EngineError::Other(e.to_string()))
}

/// `view.toolbar_reset_all`: check that the call has no parameters. The window then resets its
/// toolbar customisation; the session and the design are not changed.
fn toolbar_reset_all(_s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "view.toolbar_reset_all";
    let p = match p {
        Value::Null => json!({}),
        Value::Object(_) => p.clone(),
        _ => return Err(bad(cmd, "parameters must be an object")),
    };
    let _: ToolbarResetAllParams = serde_json::from_value(p).map_err(|e| bad(cmd, e.to_string()))?;
    serde_json::to_value(ToolbarResetAll { param_warnings: Vec::new() }).map_err(|e| crate::EngineError::Other(e.to_string()))
}

fn status_items(s: &mut Session, p: &Value) -> Result<Value> {
    if !p.is_object() {
        return Err(bad("view.status_items", "parameters must be an empty object"));
    }
    let _: crate::schema::view_navigation::StatusItemsParams =
        serde_json::from_value(p.clone()).map_err(|e| bad("view.status_items", e.to_string()))?;
    Ok(json!(crate::status_items::StatusItems { items: s.status_items() }))
}

/// The app sets the navigator; the engine checks the parameters and that a named body exists.
fn navigator(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "view.navigator";
    let request: NavigatorParams = serde_json::from_value(if p.is_null() { json!({}) } else { p.clone() }).map_err(|e| bad(cmd, e.to_string()))?;
    if let Some(Some(name)) = &request.body
        && s.world_state()?.body(name).is_none()
    {
        return Err(bad(cmd, format!("no body named `{name}`")));
    }
    serde_json::to_value(request).map_err(|e| bad(cmd, e.to_string()))
}

fn render_focus(_s: &mut Session, p: &Value) -> Result<Value> {
    let request: RenderFocus = serde_json::from_value(p.clone()).map_err(|e| bad("view.render_focus", e.to_string()))?;
    Ok(json!(request))
}

fn render_live(_s: &mut Session, p: &Value) -> Result<Value> {
    let request: RenderLive = serde_json::from_value(p.clone()).map_err(|e| bad("view.render_live", e.to_string()))?;
    Ok(json!(request))
}

fn render_select(s: &mut Session, p: &Value) -> Result<Value> {
    let request: RenderSelect = serde_json::from_value(p.clone()).map_err(|e| bad("view.render_select", e.to_string()))?;
    let result = serde_json::to_value(request).map_err(|e| bad("view.render_select", e.to_string()))?;
    if s.has_selection() {
        s.clear_selection();
        s.refresh_display();
    }
    Ok(result)
}

fn render_browser(_s: &mut Session, p: &Value) -> Result<Value> {
    if !p.is_object() {
        return Err(bad("view.render_browser", "expected an object with Browser controls"));
    }
    if p.get("open").is_some() {
        let request: RenderBrowser = serde_json::from_value(p.clone()).map_err(|e| bad("view.render_browser", e.to_string()))?;
        return Ok(json!(request));
    }
    let request: RenderBrowserControls = serde_json::from_value(p.clone()).map_err(|e| bad("view.render_browser", e.to_string()))?;
    if request.by_look.is_none() && request.search.is_none() && request.query.is_none() {
        return Err(bad("view.render_browser", "expected at least one Browser control"));
    }
    if request.query.as_ref().is_some_and(|q| q.len() > 1024) {
        return Err(bad("query", "expected at most 1024 bytes"));
    }
    serde_json::to_value(request).map_err(|e| bad("view.render_browser", e.to_string()))
}

static RENDER_FRAME_CONTRACT: crate::schema::TypedContract<crate::schema::view_navigation::RenderFrame> = crate::schema::TypedContract::new();

fn render_frame(_s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "view.render_frame";
    let request: crate::schema::view_navigation::RenderFrame = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    if request.aspect.is_none() && request.thirds.is_none() && request.safe_area.is_none() && request.centre_mark.is_none() {
        return Err(bad(cmd, "expected at least one frame control"));
    }
    serde_json::to_value(request).map_err(|e| bad(cmd, e.to_string()))
}

const RENDER_STAGE_CONTRACT: TypedContract<RenderStageParams> = TypedContract::new();

fn render_stage(_s: &mut Session, p: &Value) -> Result<Value> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Request {
        stage: String,
    }
    let request: Request = serde_json::from_value(p.clone()).map_err(|e| bad("view.render_stage", e.to_string()))?;
    if !matches!(request.stage.as_str(), "look" | "light" | "frame" | "output") {
        return Err(bad("stage", "expected look, light, frame or output"));
    }
    Ok(json!({"stage":request.stage}))
}

const RENDER_DOCK_CONTRACT: crate::schema::TypedContract<crate::schema::view_navigation::RenderDock> = crate::schema::TypedContract::new();

fn render_dock(_s: &mut Session, p: &Value) -> Result<Value> {
    let request: crate::schema::view_navigation::RenderDock =
        serde_json::from_value(p.clone()).map_err(|e| bad("view.render_dock", e.to_string()))?;
    serde_json::to_value(request).map_err(|e| bad("view.render_dock", e.to_string()))
}

fn render_inspector(_s: &mut Session, p: &Value) -> Result<Value> {
    let request: RenderPanelVisibilityParams = serde_json::from_value(p.clone()).map_err(|e| bad("view.render_inspector", e.to_string()))?;
    typed_reply("view.render_inspector", RenderPanelVisibilityResult { visible: request.visible, param_warnings: Vec::new() })
}

fn shots_strip(_s: &mut Session, p: &Value) -> Result<Value> {
    let request: RenderPanelVisibilityParams = serde_json::from_value(p.clone()).map_err(|e| bad("view.shots_strip", e.to_string()))?;
    typed_reply("view.shots_strip", RenderPanelVisibilityResult { visible: request.visible, param_warnings: Vec::new() })
}

fn layout(_s: &mut Session, p: &Value) -> Result<Value> {
    let mode = p
        .get("mode")
        .and_then(Value::as_str)
        .filter(|mode| matches!(*mode, "floating" | "compact"))
        .ok_or_else(|| bad("view.layout", "mode must be floating or compact"))?;
    let mode = if mode == "compact" { LayoutMode::Compact } else { LayoutMode::Floating };
    typed_reply("view.layout", LayoutResult { mode, param_warnings: Vec::new() })
}

/// A command's typed reply as the JSON it sends.
fn typed_reply(cmd: &str, reply: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

fn history_layout(_s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "view.history_layout";
    let mut result = HistoryLayoutResult { width: None, dock: None, collapsed: None, param_warnings: Vec::new() };
    if let Some(value) = p.get("width") {
        let width = value
            .as_f64()
            .filter(|v| v.is_finite() && (1.0..=1_000_000.0).contains(v))
            .ok_or_else(|| bad(cmd, "width must be finite and within 1..1000000"))?;
        result.width = Some(width);
    }
    if let Some(value) = p.get("dock") {
        let dock = match value.as_str() {
            Some("bottom") => HistoryDock::Bottom,
            Some("left") => HistoryDock::Left,
            Some("under_browser") => HistoryDock::UnderBrowser,
            Some("browser") => HistoryDock::Browser,
            _ => return Err(bad(cmd, "dock must be bottom, left, under_browser or browser")),
        };
        result.dock = Some(dock);
    }
    if let Some(value) = p.get("collapsed") {
        result.collapsed = Some(value.as_bool().ok_or_else(|| bad(cmd, "collapsed must be a boolean"))?);
    }
    typed_reply(cmd, result)
}

fn navigate(_s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "view.navigate";
    let mut cam: Camera =
        serde_json::from_value(p.get("camera").cloned().ok_or_else(|| bad(cmd, "camera is required"))?).map_err(|_| bad(cmd, "invalid camera"))?;
    if !cam.is_valid()
        || !cam.fov.is_finite()
        || !(0.0..std::f64::consts::PI).contains(&cam.fov)
        || cam.yaw.abs() > 1e6
        || cam.roll.abs() > 1e6
        || cam.pitch.abs() > std::f64::consts::FRAC_PI_2
    {
        return Err(bad(cmd, "invalid camera"));
    }
    // A turn may ask the window to frame the whole model from the new direction, as `home` does
    // (the navigators' Fit preference, #10091).
    let framed = match p.get("fit") {
        None => false,
        Some(value) => value.as_bool().ok_or_else(|| bad(cmd, "fit must be a boolean"))?,
    };
    if p.get("motion").is_some() {
        if framed {
            return Err(bad(cmd, "fit does not apply to a motion"));
        }
        return continuous(cam, p);
    }
    let mut fit = framed;
    let pivot = p.get("pivot").map(|_| req_vec3(cmd, p, "pivot")).transpose()?;
    let keep = pivot.map(|pt| (pt, cam.frame_coords(pt)));
    let mut is_turn = true;
    if let Some(value) = p.get("direction") {
        let dir = direction3(value)
            .filter(|v| v.is_finite() && v.len() <= 2.0)
            .and_then(|v| v.normalized())
            .ok_or_else(|| bad(cmd, "direction must be a finite nonzero vector of length at most 2"))?;
        // The view turns the shortest way, so how the screen is turned carries over; a view
        // along an axis squares up to a quarter turn (#21480). An upright view stays upright.
        let along_an_axis = [dir.x, dir.y, dir.z].iter().filter(|c| c.abs() > 1e-9).count() == 1;
        cam = cam.turned_to(cam.from_frame(dir), along_an_axis);
    } else {
        use std::f64::consts::FRAC_PI_2;
        let (r, u, b) = cam.basis();
        // Left, right, up and down turn the view a quarter turn (the navigator's arrows),
        // or `degrees` (the arrow keys' 15° steps, #1541).
        let (sin, cos) = match p.get("degrees") {
            None => (1.0, 0.0),
            Some(d) => d
                .as_f64()
                .filter(|d| d.is_finite() && *d > 0.0 && *d <= 180.0)
                .map(|d| if d == 90.0 { (1.0, 0.0) } else { d.to_radians().det_sin_cos() })
                .ok_or_else(|| bad(cmd, "degrees must be a number above 0 and at most 180"))?,
        };
        // The navigator's arrows (no `degrees`) turn about the screen's own axis and keep the roll, so
        // four clicks one way go all the way round, over the top too (#15633). The arrow keys'
        // steps stand the view upright about the world's up axis unless the camera is already rolled.
        let quarter = p.get("degrees").is_none();
        let step_rad = if quarter { FRAC_PI_2 } else { sin.det_atan2(cos) };
        let upright = {
            let roll = cam.roll.rem_euclid(std::f64::consts::TAU);
            roll < 1e-6 || std::f64::consts::TAU - roll < 1e-6
        };
        let turn = |toward: cad_values::Vec3, about: cad_values::Vec3| {
            if quarter || !upright {
                let mut to = cam;
                to.rotate_in_view(about * step_rad);
                to
            } else {
                cam.looking_from(b * cos + toward * sin)
            }
        };
        // A left or right step turns about the world's up axis alone: the yaw moves and the pitch
        // stays. Turning toward the camera's right instead also tilts a pitched view, because
        // that turn runs in a leaning plane (#12995). Left raises the yaw.
        let step = |sign: f64| {
            if quarter || !upright {
                None
            } else {
                let yaw = cam.yaw + sign * step_rad;
                Some(Camera { yaw: yaw.det_sin().det_atan2(yaw.det_cos()), roll: 0.0, ..cam })
            }
        };
        // Screen axes for `rotate_in_view`: a turn about up moves the view toward the right.
        let (x, y) = (cad_values::Vec3::X, cad_values::Vec3::Y);
        match p.get("action").and_then(Value::as_str) {
            Some("left") => cam = step(1.0).unwrap_or_else(|| turn(-r, -y)),
            Some("right") => cam = step(-1.0).unwrap_or_else(|| turn(r, y)),
            Some("up") => cam = turn(u, -x),
            Some("down") => cam = turn(-u, x),
            Some("clockwise") => cam.roll = (cam.roll + step_rad).rem_euclid(std::f64::consts::TAU),
            Some("counterclockwise") => cam.roll = (cam.roll - step_rad).rem_euclid(std::f64::consts::TAU),
            Some("turn_around") => cam.rotate_in_view(cad_values::Vec3::new(0.0, std::f64::consts::PI, 0.0)),
            // Up is up again: the roll goes, the direction stays (#29141). Roll 0 is upright in
            // the design's own frame when it has one, as the angles are.
            Some("level") => cam.roll = 0.0,
            Some("home") => {
                cam.set_view(StandardView::Iso);
                fit = true;
                is_turn = false;
            }
            Some("fit") => {
                fit = true;
                is_turn = false;
            }
            _ => return Err(bad(cmd, "unknown navigation action")),
        }
    }
    if is_turn && let Some((pt, coords)) = keep {
        cam.place(pt, coords);
    }
    typed_reply(cmd, NavigateResult { camera: cam, fit, continuous: None, param_warnings: Vec::new() })
}

/// Direct manipulation is stateless, bounded and independent of document evaluation.
fn continuous(mut cam: Camera, p: &Value) -> Result<Value> {
    let cmd = "view.navigate";
    let free_orbit = match p.get("free_orbit") {
        None => false,
        Some(value) => value.as_bool().ok_or_else(|| bad(cmd, "free_orbit must be a boolean"))?,
    };
    let viewport = || {
        let size = req_vec2(cmd, p, "viewport")?;
        if !(1.0..=1e6).contains(&size.x) || !(1.0..=1e6).contains(&size.y) {
            return Err(bad(cmd, "viewport dimensions must be in 1..1000000"));
        }
        Ok(size)
    };
    match p.get("motion").and_then(Value::as_str) {
        Some(motion @ ("pan" | "orbit")) => {
            let delta = req_vec2(cmd, p, "delta")?;
            if delta.x.abs() > 1e4 || delta.y.abs() > 1e4 {
                return Err(bad(cmd, "motion deltas must be within ±10000 pixels"));
            }
            let orbit = |cam: &mut Camera| {
                if free_orbit {
                    cam.rotate_in_view(cad_values::Vec3::new(-delta.y * 0.008, -delta.x * 0.008, 0.0));
                } else {
                    cam.orbit(delta.x, delta.y);
                }
            };
            if motion == "pan" {
                cam.pan(delta.x, delta.y, viewport()?.y);
            } else if p.get("pivot").is_some() {
                let pivot = req_vec3(cmd, p, "pivot")?;
                viewport()?;
                let coords = cam.frame_coords(pivot);
                orbit(&mut cam);
                cam.place(pivot, coords);
            } else {
                orbit(&mut cam);
            }
        }
        Some("zoom") => {
            let factor = num(p, "factor").filter(|f| (0.05..=20.0).contains(f)).ok_or_else(|| bad(cmd, "factor must be in 0.05..20"))?;
            let anchor = p.get("anchor").map(|_| req_vec3(cmd, p, "anchor")).transpose()?;
            cam.zoom_at(factor, anchor);
        }
        _ => return Err(bad(cmd, "unknown navigation motion")),
    }
    if !cam.is_valid() {
        return Err(bad(cmd, "motion produced an invalid camera"));
    }
    typed_reply(cmd, NavigateResult { camera: cam, fit: false, continuous: Some(true), param_warnings: Vec::new() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;
    use cad_values::Vec3;
    use solidcraft_viewport::UpAxis;

    #[test]
    fn view_bar_commands_validate_json_without_editing_design_or_history() {
        let mut s = Session::default();
        let before = s.doc.to_json();
        for id in ["view.fit", "view.home"] {
            assert_eq!(s.execute(id, &json!({})).unwrap(), json!({}));
            assert_eq!(s.execute(id, &Value::Null).unwrap(), json!({}));
            assert!(s.execute(id, &json!({"unexpected": true})).is_err());
        }
        for tool in ["orbit", "pan", "zoom", "none"] {
            assert_eq!(s.execute("view.tool", &json!({"tool":tool})).unwrap(), json!({"tool":tool}));
        }
        for (index, style) in
            ["shaded_with_edges", "shaded", "wireframe", "shaded_with_hidden_edges", "shaded_with_sharp_edges", "shaded_with_faint_tangents"]
                .into_iter()
                .enumerate()
        {
            assert_eq!(s.execute("view.visual_style", &json!({"style":style})).unwrap(), json!({"style":style,"index":index}));
        }
        for (id, key) in [("view.tool", "tool"), ("view.visual_style", "style")] {
            assert!(s.execute(id, &json!({})).is_err());
            assert!(s.execute(id, &Value::Null).is_err());
            for value in [json!("unknown"), json!(""), json!(0), json!(true), Value::Null, json!([]), json!({})] {
                assert!(s.execute(id, &json!({key:value})).is_err(), "{id}: {value}");
            }
        }
        for (id, key) in [
            ("view.tool.zoom", "on"),
            ("view.pan_mode", "on"),
            ("view.orbit_mode", "on"),
            ("view.zoom_mode", "on"),
            ("view.spin", "on"),
            ("view.wireframe", "on"),
            ("view.grid", "on"),
            ("view.quick_measure", "on"),
            ("view.ground_shadow", "on"),
            ("view.navigation_bar", "visible"),
            ("view.parts_library", "visible"),
            ("view.review", "visible"),
        ] {
            assert_eq!(s.execute(id, &json!({})).unwrap(), json!({}));
            assert_eq!(s.execute(id, &Value::Null).unwrap(), json!({}));
            for on in [false, true] {
                assert_eq!(s.execute(id, &json!({key:on})).unwrap(), json!({key:on}));
            }
            for value in [Value::Null, json!(0), json!("true"), json!([]), json!({})] {
                assert!(s.execute(id, &json!({key:value})).is_err(), "{id}: {value}");
            }
        }
        for id in [
            "view.fit",
            "view.home",
            "view.tool",
            "view.tool.zoom",
            "view.pan_mode",
            "view.orbit_mode",
            "view.zoom_mode",
            "view.spin",
            "view.visual_style",
            "view.wireframe",
            "view.grid",
            "view.quick_measure",
            "view.ground_shadow",
            "view.navigation_bar",
            "view.parts_library",
            "view.review",
        ] {
            for params in [json!(true), json!(1), json!("orbit"), json!([]), json!({"unexpected":true})] {
                assert!(s.execute(id, &params).is_err(), "{id}: {params}");
            }
        }
        assert_eq!(s.doc.to_json(), before);
        assert!(s.undo.is_empty());
        assert!(s.camera.is_none());
    }

    /// `view.toolbar_reset_all` takes no parameters, refuses any, and leaves the design and undo.
    #[test]
    fn toolbar_reset_all_takes_no_parameters_and_leaves_the_design() {
        let mut s = Session::default();
        let before = s.doc.to_json();
        assert_eq!(s.execute("view.toolbar_reset_all", &json!({})).unwrap(), json!({}));
        assert_eq!(s.execute("view.toolbar_reset_all", &Value::Null).unwrap(), json!({}));
        for params in [json!({"tab":"MODEL"}), json!({"all":true}), json!(true), json!([])] {
            assert!(s.execute("view.toolbar_reset_all", &params).is_err(), "{params}");
        }
        assert_eq!(s.doc.to_json(), before);
        assert!(s.undo.is_empty());
    }

    /// Fit, Home and the pan and zoom tools also frame and move a drawing's sheet, so they run with
    /// a drawing open; the other view commands act on the model and run there too, as every model
    /// command does. None makes an undo step or changes the design.
    #[test]
    fn sheet_navigation_runs_with_a_drawing_open() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        s.execute("drawing.create", &json!({})).unwrap();
        let (before, undo) = (s.doc.to_json(), s.undo.len());
        for (id, params) in
            [("view.fit", json!({})), ("view.home", json!({})), ("view.tool", json!({"tool": "pan"})), ("view.tool", json!({"tool": "none"}))]
        {
            assert!(s.execute(id, &params).is_ok(), "{id}");
        }
        s.execute("view.visual_style", &json!({"style": "shaded"})).unwrap();
        let normal = s.execute("view.normal_to", &json!({})).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(!normal.contains("a drawing is open"), "{normal}");
        assert_eq!((s.doc.to_json(), s.undo.len()), (before, undo));
    }

    #[test]
    fn ribbon_tabs_only_echoes_the_request_without_editing_the_design() {
        let mut s = Session::default();
        let before = s.doc.to_json();
        assert_eq!(s.execute("view.ribbon_tabs_only", &json!({})).unwrap(), json!({}));
        for on in [false, true] {
            assert_eq!(s.execute("view.ribbon_tabs_only", &json!({"on":on})).unwrap(), json!({"on":on}));
        }
        for params in [json!({"on":0}), json!({"on":"true"}), json!({"on":[]}), json!({"unexpected":true}), json!(true), json!([])] {
            assert!(s.execute("view.ribbon_tabs_only", &params).is_err(), "{params}");
        }
        assert_eq!(s.doc.to_json(), before);
        assert!(s.undo.is_empty());
    }

    #[test]
    fn browser_tree_echoes_the_request_without_editing_the_design() {
        let mut s = Session::default();
        let before = s.doc.to_json();
        assert_eq!(s.execute("view.browser", &json!({})).unwrap(), json!({}));
        assert_eq!(s.execute("view.browser", &Value::Null).unwrap(), json!({}));
        for visible in [false, true] {
            assert_eq!(s.execute("view.browser", &json!({"visible":visible})).unwrap(), json!({"visible":visible}));
        }
        for params in [
            json!({"visible":0}),
            json!({"visible":"true"}),
            json!({"visible":null}),
            json!({"visible":[]}),
            json!({"unexpected":true}),
            json!(true),
            json!([]),
        ] {
            assert!(s.execute("view.browser", &params).is_err(), "{params}");
        }
        assert_eq!(s.doc.to_json(), before);
        assert!(s.undo.is_empty());
    }

    #[test]
    fn timeline_panel_echoes_the_request_without_editing_the_design() {
        let mut s = Session::default();
        let before = s.doc.to_json();
        assert_eq!(s.execute("view.timeline", &json!({})).unwrap(), json!({}));
        assert_eq!(s.execute("view.timeline", &Value::Null).unwrap(), json!({}));
        for visible in [false, true] {
            assert_eq!(s.execute("view.timeline", &json!({"visible": visible})).unwrap(), json!({"visible": visible}));
        }
        for params in [
            json!({"visible": 0}),
            json!({"visible": "true"}),
            json!({"visible": null}),
            json!({"visible": []}),
            json!({"unexpected": true}),
            json!(true),
            json!([]),
        ] {
            assert!(s.execute("view.timeline", &params).is_err(), "{params}");
        }
        assert_eq!(s.doc.to_json(), before);
        assert!(s.undo.is_empty());
    }

    #[test]
    fn look_at_planes_uses_the_first_supported_selection_and_flips_on_repeat() {
        let original = Camera { yaw: 0.3, pitch: 0.4, roll: 0.7, fov: 0.6, distance: 123.0, ..Default::default() };
        let mut s = Session {
            selection: vec![
                Sel::Plane { name: "missing".into(), feature: None },
                Sel::Plane { name: "XY".into(), feature: None },
                Sel::Plane { name: "YZ".into(), feature: None },
            ],
            camera: Some(original),
            ..Default::default()
        };
        for normal in [Vec3::Z, -Vec3::Z, Vec3::Z] {
            let result = s.execute("view.normal_to", &json!({})).unwrap();
            let to: Camera = serde_json::from_value(result["camera"].clone()).unwrap();
            assert!(to.back().dist(normal) < 2e-6);
            assert_eq!((to.target, to.distance, to.fov), (Vec3::ZERO, original.distance, original.fov));
        }
        assert!(s.undo.is_empty());
    }

    #[test]
    fn normal_to_selection_faces_each_planar_surface_without_editing_the_design() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":40,"width":30,"height":20})).unwrap();
        let state = s.world_state().unwrap();
        let body = state.bodies.first().unwrap();
        let faces = body.body.faces(0.01).unwrap();
        let document = s.doc.to_json();
        let undo = s.undo.len();
        for up in [UpAxis::Z, UpAxis::Y] {
            for fov in [0.0, 0.6] {
                let cam = Camera { up, fov, roll: 1.2, distance: 123.0, ..Default::default() };
                for face in &faces {
                    s.selection = vec![Sel::Face { body: body.name.clone(), index: face.index, point: face.centroid }];
                    let selected = s.selection.clone();
                    let result = s.execute("view.normal_to", &json!({"camera":cam})).unwrap();
                    let to: Camera = serde_json::from_value(result["camera"].clone()).unwrap();
                    assert!(to.back().dist(face.plane_normal.unwrap()) < 2e-6);
                    assert_eq!(to.target, face.centroid);
                    assert_eq!((to.distance, to.fov, to.up, to.roll), (cam.distance, cam.fov, cam.up, 0.0));
                    assert_eq!(s.camera, Some(to));
                    assert_eq!(s.selection, selected);
                }
            }
        }
        assert_eq!(s.doc.to_json(), document);
        assert_eq!(s.undo.len(), undo);
    }

    /// A mark 5 mm along `along` from the target is straight above the target on the screen.
    fn points_up(cam: &Camera, along: Vec3) {
        let (x, y, _) = cam.to_screen(cam.target + along * 5.0, 800.0, 600.0, 100.0).unwrap();
        let (x0, y0, _) = cam.to_screen(cam.target, 800.0, 600.0, 100.0).unwrap();
        assert!((x - x0).abs() < 1e-5 && y < y0 - 1.0, "{along:?} is at {x}, {y}, the target at {x0}, {y0}: {cam:?}");
    }

    /// #38905: the block and the picks of the issue. The second face's outward normal points up
    /// on the screen, from both sides, in either order, in parallel and in perspective.
    #[test]
    fn a_second_face_sets_the_top_of_normal_to_selection() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"corner":[15,0,0],"length":10,"width":10,"height":10,"body_name":"Block"})).unwrap();
        let pick = |p: [f64; 3]| json!({"type":"face","body":"Block","point":p});
        let (top, right) = ([20., 5., 10.], [25., 5., 5.]);
        let (document, undo) = (s.doc.to_json(), s.undo.len());
        for fov in [0.0, 0.6] {
            for up_axis in [UpAxis::Z, UpAxis::Y] {
                for (first, second, faces, up) in [(top, right, Vec3::Z, Vec3::X), (right, top, Vec3::X, Vec3::Z)] {
                    s.execute("select.set", &json!({"items":[pick(first), pick(second)]})).unwrap();
                    let selected = s.selection.clone();
                    let cam = Camera { yaw: 0.3, pitch: 0.4, roll: 0.7, fov, distance: 123.0, up: up_axis, ..Default::default() };
                    s.camera = Some(cam);
                    for side in [faces, -faces, faces] {
                        s.execute("view.normal_to", &json!({})).unwrap();
                        let to = s.camera.unwrap();
                        assert!(to.back().dist(side) < 2e-6);
                        assert!(to.target.dist(Vec3::from(first)) < 1e-8, "aims at the first pick");
                        assert_eq!((to.distance, to.fov, to.up), (cam.distance, cam.fov, cam.up));
                        points_up(&to, up);
                    }
                    assert_eq!(s.selection, selected);
                }
            }
        }
        assert_eq!((s.doc.to_json(), s.undo.len()), (document, undo));
    }

    /// #38905: a sloping second face in a component turned 90 degrees about Z. Its normal's part in
    /// the screen runs along world -X. A second face parallel to the first changes nothing, and a
    /// third pick never sets the top in its place.
    #[test]
    fn a_sloping_second_face_of_a_turned_component_sets_the_top_and_a_parallel_one_does_not() {
        let mut s = Session::default();
        s.execute("component.create", &json!({"name":"Part","grounded":false})).unwrap();
        s.execute("sketch.create", &json!({"plane":"YZ","name":"Side"})).unwrap();
        s.execute("sketch.line", &json!({"points":[[0,0],[20,0],[20,5],[0,20],[-20,20],[-20,0],[0,0]]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.extrude", &json!({"sketch":"Side","distance":10})).unwrap();
        s.execute("occurrence.move", &json!({"occurrence":"Part:1","axis":[0,0,1],"angle":"90 deg"})).unwrap();
        let (body, flats) = {
            let state = s.world_state().unwrap();
            let body = state.bodies.first().unwrap();
            let flats: Vec<(usize, Vec3, Vec3)> =
                body.body.faces(0.01).unwrap().iter().map(|f| (f.index, f.centroid, f.plane_normal.unwrap())).collect();
            (body.name.clone(), flats)
        };
        let face = |normal: Vec3| {
            let (index, point, _) = *flats.iter().find(|(.., n)| n.dist(normal) < 1e-9).unwrap_or_else(|| panic!("{normal:?} in {flats:?}"));
            Sel::Face { body: body.clone(), index, point }
        };
        let (top, bottom, slope) = (face(Vec3::Z), face(-Vec3::Z), face(Vec3::new(-0.6, 0.0, 0.8)));
        let start = Camera { yaw: 2.0, pitch: 0.4, roll: 0.7, distance: 123.0, ..Default::default() };
        let mut look = |selection: Vec<Sel>| {
            s.selection = selection;
            s.camera = Some(start);
            [(); 2].map(|()| {
                s.execute("view.normal_to", &json!({})).unwrap();
                s.camera.unwrap()
            })
        };
        for (view, side) in look(vec![top.clone(), slope.clone()]).iter().zip([Vec3::Z, -Vec3::Z]) {
            assert!(view.back().dist(side) < 2e-6);
            points_up(view, -Vec3::X);
        }
        let alone = look(vec![top.clone()]);
        assert_eq!(look(vec![top.clone(), bottom.clone()]), alone);
        assert_eq!(look(vec![top, bottom, slope]), alone);
    }

    /// #38905: a straight edge picked second runs up the screen, whichever way it is stored, with
    /// the end up that is nearer the top already. Adding the second pick to a view that faces the
    /// first turns the picture; only the next call flips the side.
    #[test]
    fn a_second_edge_runs_up_the_screen_and_the_first_call_after_adding_it_keeps_the_side() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":40,"width":30,"height":20})).unwrap();
        let (body, top) = {
            let state = s.world_state().unwrap();
            let body = state.bodies.first().unwrap();
            let top = body.body.faces(0.01).unwrap().into_iter().find(|f| f.plane_normal.is_some_and(|n| n.dist(Vec3::Z) < 1e-9)).unwrap();
            (body.name.clone(), top)
        };
        let edges: Vec<(usize, Vec3)> = {
            let state = s.world_state().unwrap();
            let shape = &state.body(&body).unwrap().body;
            (0..12).filter_map(|i| solidcraft_kernel::datum::edge_line(shape, i).ok().map(|(_, along)| (i, along))).collect()
        };
        let face = Sel::Face { body: body.clone(), index: top.index, point: top.centroid };
        let (mut across, mut along_the_view) = (0, 0);
        for (index, along) in edges {
            // Seen from above with Y up the screen, then with X.
            for yaw in [0.3, 1.4] {
                s.selection = vec![face.clone()];
                s.camera = Some(Camera { yaw, pitch: 0.9, distance: 123.0, ..Default::default() });
                s.execute("view.normal_to", &json!({})).unwrap();
                let single = s.camera.unwrap();
                assert!(single.back().dist(Vec3::Z) < 2e-6);
                s.selection.push(Sel::Edge { body: body.clone(), index, point: top.centroid });
                s.execute("view.normal_to", &json!({})).unwrap();
                let first = s.camera.unwrap();
                if along.z.abs() > 0.5 {
                    assert!(first.back().dist(-Vec3::Z) < 2e-6, "an edge along the view sets no top, so the side flips");
                    along_the_view += 1;
                    continue;
                }
                let up = if first.basis().1.dot(along) < 0.0 { -along } else { along };
                assert!(first.basis().1.dot(single.basis().1) > -1e-6, "the nearer end is up");
                points_up(&first, up);
                // The top already was there: the side flips at once. Else the picture turns first.
                let kept = single.basis().1.dot(up) > 0.999;
                assert!(first.back().dist(if kept { -Vec3::Z } else { Vec3::Z }) < 2e-6, "{along:?}");
                s.execute("view.normal_to", &json!({})).unwrap();
                let second = s.camera.unwrap();
                assert!(second.back().dist(-first.back()) < 2e-6);
                points_up(&second, up);
                across += 1;
            }
        }
        assert_eq!((across, along_the_view), (16, 8));
    }

    #[test]
    fn standard_view_commands_turn_the_camera_and_keep_the_rest() {
        let cam = Camera { yaw: 0.3, pitch: 0.4, fov: 0.6, distance: 123.0, ..Default::default() };
        let mut s = Session { camera: Some(cam), ..Default::default() };
        for (id, key, view) in [
            ("view.front", "Ctrl+1", StandardView::Front),
            ("view.back", "Ctrl+2", StandardView::Back),
            ("view.left", "Ctrl+3", StandardView::Left),
            ("view.right", "Ctrl+4", StandardView::Right),
            ("view.top", "Ctrl+5", StandardView::Top),
            ("view.bottom", "Ctrl+6", StandardView::Bottom),
            ("view.isometric", "Ctrl+7", StandardView::Iso),
        ] {
            assert_eq!(crate::find_command(id).and_then(|c| c.shortcut), Some(key), "{id}");
            let result = s.execute(id, &json!({"camera": cam})).unwrap();
            let to: Camera = serde_json::from_value(result["camera"].clone()).unwrap();
            let mut want = cam;
            want.set_view(view);
            assert!(to.back().dist(want.back()) < 1e-9, "{id}");
            assert_eq!((to.target, to.distance, to.fov), (cam.target, cam.distance, cam.fov), "{id}");
            assert_eq!(s.camera, Some(to));
        }
        assert!(s.undo.is_empty());
        assert!(s.execute("view.top", &json!({"camera": Camera { distance: -1.0, ..Default::default() }})).is_err());
    }

    fn check_edge_view(s: &mut Session, pick: [f64; 3], target: Vec3, axis: Vec3) {
        let name = s.world_state().unwrap().bodies[0].name.clone();
        s.execute("select.set", &json!({"items":[{"type":"edge","body":name,"point":pick}]})).unwrap();
        let selection = s.selection.clone();
        let cam = Camera { distance: 123.0, fov: 0.6, yaw: 0.3, pitch: 0.4, ..Default::default() };
        s.execute("view.normal_to", &json!({"camera":cam})).unwrap();
        let first = s.camera.unwrap();
        // Each pole view stops one microradian short of vertical. Compare each
        // direction to the exact axis rather than adding the two camera offsets.
        let side = if first.back().dot(axis) > 0.0 { axis } else { -axis };
        assert!(first.back().dist(side) < 2e-6);
        s.execute("view.normal_to", &json!({})).unwrap();
        let other = s.camera.unwrap();
        assert!(other.back().dist(-side) < 2e-6);
        for view in [first, other] {
            assert!(view.target.dist(target) < 1e-8, "{view:?}");
            assert_eq!((view.distance, view.fov, view.up), (cam.distance, cam.fov, cam.up));
        }
        assert_eq!(s.selection, selection);
    }

    #[test]
    fn normal_to_selection_looks_along_lines_and_centres_arcs_and_placed_rims() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":40,"width":30,"height":20})).unwrap();
        check_edge_view(&mut s, [7., 0., 20.], Vec3::new(7., 0., 20.), Vec3::X);
        s.selection.clear();
        s.execute("solid.fillet", &json!({"edges":[[40,30,10]],"radius":5})).unwrap();
        // A 3-4-5 offset from the centre of the top quarter circle.
        check_edge_view(&mut s, [38., 29., 20.], Vec3::new(35., 25., 20.), Vec3::Z);

        let mut s = Session::default();
        s.execute("component.create", &json!({"name":"Part","grounded":false})).unwrap();
        s.execute("solid.cylinder", &json!({"radius":5,"height":10})).unwrap();
        s.execute("occurrence.move", &json!({"occurrence":"Part:1","axis":[1,0,0],"angle":"90 deg","translate":[50,20,10]})).unwrap();
        // The rim at local z=10 now lies at world y=10.
        check_edge_view(&mut s, [53., 10., 14.], Vec3::new(50., 10., 10.), Vec3::Y);
    }

    #[test]
    fn normal_to_selection_uses_a_planar_elliptical_edge_at_the_pick() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane":"XY","name":"Oval"})).unwrap();
        s.execute("sketch.ellipse", &json!({"center":[30,20],"major":[45,20],"minor_radius":8})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.extrude", &json!({"sketch":"Oval","distance":10,"operation":"new"})).unwrap();
        check_edge_view(&mut s, [39., 26.4, 10.], Vec3::new(39., 26.4, 10.), Vec3::Z);
    }

    #[test]
    fn normal_to_selection_uses_the_placed_plane_of_an_open_curve_only_after_finishing() {
        let mut s = Session::default();
        s.execute("component.create", &json!({"name":"Part","grounded":false})).unwrap();
        s.execute("sketch.create", &json!({"plane":"XY"})).unwrap();
        let sketch = s.active_sketch.unwrap();
        let line = s.execute("sketch.line", &json!({"points":[[2,3],[12,3]]})).unwrap();
        let id = line["curves"][0].as_str().unwrap().to_owned();
        let curve = Sel::SketchCurve { sketch: Some(sketch), id: id.clone() };
        s.selection = vec![curve.clone()];
        assert!(s.execute("view.normal_to", &json!({})).is_err());
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("occurrence.move", &json!({"occurrence":"Part:1","axis":[1,0,0],"angle":"90 deg","translate":[50,20,10]})).unwrap();
        for selected in [curve, Sel::ExternalSketchCurve { sketch, id }] {
            s.selection = vec![selected];
            s.execute("view.normal_to", &json!({})).unwrap();
            let cam = s.camera.unwrap();
            assert!(cam.back().dot(Vec3::Y).abs() > 0.999999);
            assert!(cam.target.dist(Vec3::new(57., 20., 13.)) < 1e-8);
        }
    }

    #[test]
    fn normal_to_selection_aims_at_the_start_of_a_bowed_conic() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane":"XY"})).unwrap();
        let sketch = s.active_sketch.unwrap();
        let conic = s.execute("sketch.conic", &json!({"start":[0,50],"end":[20,50],"apex":[10,70],"rho":0.5})).unwrap();
        let id = conic["curves"][0].as_str().unwrap().to_owned();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.selection = vec![Sel::ExternalSketchCurve { sketch, id }];
        s.execute("view.normal_to", &json!({})).unwrap();
        assert!(s.camera.unwrap().target.dist(Vec3::new(0., 50., 0.)) < 1e-8);
    }

    /// The closed cubic over these control points touches none of them. Its first piece starts at
    /// (P1 + 4 P2 + P3) / 6 = ((0 + 480 + 120) / 6, (0 + 0 + 120) / 6).
    #[test]
    fn normal_to_selection_aims_at_a_point_on_a_closed_control_spline() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane":"XY"})).unwrap();
        let sketch = s.active_sketch.unwrap();
        let points = [[0, 0], [120, 0], [120, 120], [0, 120]];
        s.execute("sketch.spline.control_point", &json!({"points":points,"degree":3,"periodic":true})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let id = s.world_state().unwrap().sketch(sketch).unwrap().sketch.curves[0].id.clone();
        s.selection = vec![Sel::ExternalSketchCurve { sketch, id }];
        s.execute("view.normal_to", &json!({})).unwrap();
        let target = s.camera.unwrap().target;
        assert!(target.dist(Vec3::new(100., 20., 0.)) < 1e-8, "{target:?}");
    }

    #[test]
    fn normal_to_selection_rejects_spatial_wires_and_stale_or_invalid_picks() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name":"Block","length":10,"width":10,"height":10})).unwrap();
        s.execute("sketch.create", &json!({"plane":"XY"})).unwrap();
        let sketch = s.active_sketch.unwrap();
        s.execute("sketch.options", &json!({"sketch_3d":true})).unwrap();
        let wire = s.execute("sketch.line3d", &json!({"points":[[0,0,0],[24,5,12]]})).unwrap();
        let id = wire["created"]["wires"][0].as_str().unwrap().to_owned();
        s.execute("sketch.finish", &json!({})).unwrap();
        let before = s.camera;
        for bad in [
            Sel::ExternalSketchCurve { sketch, id },
            Sel::ExternalSketchCurve { sketch, id: "gone".into() },
            Sel::SketchCurve { sketch: None, id: "unknown".into() },
            Sel::Edge { body: "missing".into(), index: 0, point: Vec3::ZERO },
            Sel::Edge { body: "Block".into(), index: usize::MAX, point: Vec3::ZERO },
            Sel::Edge { body: "Block".into(), index: 0, point: Vec3::new(f64::NAN, 0., 0.) },
        ] {
            s.selection = vec![bad];
            assert!(s.execute("view.normal_to", &json!({})).is_err());
            assert_eq!(s.camera, before);
        }
    }

    fn check_surface(s: &mut Session, point: [f64; 3], expected: Vec3) -> usize {
        let body = s.world_state().unwrap().bodies[0].name.clone();
        s.execute("select.set", &json!({"items":[{"type":"face","body":body,"point":point}]})).unwrap();
        let cam = Camera { distance: 123., fov: 0.6, ..Default::default() };
        s.execute("view.front", &json!({"camera":cam})).unwrap();
        let (selection, history) = (s.selection.clone(), s.undo.len());
        for direction in [expected, -expected] {
            s.execute("view.normal_to", &json!({})).unwrap();
            let view = s.camera.unwrap();
            assert!(view.back().dist(direction) < 2e-6);
            assert!(view.target.dist(Vec3::from(point)) < 1e-8);
            assert_eq!((view.distance, view.fov), (cam.distance, cam.fov));
            assert_eq!(s.selection, selection);
            assert_eq!(s.undo.len(), history);
        }
        let Sel::Face { index, .. } = &selection[0] else { panic!() };
        *index
    }

    fn refused_face(s: &mut Session, item: Value) {
        s.execute("select.set", &json!({"items":[item]})).unwrap();
        let before = (s.camera, s.selection.clone(), s.undo.len());
        let err = s.execute("view.normal_to", &json!({})).unwrap_err();
        assert!(err.to_string().contains("surface point"), "{err}");
        assert_eq!((s.camera, s.selection.clone(), s.undo.len()), before);
    }

    #[test]
    fn normal_to_selection_uses_the_same_bisector_across_a_cylindrical_fillet() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":40,"width":30,"height":20})).unwrap();
        s.execute("solid.fillet", &json!({"edges":[[40,30,10]],"radius":5})).unwrap();
        let body = s.world_state().unwrap().bodies[0].name.clone();
        let face = |point: [i32; 3]| json!({"type":"face","body":body,"point":point});
        s.execute("select.set", &json!({"items":[face([38,29,4])]})).unwrap();
        let Sel::Face { index, .. } = s.selection[0] else { panic!() };
        let d = std::f64::consts::FRAC_1_SQRT_2;
        for item in [face([38, 29, 4]), face([39, 28, 16]), json!({"type":"face","body":body,"index":index})] {
            s.execute("select.set", &json!({"items":[item]})).unwrap();
            s.execute("view.front", &json!({})).unwrap();
            let before = (s.selection.clone(), s.undo.len());
            for direction in [Vec3::new(d, d, 0.), Vec3::new(-d, -d, 0.)] {
                s.execute("view.normal_to", &json!({})).unwrap();
                let camera = s.camera.unwrap();
                assert!(camera.back().dist(direction) < 2e-6);
                assert!(camera.target.dist(Vec3::new(35. + 5. * d, 25. + 5. * d, 10.)) < 1e-5);
                assert_eq!((s.selection.clone(), s.undo.len()), before);
            }
        }
        // A bad explicit pick on the same patch must never fall back to the mean.
        refused_face(&mut s, json!({"type":"face","body":body,"index":index,"point":[35,25,10]}));
    }

    #[test]
    fn normal_to_section_overrides_a_wall_pick_without_replacing_it() {
        let mut s = Session::default();
        s.execute("solid.cylinder", &json!({"body_name":"Round","radius":5,"height":10})).unwrap();
        s.execute("inspect.section", &json!({"plane":"XY","at":6})).unwrap();
        s.execute("select.set", &json!({"items":[{"type":"face","body":"Round","point":[3,4,5]}]})).unwrap();
        s.execute("view.front", &json!({})).unwrap();
        let selection = s.selection.clone();
        let section = s.execute("view.normal_to", &json!({"section":1})).unwrap();
        assert_eq!(section["cuts"], true);
        assert!(s.camera.unwrap().target.dist(Vec3::new(0., 0., 6.)) < 1e-6);
        let wall = s.execute("view.normal_to", &json!({})).unwrap();
        assert!(wall.get("cuts").is_none());
        let camera = s.camera.unwrap();
        assert!(camera.back().dist(Vec3::new(0.6, 0.8, 0.)) < 2e-6);
        assert!(camera.target.dist(Vec3::new(3., 4., 5.)) < 1e-8);
        assert_eq!(s.selection, selection);
    }

    #[test]
    fn normal_to_selection_distinguishes_a_pick_from_a_face_spot() {
        let mut s = Session::default();
        s.execute("solid.cylinder", &json!({"body_name":"Round","radius":5,"height":10})).unwrap();
        let index = check_surface(&mut s, [3., 4., 5.], Vec3::new(0.6, 0.8, 0.));
        refused_face(&mut s, json!({"type":"face","body":"Round","index":index}));
        // An explicit hit may be exactly the representative point.
        let hit = s.selection[0].clone();
        s.execute("select.set", &json!({"items":[hit],"add":true})).unwrap();
        assert_eq!(s.selection.len(), 1);
        assert!(s.selection_input(&s.selection[0]).get("point").is_some());
        for point in [[0, 0, 5], [3, 4, 12]] {
            refused_face(&mut s, json!({"type":"face","body":"Round","index":index,"point":point}));
        }
        check_surface(&mut s, [0., 0., 10.], Vec3::Z);
    }

    #[test]
    fn normal_to_selection_keeps_a_whole_wall_through_rename_and_named_selection() {
        let mut s = Session::default();
        s.execute("solid.cylinder", &json!({"body_name":"Round","radius":5,"height":10})).unwrap();
        let index = check_surface(&mut s, [3., 4., 5.], Vec3::new(0.6, 0.8, 0.));
        s.execute("named_selection.save", &json!({"name":"Hit"})).unwrap();
        s.execute("select.set", &json!({"items":[{"type":"face","body":"Round","index":index}]})).unwrap();
        s.execute("body.rename", &json!({"body":"Round","name":"Shaft"})).unwrap();
        assert!(matches!(&s.selection[..], [Sel::Face { body, .. }] if body == "Shaft"));
        let before = s.camera;
        assert!(s.execute("view.normal_to", &json!({})).is_err());
        assert_eq!(s.camera, before);
        s.execute("named_selection.save", &json!({"name":"Wall"})).unwrap();
        s.execute("named_selection.apply", &json!({"selection":"Hit"})).unwrap();
        s.execute("view.normal_to", &json!({})).unwrap();
        let before = s.camera;
        s.execute("named_selection.apply", &json!({"selection":"Wall"})).unwrap();
        assert_eq!(s.selection.len(), 1);
        assert!(s.is_face_spot(&s.selection[0]));
        assert!(s.execute("view.normal_to", &json!({})).is_err());
        assert_eq!(s.camera, before);
    }

    #[test]
    fn normal_to_selection_uses_placed_and_inward_normals() {
        let mut s = Session::default();
        s.execute("component.create", &json!({"name":"Part","grounded":false})).unwrap();
        s.execute("solid.cylinder", &json!({"radius":5,"height":10})).unwrap();
        s.execute("occurrence.move", &json!({"occurrence":"Part:1","axis":[1,0,0],"angle":"90 deg","translate":[50,20,10]})).unwrap();
        check_surface(&mut s, [53., 15., 14.], Vec3::new(0.6, 0., 0.8));

        let mut s = Session::default();
        s.execute("solid.cylinder", &json!({"radius":10,"height":10})).unwrap();
        s.execute("solid.cylinder", &json!({"radius":5,"base":[0,0,-1],"height":12,"operation":"cut"})).unwrap();
        check_surface(&mut s, [3., 4., 5.], Vec3::new(-0.6, -0.8, 0.));
    }

    #[test]
    fn normal_to_selection_needs_a_regular_point_on_a_cone_or_sphere() {
        let mut s = Session::default();
        s.execute("solid.cone", &json!({"body_name":"Cone","radius":5,"top_radius":0,"height":10})).unwrap();
        let index = check_surface(&mut s, [1.5, 2., 5.], Vec3::new(0.6, 0.8, 0.5).normalized().unwrap());
        refused_face(&mut s, json!({"type":"face","body":"Cone","index":index,"point":[0,0,10]}));
        refused_face(&mut s, json!({"type":"face","body":"Cone","index":index}));
        let mut s = Session::default();
        s.execute("solid.sphere", &json!({"body_name":"Ball","radius":5})).unwrap();
        let index = check_surface(&mut s, [3., 4., 0.], Vec3::new(0.6, 0.8, 0.));
        refused_face(&mut s, json!({"type":"face","body":"Ball","index":index}));
    }

    #[test]
    fn normal_to_selection_rejects_curved_missing_and_invalid_inputs() {
        let mut s = Session::default();
        s.execute("solid.cylinder", &json!({"diameter":20,"height":30})).unwrap();
        let state = s.world_state().unwrap();
        let body = state.bodies.first().unwrap();
        let faces = body.body.faces(0.1).unwrap();
        let flat = faces.iter().find(|f| f.plane_normal.is_some()).unwrap();
        let curved = faces.iter().find(|f| f.plane_normal.is_none()).unwrap();
        let selected = |index, point| Sel::Face { body: body.name.clone(), index, point };
        for selection in [vec![], vec![selected(curved.index, curved.centroid)], vec![selected(usize::MAX, Vec3::ZERO)]] {
            s.selection = selection;
            assert!(s.execute("view.normal_to", &json!({})).is_err());
            assert!(s.camera.is_none());
        }
        s.selection = vec![selected(flat.index, flat.centroid)];
        for camera in [
            json!({}),
            json!({"distance":0}),
            json!(Camera { distance: -1.0, ..Default::default() }),
            json!(Camera { fov: 4.0, ..Default::default() }),
        ] {
            assert!(s.execute("view.normal_to", &json!({"camera":camera})).is_err());
            assert!(s.camera.is_none());
        }
        // Programmatic callers can use the current session view without supplying a camera.
        assert!(s.execute("view.normal_to", &json!({})).is_ok());
    }

    #[test]
    fn normal_to_selection_uses_the_world_normal_of_a_moved_component() {
        let mut s = Session::default();
        s.execute("component.create", &json!({"name":"Part","grounded":false})).unwrap();
        s.execute("solid.box", &json!({"length":40,"width":30,"height":20})).unwrap();
        s.execute("occurrence.move", &json!({"occurrence":"Part:1","translate":[50,20,10],"axis":[1,2,3],"angle":"37 deg"})).unwrap();
        let state = s.world_state().unwrap();
        let body = state.bodies.first().unwrap();
        let faces = body.body.faces(0.01).unwrap();
        let cam = Camera { roll: 1.4, ..Default::default() };
        for face in faces {
            s.selection = vec![Sel::Face { body: body.name.clone(), index: face.index, point: face.centroid }];
            let result = s.execute("view.normal_to", &json!({"camera":cam})).unwrap();
            let to: Camera = serde_json::from_value(result["camera"].clone()).unwrap();
            assert!(to.back().dist(face.plane_normal.unwrap()) < 2e-6);
            assert!(to.target.dist(face.centroid) < 1e-9);
        }
    }

    /// A finished sketch over a face: a click there picks its profile, not the face (#33732).
    #[test]
    fn normal_to_selection_faces_the_plane_of_a_selected_sketch_profile() {
        let mut s = Session::default();
        s.execute("component.create", &json!({"name":"Part","grounded":false})).unwrap();
        s.execute("solid.box", &json!({"length":40,"width":30,"height":20})).unwrap();
        s.execute("sketch.create", &json!({"plane":{"face":[20,15,20]}})).unwrap();
        let sketch = s.active_sketch.unwrap();
        s.execute("sketch.rectangle.two_point", &json!({"p0":[2,3],"p1":[12,9]})).unwrap();
        // The open sketch's own profile stays with Look At, which frames the whole sketch.
        s.selection = vec![Sel::Profile { sketch, index: 0 }];
        assert!(s.execute("view.normal_to", &json!({})).is_err());
        s.execute("sketch.finish", &json!({})).unwrap();
        let cam = Camera { roll: 1.4, distance: 123.0, ..Default::default() };
        let document = s.doc.to_json();
        let undo = s.undo.len();
        let look = |s: &mut Session, cam: Camera| -> Camera {
            s.selection = vec![Sel::Profile { sketch, index: 0 }];
            let result = s.execute("view.normal_to", &json!({"camera":cam})).unwrap();
            serde_json::from_value(result["camera"].clone()).unwrap()
        };
        let to = look(&mut s, cam);
        assert!(to.back().dist(Vec3::Z) < 2e-6, "{:?}", to.back());
        assert!((to.target.z - 20.0).abs() < 1e-9, "centred on the profile, on the face: {:?}", to.target);
        assert_eq!((to.distance, to.fov, to.up, to.roll), (cam.distance, cam.fov, cam.up, 0.0));
        let flipped = look(&mut s, to);
        assert!(flipped.back().dist(-Vec3::Z) < 2e-6, "asked again, the other side: {:?}", flipped.back());
        assert_eq!(s.doc.to_json(), document);
        assert_eq!(s.undo.len(), undo);

        // The part stands up (90 degrees about X) and moves: the sketch goes with it.
        s.execute("occurrence.move", &json!({"occurrence":"Part:1","translate":[50,0,0],"axis":[1,0,0],"angle":"90 deg"})).unwrap();
        let moved = look(&mut s, cam);
        let state = s.world_state().unwrap();
        let ss = state.sketch(sketch).unwrap();
        assert!(ss.plane.normal().dist(-Vec3::Y) < 1e-9, "{:?}", ss.plane.normal());
        assert!(moved.back().dist(-Vec3::Y) < 2e-6, "{:?}", moved.back());
        assert!(moved.target.dist(ss.plane.to_world(ss.profiles[0].centroid)) < 1e-9, "{:?}", moved.target);

        s.selection = vec![Sel::Profile { sketch, index: 99 }];
        assert!(s.execute("view.normal_to", &json!({})).is_err(), "a profile that is gone");
        s.selection = vec![Sel::Profile { sketch: u64::MAX, index: 0 }];
        assert!(s.execute("view.normal_to", &json!({})).is_err(), "a sketch that is gone");
    }

    /// #1541: left, right, up and down turn a quarter turn, or `degrees` (the arrow keys' 15°).
    #[test]
    fn turns_take_degrees_and_default_to_a_quarter_turn() {
        let mut s = Session::default();
        let cam = Camera { yaw: 0.0, pitch: 0.0, distance: 100.0, ..Default::default() };
        let mut turn = |action: &str, degrees: Option<Value>| -> Result<Camera> {
            let mut params = json!({"camera": cam, "action": action});
            if let Some(d) = degrees {
                params["degrees"] = d;
            }
            let result = s.execute("view.navigate", &params)?;
            Ok(serde_json::from_value(result["camera"].clone()).unwrap())
        };
        let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
        // A quarter turn as before, given or not.
        let quarter = turn("left", None).unwrap();
        assert_eq!(turn("left", Some(json!(90))).unwrap(), quarter);
        assert!(close((quarter.yaw - cam.yaw).abs(), std::f64::consts::FRAC_PI_2));
        // 15° each way, about the up axis or over the top.
        for (action, yaw, pitch) in [("left", -15.0, 0.0), ("right", 15.0, 0.0), ("up", 0.0, 15.0), ("down", 0.0, -15.0)] {
            let to = turn(action, Some(json!(15))).unwrap();
            assert!(close(to.yaw.abs(), f64::to_radians(yaw).abs()), "{action}: yaw {}", to.yaw);
            assert!(close(to.pitch, f64::to_radians(pitch)), "{action}: pitch {}", to.pitch);
            assert_eq!((to.target, to.distance), (cam.target, cam.distance));
        }
        // Left and right turn opposite ways.
        assert!(close(turn("left", Some(json!(15))).unwrap().yaw, -turn("right", Some(json!(15))).unwrap().yaw));
        for bad in [json!(0), json!(-15), json!(181), json!(f64::NAN.to_string()), json!("15"), json!(null)] {
            assert!(turn("left", Some(bad.clone())).is_err(), "{bad}");
        }
    }

    /// #12995: from a tilted view, a left or right arrow-key step changes only the yaw, by the
    /// step; up and down change only the pitch. Before, left and right also moved the pitch.
    #[test]
    fn arrow_key_steps_from_a_tilted_view_change_one_angle() {
        let mut s = Session::default();
        let step = f64::to_radians(15.0);
        let close = |a: f64, b: f64| {
            let d = a - b;
            d.det_sin().det_atan2(d.det_cos()).abs() < 1e-9
        };
        let (iso_yaw, iso_pitch) = StandardView::Iso.angles();
        for (yaw, pitch) in [(iso_yaw, iso_pitch), (0.3, 0.61), (-2.0, -0.9), (3.0, 1.2), (0.0, std::f64::consts::FRAC_PI_2)] {
            let cam = Camera { yaw, pitch, distance: 100.0, ..Default::default() };
            for (action, dyaw, dpitch) in [("left", step, 0.0), ("right", -step, 0.0), ("up", 0.0, step), ("down", 0.0, -step)] {
                // Up from a view this steep goes over the top; that turn is not what this test is about.
                if action == "up" && pitch + step > std::f64::consts::FRAC_PI_2 {
                    continue;
                }
                let result = s.execute("view.navigate", &json!({"camera": cam, "action": action, "degrees": 15})).unwrap();
                let to: Camera = serde_json::from_value(result["camera"].clone()).unwrap();
                assert!(close(to.yaw, yaw + dyaw), "{action} from ({yaw}, {pitch}): yaw {} wanted {}", to.yaw, yaw + dyaw);
                assert!((to.pitch - (pitch + dpitch)).abs() < 1e-6, "{action} from ({yaw}, {pitch}): pitch {} wanted {}", to.pitch, pitch + dpitch);
                assert_eq!((to.target, to.distance, to.roll), (cam.target, cam.distance, 0.0));
            }
        }
    }

    /// #10091: a turn asked to frame the model reports `fit`, as home does; a motion can't.
    #[test]
    fn a_turn_with_fit_asks_the_window_to_frame_the_model() {
        let mut s = Session::default();
        let before = s.doc.to_json();
        let cam = Camera { distance: 100.0, ..Default::default() };
        for params in
            [json!({"camera": cam, "direction": [0, 0, 1]}), json!({"camera": cam, "action": "right"}), json!({"camera": cam, "action": "clockwise"})]
        {
            let plain = s.execute("view.navigate", &params).unwrap();
            assert_eq!(plain["fit"], false, "{params}");
            let mut framed = params.clone();
            framed["fit"] = json!(true);
            let result = s.execute("view.navigate", &framed).unwrap();
            assert_eq!(result["fit"], true, "{params}");
            assert_eq!(result["camera"], plain["camera"], "fit asks for the framing, the turn is the same");
            framed["fit"] = json!(false);
            assert_eq!(s.execute("view.navigate", &framed).unwrap(), plain);
        }
        assert_eq!(s.execute("view.navigate", &json!({"camera": cam, "action": "home", "fit": false})).unwrap()["fit"], true, "home frames anyway");
        for value in [json!(1), json!("yes"), Value::Null, json!([true])] {
            assert!(s.execute("view.navigate", &json!({"camera": cam, "action": "right", "fit": value})).is_err(), "{value}");
        }
        assert!(s.execute("view.navigate", &json!({"camera": cam, "motion": "zoom", "factor": 2.0, "fit": true})).is_err());
        assert!(s.execute("view.navigate", &json!({"camera": cam, "motion": "zoom", "factor": 2.0, "fit": false})).is_ok());
        assert_eq!(s.doc.to_json(), before);
    }

    #[test]
    fn continuous_navigation_moves_the_camera_without_editing_the_design() {
        let mut s = Session::default();
        let before = s.doc.to_json();
        let cam = Camera { distance: 100.0, ..Default::default() };
        for (motion, extra) in
            [("pan", json!({"delta":[30,20],"viewport":[800,600]})), ("orbit", json!({"delta":[30,20]})), ("zoom", json!({"factor":0.5}))]
        {
            let mut params = extra;
            params["camera"] = json!(cam);
            params["motion"] = json!(motion);
            let result = s.execute("view.navigate", &params).unwrap();
            let to: Camera = serde_json::from_value(result["camera"].clone()).unwrap();
            assert_eq!(result["continuous"], true);
            match motion {
                "pan" => {
                    assert_ne!(to.target, cam.target);
                    assert_eq!((to.yaw, to.pitch, to.distance), (cam.yaw, cam.pitch, cam.distance));
                }
                "orbit" => {
                    assert!((to.yaw - cam.yaw - 0.24).abs() < 1e-9);
                    assert!((to.pitch - cam.pitch - 0.16).abs() < 1e-9);
                    assert_eq!((to.target, to.distance), (cam.target, cam.distance));
                }
                _ => assert_eq!(to.distance, 50.0),
            }
        }
        assert_eq!(s.doc.to_json(), before);
        assert!(s.undo.is_empty());
    }

    #[test]
    fn continuous_free_orbit_is_opt_in_and_preserves_framing_and_document() {
        for up in [UpAxis::Z, UpAxis::Y] {
            let mut s = Session::default();
            let design = s.doc.to_json();
            let cam = Camera { pitch: 1.4, roll: 0.7, up, ..Default::default() };
            let mut p = json!({"camera":cam,"motion":"orbit","delta":[0,80]});
            let default = s.execute("view.navigate", &p).unwrap();
            p["free_orbit"] = json!(false);
            assert_eq!(s.execute("view.navigate", &p).unwrap(), default);
            let clamped: Camera = serde_json::from_value(default["camera"].clone()).unwrap();
            assert!(clamped.pitch > cam.pitch && clamped.pitch < std::f64::consts::FRAC_PI_2);
            p["free_orbit"] = json!(true);
            let result = s.execute("view.navigate", &p).unwrap();
            let free: Camera = serde_json::from_value(result["camera"].clone()).unwrap();
            assert!((free.back().dot(cam.back()) - 0.64_f64.det_cos()).abs() < 1e-8);
            assert_eq!((free.target, free.distance, free.fov), (cam.target, cam.distance, cam.fov));
            assert_eq!(s.doc.to_json(), design);
            assert!(s.undo.is_empty() && s.selection.is_empty());
        }
    }

    #[test]
    fn continuous_free_orbit_keeps_the_pivot_in_the_camera_frame() {
        for up in [UpAxis::Y, UpAxis::Z] {
            for fov in [0.0, 0.6] {
                let mut s = Session::default();
                let cam = Camera { target: Vec3::new(2.0, 3.0, 4.0), pitch: 1.4, roll: 0.7, fov, up, ..Default::default() };
                for pivot in [Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)] {
                    let result = s
                        .execute(
                            "view.navigate",
                            &json!({"camera":cam,"motion":"orbit","delta":[30,80],"free_orbit":true,"viewport":[800,600],"pivot":pivot}),
                        )
                        .unwrap();
                    let to: Camera = serde_json::from_value(result["camera"].clone()).unwrap();
                    assert!(to.frame_coords(pivot).dist(cam.frame_coords(pivot)) < 1e-8);
                    assert!(((to.eye() - pivot).len() - (cam.eye() - pivot).len()).abs() < 1e-8);
                    let (ax, ay, _) = cam.to_screen(pivot, 800.0, 600.0, 200.0).unwrap();
                    let (bx, by, _) = to.to_screen(pivot, 800.0, 600.0, 200.0).unwrap();
                    assert!((ax - bx).abs() < 1e-6 && (ay - by).abs() < 1e-6);
                    assert_eq!((to.distance, to.fov), (cam.distance, cam.fov));
                }
            }
        }
    }

    #[test]
    fn continuous_perspective_orbit_keeps_near_and_far_pivots_on_screen() {
        let mut s = Session::default();
        let cam = Camera { yaw: 0.0, pitch: 0.0, distance: 100.0, fov: 0.6, ..Default::default() };
        for pivot in [Vec3::new(15.0, -50.0, 0.0), Vec3::new(15.0, 50.0, 0.0)] {
            let result =
                s.execute("view.navigate", &json!({"camera":cam,"motion":"orbit","delta":[20,10],"viewport":[800,600],"pivot":pivot})).unwrap();
            let to: Camera = serde_json::from_value(result["camera"].clone()).unwrap();
            let (ax, ay, _) = cam.to_screen(pivot, 800.0, 600.0, 200.0).unwrap();
            let (bx, by, _) = to.to_screen(pivot, 800.0, 600.0, 200.0).unwrap();
            assert!((ax - bx).abs() < 1e-6 && (ay - by).abs() < 1e-6, "pivot {pivot:?} drifted from ({ax},{ay}) to ({bx},{by})");
        }
    }

    #[test]
    fn continuous_orbit_keeps_its_pivot_on_screen_and_rejects_hostile_motion() {
        let mut s = Session::default();
        let cam = Camera { distance: 100.0, ..Default::default() };
        let pivot = Vec3::new(12.0, 5.0, 0.0);
        let result = s.execute("view.navigate", &json!({"camera":cam,"motion":"orbit","delta":[20,10],"viewport":[800,600],"pivot":pivot})).unwrap();
        let to: Camera = serde_json::from_value(result["camera"].clone()).unwrap();
        let (ax, ay, _) = cam.to_screen(pivot, 800.0, 600.0, 1.0).unwrap();
        let (bx, by, _) = to.to_screen(pivot, 800.0, 600.0, 1.0).unwrap();
        assert!((ax - bx).abs() < 1e-6 && (ay - by).abs() < 1e-6);
        for extra in [
            json!({"motion":"pan","delta":[1,2],"viewport":[800,0]}),
            json!({"motion":"pan","delta":[1e100,2],"viewport":[800,600]}),
            json!({"motion":"orbit","delta":[1]}),
            json!({"motion":"orbit","delta":[1,2],"pivot":[0,0,0]}),
            json!({"motion":"orbit","delta":[1,2],"free_orbit":"true"}),
            json!({"motion":"orbit","delta":[1,2],"free_orbit":1}),
            json!({"motion":"orbit","delta":[1,2],"free_orbit":null}),
            json!({"motion":"zoom","factor":0}),
            json!({"motion":"zoom","factor":1e100}),
            json!({"motion":"zoom","factor":1,"anchor":[1e100,0,0]}),
            json!({"motion":"unknown"}),
        ] {
            let mut p = extra;
            p["camera"] = json!(cam);
            assert!(s.execute("view.navigate", &p).is_err(), "{p}");
        }
    }

    #[test]
    fn every_direction_preserves_framing_without_editing_the_design() {
        for up in [UpAxis::Z, UpAxis::Y] {
            let mut s = Session::default();
            let before = s.doc.to_json();
            let cam = Camera { up, target: Vec3::new(10.0, 20.0, 30.0), distance: 123.0, ..Default::default() };
            for x in [-1.0, 0.0, 1.0] {
                for y in [-1.0, 0.0, 1.0] {
                    for z in [-1.0, 0.0, 1.0] {
                        let Some(dir) = Vec3::new(x, y, z).normalized() else { continue };
                        let result = s.execute("view.navigate", &json!({"camera":cam,"direction":[x,y,z]})).unwrap();
                        let to: Camera = serde_json::from_value(result["camera"].clone()).unwrap();
                        assert!(to.back().dist(cam.from_frame(dir)) < 2e-6);
                        assert_eq!((to.target, to.distance, to.fov, to.up), (cam.target, cam.distance, cam.fov, cam.up));
                    }
                }
            }
            assert_eq!(s.doc.to_json(), before);
            assert!(s.undo.is_empty());
        }
    }

    /// #21480: a direction chosen on a navigator turns the view the shortest way, so how the
    /// screen is turned carries over. A direction along an axis squares up; from a rolled view a
    /// slanted one keeps the exact tilt. The issue's case: from Front rolled 90°, Top keeps world X where it was.
    #[test]
    fn a_chosen_direction_turns_the_view_the_shortest_way() {
        use std::f64::consts::{FRAC_PI_2, PI};
        let mut s = Session::default();
        let mut look = |cam: Camera, dir: [f64; 3]| -> Camera {
            let result = navigate(&mut s, &json!({"camera": cam, "direction": dir})).unwrap();
            serde_json::from_value(result["camera"].clone()).unwrap()
        };
        let rolled = Camera { yaw: 0.0, pitch: 0.0, roll: FRAC_PI_2, ..Default::default() };
        // Rolled on its side, world X runs up the screen, and still does after the turn.
        let (_, up, _) = rolled.basis();
        assert!(up.cross(Vec3::X).len() < 1e-9, "{up:?}");
        let (_, u, b) = look(rolled, [0.0, 0.0, 1.0]).basis();
        assert!(b.dist(Vec3::Z) < 1e-9 && u.dist(up) < 1e-9, "{u:?} {b:?}");
        for up in [UpAxis::Z, UpAxis::Y] {
            for (yaw, pitch) in [(0.0, 0.0), (-0.785, 0.615), (0.4, FRAC_PI_2), (2.0, -FRAC_PI_2)] {
                for roll in [0.0, FRAC_PI_2, PI, 0.3, -0.7] {
                    let cam = Camera { up, yaw, pitch, roll, ..Default::default() };
                    for dir in [[0.0, 0.0, 1.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [1.0, 1.0, 1.0], [0.0, 0.3, -0.9]] {
                        let along_an_axis = dir.iter().filter(|c| **c != 0.0).count() == 1;
                        let to = look(cam, dir);
                        let want = cam.turned_to(cam.from_frame(Vec3::new(dir[0], dir[1], dir[2])), along_an_axis);
                        assert_eq!(to, want, "{dir:?} from {cam:?}");
                    }
                }
            }
        }
    }

    /// #29141: Level turns a rolled view about its line of sight until up is up. It looks the
    /// same way at the same point from as far, and an upright view stays as it is.
    #[test]
    fn level_stands_a_rolled_view_upright_and_keeps_where_it_looks() {
        let mut s = Session::default();
        for (yaw, pitch, roll) in [(0.8, 0.6, 0.4), (-0.5, -0.3, 1.7), (2.0, 1.2, std::f64::consts::PI), (0.3, 0.2, 0.0)] {
            let cam = Camera { yaw, pitch, roll, target: Vec3::new(5.0, -3.0, 2.0), distance: 120.0, ..Camera::default() };
            let reply = s.execute("view.navigate", &json!({"camera": cam, "action": "level"})).unwrap();
            let to: Camera = serde_json::from_value(reply["camera"].clone()).unwrap();
            assert_eq!(to.roll, 0.0, "upright from {cam:?}");
            assert!((to.back() - cam.back()).len() < 1e-12, "same direction from {cam:?}");
            assert_eq!((to.target, to.distance, to.fov, to.yaw, to.pitch), (cam.target, cam.distance, cam.fov, cam.yaw, cam.pitch));
        }
        assert_eq!(s.execute("view.level", &json!({})).unwrap(), json!({}));
        assert!(s.execute("view.level", &json!({"roll": 1})).is_err(), "no parameters");
        for id in ["view.roll_left", "view.roll_right"] {
            assert_eq!(s.execute(id, &json!({})).unwrap(), json!({}));
            assert!(s.execute(id, &json!({"degrees": 15})).is_err(), "{id} takes no parameters");
        }
        assert!(s.undo.is_empty(), "display only");
    }

    #[test]
    fn turn_around_reverses_the_view_about_screen_up_without_editing_the_design() {
        for up in [UpAxis::Z, UpAxis::Y] {
            for (yaw, pitch, roll) in [
                (0.0, 0.0, 0.0),
                (0.8, 0.6, 0.4),
                (-0.5, -0.3, 1.7),
                (0.7, std::f64::consts::FRAC_PI_2, 0.3),
                (-0.4, -std::f64::consts::FRAC_PI_2, -0.8),
            ] {
                let mut s = Session::default();
                let before = s.doc.to_json();
                // Test change: Camera gained `frame` (the design's own orientation, #6455); None is the camera as before.
                let cam = Camera { up, yaw, pitch, roll, target: Vec3::new(10.0, 20.0, 30.0), distance: 123.0, fov: 0.6, frame: None };
                let (right, screen_up, back) = cam.basis();
                for fit in [false, true] {
                    let result = s.execute("view.navigate", &json!({"camera":cam,"action":"turn_around","fit":fit})).unwrap();
                    assert_eq!(result["fit"], fit);
                    let to: Camera = serde_json::from_value(result["camera"].clone()).unwrap();
                    let (turned_right, turned_up, turned_back) = to.basis();
                    assert!(turned_right.dist(-right) < 1e-9 && turned_back.dist(-back) < 1e-9, "{cam:?} -> {to:?}");
                    assert!(turned_up.dist(screen_up) < 1e-9, "screen up stays fixed: {cam:?} -> {to:?}");
                    assert_eq!((to.target, to.distance, to.fov, to.up), (cam.target, cam.distance, cam.fov, cam.up));
                    let again = s.execute("view.navigate", &json!({"camera":to,"action":"turn_around"})).unwrap();
                    let again: Camera = serde_json::from_value(again["camera"].clone()).unwrap();
                    assert!(again.basis().0.dist(right) < 1e-9 && again.back().dist(back) < 1e-9);
                }
                assert_eq!(s.doc.to_json(), before);
                assert!(s.undo.is_empty());
            }
        }
    }

    /// #26176: passing `pivot` to a turn action or `direction` keeps that pivot at the same
    /// camera-frame coordinates (and screen pixel) instead of orbiting around an off-center target.
    #[test]
    fn turns_and_directions_preserve_pivot_in_camera_frame() {
        let mut s = Session::default();
        let pivot = Vec3::new(20.0, 10.0, 5.0);
        // Simulate Home after panel framing: target is offset from the model center.
        let cam = Camera { yaw: 0.785, pitch: 0.615, target: Vec3::new(15.0, 6.4, 6.4), distance: 60.0, fov: 0.6, ..Default::default() };
        let coords = cam.frame_coords(pivot);
        for params in [
            json!({"camera": cam, "action": "left", "pivot": pivot}),
            json!({"camera": cam, "action": "up", "pivot": pivot}),
            json!({"camera": cam, "action": "left", "degrees": 15.0, "pivot": pivot}),
            json!({"camera": cam, "action": "clockwise", "pivot": pivot}),
            json!({"camera": cam, "action": "turn_around", "pivot": pivot}),
            json!({"camera": cam, "direction": [0, 1, 0], "pivot": pivot}),
        ] {
            let res = s.execute("view.navigate", &params).unwrap();
            let to: Camera = serde_json::from_value(res["camera"].clone()).unwrap();
            assert!(to.frame_coords(pivot).dist(coords) < 1e-8, "{params}: {:?} vs {:?}", to.frame_coords(pivot), coords);
            let (ax, ay, _) = cam.to_screen(pivot, 800.0, 600.0, 200.0).unwrap();
            let (bx, by, _) = to.to_screen(pivot, 800.0, 600.0, 200.0).unwrap();
            assert!((ax - bx).abs() < 1e-6 && (ay - by).abs() < 1e-6, "{params}: ({ax},{ay}) -> ({bx},{by})");
        }
        assert!(s.execute("view.navigate", &json!({"camera": cam, "action": "left", "pivot": [1, 2]})).is_err());
    }

    /// #26173: roll actions honor `degrees` (default 90°), and fine-step turns preserve an existing roll.
    #[test]
    fn roll_actions_honor_degrees_and_rolled_views_keep_roll_on_step() {
        let mut s = Session::default();
        let cam = Camera { yaw: 0.2, pitch: 0.3, roll: 0.0, distance: 100.0, ..Default::default() };
        for (action, sign) in [("clockwise", 1.0), ("counterclockwise", -1.0)] {
            let res = s.execute("view.navigate", &json!({"camera": cam, "action": action, "degrees": 9.0})).unwrap();
            let to: Camera = serde_json::from_value(res["camera"].clone()).unwrap();
            let diff =
                (to.roll - cam.roll - sign * 9.0_f64.to_radians() + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
            assert!(diff.abs() < 1e-9, "{action}: roll {}", to.roll);
        }
        // A rolled camera keeps continuous screen-axis rotation on fine steps instead of snapping roll to 0.
        let rolled = Camera { yaw: 0.0, pitch: 0.0, roll: std::f64::consts::FRAC_PI_2, distance: 100.0, ..Default::default() };
        let res = s.execute("view.navigate", &json!({"camera": rolled, "action": "left", "degrees": 9.0})).unwrap();
        let to: Camera = serde_json::from_value(res["camera"].clone()).unwrap();
        let mut expected = rolled;
        expected.rotate_in_view(Vec3::new(0.0, -9.0_f64.to_radians(), 0.0));
        assert!(to.back().dist(expected.back()) < 1e-9);
        assert!(to.basis().0.dist(expected.basis().0) < 1e-9);
    }

    #[test]
    fn arrows_roll_and_home_are_programmatic_and_reject_hostile_input() {
        let mut s = Session::default();
        let cam = Camera::default();
        let (r, u, _) = cam.basis();
        for (action, dir) in [("left", -r), ("right", r), ("up", u), ("down", -u)] {
            let result = navigate(&mut s, &json!({"camera":cam,"action":action})).unwrap();
            let to: Camera = serde_json::from_value(result["camera"].clone()).unwrap();
            assert!(to.back().dist(dir) < 2e-6);
        }
        let result = navigate(&mut s, &json!({"camera":cam,"action":"clockwise"})).unwrap();
        let to: Camera = serde_json::from_value(result["camera"].clone()).unwrap();
        assert_eq!(to.back(), cam.back());
        assert!((to.basis().0 - u).len() < 1e-9);
        for action in ["home", "fit"] {
            assert_eq!(navigate(&mut s, &json!({"camera":cam,"action":action})).unwrap()["fit"], true);
        }
        for params in [
            json!({}),
            json!({"camera":cam,"direction":[0,0,0]}),
            json!({"camera":cam,"direction":[1e308,0,0]}),
            json!({"camera":cam,"action":"unknown"}),
        ] {
            assert!(s.execute("view.navigate", &params).is_err());
        }
    }

    /// #15633: each navigator arrow turns a quarter turn about the screen's own axis and keeps the
    /// roll, from upright, rolled, pole and Y-up starts, and four clicks one way come back round.
    #[test]
    fn navigator_arrows_turn_about_the_screen_axis_over_the_poles_and_keep_the_roll() {
        let mut s = Session::default();
        let mut step = |cam: Camera, action: &str| -> Camera {
            let reply = navigate(&mut s, &json!({"camera": cam, "action": action})).unwrap();
            serde_json::from_value(reply["camera"].clone()).unwrap()
        };
        let front = Camera { yaw: 0.0, pitch: 0.0, ..Camera::default() };
        let starts = [
            front,
            Camera { roll: std::f64::consts::FRAC_PI_2, ..front },
            Camera { roll: 0.4, ..Camera::default() },
            Camera { pitch: std::f64::consts::FRAC_PI_2, ..front },
            Camera { up: UpAxis::Y, roll: -1.0, ..Camera::default() },
        ];
        for start in starts {
            for (action, toward, keep) in [("right", 0, 1), ("left", 0, 1), ("up", 1, 0), ("down", 1, 0)] {
                let sign = if matches!(action, "left" | "down") { -1.0 } else { 1.0 };
                let mut cam = start;
                for click in 1..=4 {
                    let before = cam.basis();
                    let axes = |b: (Vec3, Vec3, Vec3)| [b.0, b.1, b.2];
                    cam = step(cam, action);
                    let (was, now) = (axes(before), axes(cam.basis()));
                    let msg = format!("{action} click {click} from {start:?}");
                    assert!(now[keep].dist(was[keep]) < 1e-9, "keeps the axis it turns about: {msg}");
                    assert!(now[2].dist(was[toward] * sign) < 1e-9, "looks from the arrow's side: {msg}");
                }
                for (a, b) in [(cam.basis().0, start.basis().0), (cam.basis().1, start.basis().1), (cam.basis().2, start.basis().2)] {
                    assert!(a.dist(b) < 1e-9, "four {action} clicks come back to the start from {start:?}");
                }
            }
        }
        // The report's sequence: Up ×4 from Front passes Top, an upside-down Back and Bottom.
        let mut cam = front;
        let mut seen = Vec::new();
        for _ in 0..4 {
            cam = step(cam, "up");
            let a = cam.view_angles();
            seen.push((a.yaw.round().abs() as i64 % 360, a.pitch.round() as i64, a.roll.round().abs() as i64));
        }
        // Straight down the picture turns with yaw + roll, so yaw 180 with roll 180 is the upright Bottom.
        assert_eq!(seen, [(0, 90, 0), (180, 0, 180), (180, -90, 180), (0, 0, 0)]);
    }
}

fn isolate_others(_s: &mut Session, p: &Value) -> Result<Value> {
    use crate::schema::view_navigation::{IsolateOthersResult, IsolateShow};
    let cmd = "view.isolate_others";
    let show = match p.get("show") {
        None => None,
        Some(v) => Some(serde_json::from_value::<IsolateShow>(v.clone()).map_err(|_| bad(cmd, "show must be hidden, transparent or wireframe"))?),
    };
    let pick = match p.get("pick") {
        None => None,
        Some(v) => Some(v.as_bool().ok_or_else(|| bad(cmd, "pick must be true or false"))?),
    };
    if show.is_none() && pick.is_none() {
        return Err(bad(cmd, "give show, pick or both"));
    }
    typed_reply(cmd, IsolateOthersResult { show, pick, param_warnings: Vec::new() })
}

fn ambient_occlusion(_s: &mut Session, p: &Value) -> Result<Value> {
    let enabled = p.get("enabled").and_then(Value::as_bool).ok_or_else(|| bad("view.ambient_occlusion", "enabled must be a boolean"))?;
    typed_reply("view.ambient_occlusion", AmbientOcclusionResult { enabled, param_warnings: Vec::new() })
}

fn perspective(_s: &mut Session, p: &Value) -> Result<Value> {
    let enabled = p.get("enabled").and_then(Value::as_bool).ok_or_else(|| bad("view.perspective", "enabled must be a boolean"))?;
    typed_reply("view.perspective", PerspectiveResult { enabled, param_warnings: Vec::new() })
}

const ANGLE_READOUT_CONTRACT: crate::schema::TypedContract<crate::schema::view_navigation::AngleReadoutParams> = crate::schema::TypedContract::new();

/// The View angles readout under the orientation gizmo (#6032): a display setting the UI keeps.
fn angle_readout(_s: &mut Session, p: &Value) -> Result<Value> {
    let enabled = p.get("enabled").and_then(Value::as_bool).ok_or_else(|| bad("view.angle_readout", "`enabled` must be a boolean"))?;
    let reply = crate::schema::view_navigation::AngleReadoutResult { enabled, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| crate::EngineError::Other(e.to_string()))
}

/// Origin-axis display is an application preference, not a design edit.
fn origin_axes_across_view(_s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "view.origin_axes_across_view";
    let enabled = p.get("enabled").and_then(Value::as_bool).ok_or_else(|| bad(cmd, "`enabled` must be a boolean"))?;
    typed_reply(cmd, crate::schema::view_navigation::OriginAxesAcrossViewResult { enabled, param_warnings: Vec::new() })
}

/// The scale bar in the view's bottom left corner (#375): an application preference, not a design edit.
fn scale_bar(_s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "view.scale_bar";
    let enabled = p.get("enabled").and_then(Value::as_bool).ok_or_else(|| bad(cmd, "`enabled` must be a boolean"))?;
    typed_reply(cmd, crate::schema::view_navigation::ScaleBarResult { enabled, param_warnings: Vec::new() })
}

fn next_tab(_s: &mut Session, _p: &Value) -> Result<Value> {
    tab_step(1)
}

fn previous_tab(_s: &mut Session, _p: &Value) -> Result<Value> {
    tab_step(-1)
}

/// The engine holds one design: the window, which holds the tabs, makes the step (#8565).
fn tab_step(step: i8) -> Result<Value> {
    serde_json::to_value(TabStep { step, param_warnings: Vec::new() }).map_err(|e| crate::EngineError::Other(e.to_string()))
}

#[cfg(test)]
mod ambient_occlusion_tests {
    use super::*;

    #[test]
    fn origin_axes_across_view_validates_without_editing_design_history_or_camera() {
        for param_check in crate::schema::ParamCheck::ALL {
            let mut s = Session { param_check, ..Session::default() };
            let design = s.doc.to_json();
            for enabled in [true, false] {
                assert_eq!(s.execute("view.origin_axes_across_view", &json!({"enabled": enabled})).unwrap(), json!({"enabled": enabled}));
            }
            for params in [json!({}), json!({"enabled": 1}), json!({"enabled": "true"}), json!({"enabled": null})] {
                assert!(s.execute("view.origin_axes_across_view", &params).is_err(), "{param_check:?}: {params}");
            }
            assert_eq!(s.doc.to_json(), design);
            assert!(s.undo.is_empty() && s.camera.is_none());
        }
    }

    #[test]
    fn scale_bar_validates_without_editing_design_history_or_camera() {
        for param_check in crate::schema::ParamCheck::ALL {
            let mut s = Session { param_check, ..Session::default() };
            let design = s.doc.to_json();
            for enabled in [true, false] {
                assert_eq!(s.execute("view.scale_bar", &json!({"enabled": enabled})).unwrap(), json!({"enabled": enabled}));
            }
            for params in [json!({}), json!({"enabled": 1}), json!({"enabled": "true"}), json!({"enabled": null})] {
                assert!(s.execute("view.scale_bar", &params).is_err(), "{param_check:?}: {params}");
            }
            assert_eq!(s.doc.to_json(), design);
            assert!(s.undo.is_empty() && s.camera.is_none());
        }
    }

    /// #8120: how the view shows what an Isolate hid is a display setting: it validates its
    /// choice and changes neither the design nor its history.
    #[test]
    fn isolate_others_validates_display_setting_without_editing_design_or_history() {
        let mut s = Session::default();
        let before = s.doc.to_json();
        for show in ["hidden", "transparent", "wireframe"] {
            assert_eq!(s.execute("view.isolate_others", &json!({"show": show})).unwrap(), json!({"show": show}));
        }
        for pick in [true, false] {
            assert_eq!(s.execute("view.isolate_others", &json!({"pick": pick})).unwrap(), json!({"pick": pick}));
        }
        for p in [json!({}), json!({"show": "ghost"}), json!({"show": 1}), json!({"show": null}), json!({"pick": "yes"})] {
            assert!(s.execute("view.isolate_others", &p).is_err(), "{p}");
        }
        assert_eq!(s.doc.to_json(), before);
        assert!(s.undo.is_empty());
    }

    #[test]
    fn angle_readout_validates_display_setting_without_editing_design_or_history() {
        let mut s = Session::default();
        let before = s.doc.to_json();
        for enabled in [true, false] {
            assert_eq!(s.execute("view.angle_readout", &json!({"enabled": enabled})).unwrap(), json!({"enabled": enabled}));
        }
        for p in [json!({}), json!({"enabled": 1}), json!({"enabled": "true"}), json!({"enabled": null}), json!({"enabled": f64::NAN})] {
            assert!(s.execute("view.angle_readout", &p).is_err(), "{p}");
        }
        assert_eq!(s.doc.to_json(), before);
        assert!(s.undo.is_empty());
        assert!(s.camera.is_none(), "a display setting leaves the view where it is");
    }
    #[test]
    fn ground_shadow_modes_validate_without_editing_the_design_or_history() {
        use crate::schema::ParamCheck;
        for param_check in [ParamCheck::Off, ParamCheck::Warn, ParamCheck::Strict] {
            let mut s = Session { param_check, ..Session::default() };
            let before = s.doc.to_json();
            for mode in ["off", "ellipse", "projected"] {
                assert_eq!(s.execute("view.ground_shadow", &json!({"mode":mode})).unwrap(), json!({"mode":mode}));
            }
            for params in
                [json!({"mode":true}), json!({"mode":2}), json!({"mode":"height_bands"}), json!({"mode":null}), json!({"mode":"projected","on":true})]
            {
                assert!(s.execute("view.ground_shadow", &params).is_err());
            }
            assert_eq!(s.execute("view.ground_shadow", &Value::Null).unwrap(), json!({}));
            assert_eq!(s.doc.to_json(), before);
            assert!(s.undo.is_empty());
        }
    }
    #[test]
    fn validates_display_setting_without_editing_design_or_history() {
        let mut s = Session::default();
        let before = s.doc.to_json();
        for enabled in [true, false] {
            assert_eq!(s.execute("view.ambient_occlusion", &json!({"enabled": enabled})).unwrap(), json!({"enabled": enabled}));
        }
        for p in [json!({}), json!({"enabled": 1}), json!({"enabled": "true"}), json!({"enabled": null})] {
            assert!(s.execute("view.ambient_occlusion", &p).is_err());
        }
        assert_eq!(s.doc.to_json(), before);
        assert!(s.undo.is_empty());
    }

    #[test]
    fn perspective_is_a_display_setting_without_editing_design_or_history() {
        let mut s = Session::default();
        let before = s.doc.to_json();
        for enabled in [true, false] {
            assert_eq!(s.execute("view.perspective", &json!({"enabled": enabled})).unwrap(), json!({"enabled": enabled}));
        }
        for p in [json!({}), json!({"enabled": 1}), json!({"enabled": "true"}), json!({"enabled": null})] {
            assert!(s.execute("view.perspective", &p).is_err());
        }
        assert_eq!(s.doc.to_json(), before);
        assert!(s.undo.is_empty());
    }
}

/// One preset for contact shading, tessellation and supersampling. MSAA stays independent.
fn graphics_preset(_s: &mut Session, p: &Value) -> Result<Value> {
    let preset = match p.get("preset").and_then(Value::as_str) {
        Some("default") => GraphicsPreset::Default,
        Some("quality") => GraphicsPreset::Quality,
        Some("performance") => GraphicsPreset::Performance,
        _ => return Err(bad("view.graphics_preset", "preset must be default, performance or quality")),
    };
    let quality = preset == GraphicsPreset::Quality;
    typed_reply(
        "view.graphics_preset",
        GraphicsPresetResult {
            preset,
            enabled: preset != GraphicsPreset::Performance,
            display_quality: if quality { PresetQuality::Fine } else { PresetQuality::Normal },
            supersampling: if quality { 2.0 } else { 1.0 },
            supersampling_adaptive: true,
            param_warnings: Vec::new(),
        },
    )
}

#[cfg(test)]
mod graphics_preset_tests {
    use super::*;

    #[test]
    fn presets_validate_without_changing_design_or_history() {
        let mut s = Session::default();
        let before = s.doc.to_json();
        for (preset, enabled, quality) in [("default", true, false), ("quality", true, true), ("performance", false, false)] {
            assert_eq!(
                s.execute("view.graphics_preset", &json!({"preset":preset})).unwrap(),
                json!({"preset":preset,"enabled":enabled,"display_quality":if quality { "fine" } else { "normal" },
                    "supersampling":if quality { 2.0 } else { 1.0 },"supersampling_adaptive":true})
            );
        }
        for params in [json!({}), json!({"preset":"fast"}), json!({"preset":true}), json!({"preset":null})] {
            assert!(s.execute("view.graphics_preset", &params).is_err());
        }
        assert_eq!(s.doc.to_json(), before);
        assert!(s.undo.is_empty());
    }
}

#[cfg(test)]
#[test]
fn history_layout_validates_geometry_without_changing_the_design() {
    let mut s = Session::default();
    let doc = s.doc.clone();
    let request = json!({"width":240.0,"dock":"under_browser","collapsed":true});
    assert_eq!(s.execute("view.history_layout", &request).unwrap(), request);
    for p in [json!({"width":-1}), json!({"width":1e20}), json!({"width":"wide"}), json!({"dock":"nowhere"}), json!({"collapsed":42})] {
        assert!(s.execute("view.history_layout", &p).is_err());
    }
    assert_eq!(s.doc, doc);
    assert!(s.undo.is_empty());
}

#[cfg(test)]
#[test]
fn workspace_layout_validates_modes_without_mutating_the_design() {
    let mut session = Session::default();
    let before = session.doc.to_json();
    for mode in ["floating", "compact"] {
        assert_eq!(session.execute("view.layout", &json!({"mode":mode})).unwrap(), json!({"mode":mode}));
    }
    for params in [json!({}), json!({"mode":"wide"}), json!({"mode":true}), json!({"mode":null}), json!({"mode":42})] {
        assert!(session.execute("view.layout", &params).is_err());
    }
    assert_eq!(session.doc.to_json(), before);
    assert!(session.undo.is_empty());
}

#[cfg(test)]
#[test]
fn render_workspace_focus_and_browser_validate_without_side_effects() {
    let mut session = Session { camera: Some(Camera::default()), ..Default::default() };
    let camera = session.camera;
    let document = session.doc.clone();
    let before = (session.undo.len(), session.redo.len(), session.revision, session.evaluations, session.is_dirty());
    for (id, field) in [("view.render_focus", "on"), ("view.render_browser", "open"), ("view.render_live", "paused")] {
        let command = crate::find_command(id).unwrap();
        assert!(command.contract.is_some() && command.output.is_some());
        for on in [true, false] {
            let request = json!({field:on});
            assert_eq!(session.execute(id, &request).unwrap(), request);
        }
        for params in [
            Value::Null,
            json!([]),
            json!({}),
            json!({field:null}),
            json!({field:"true"}),
            json!({field:1e300}),
            json!({field:[]}),
            json!({field:true,"unknown":false}),
        ] {
            assert!(session.execute(id, &params).is_err(), "{id}: {params}");
        }
    }
    assert!(std::sync::Arc::ptr_eq(&document, &session.doc));
    assert_eq!(session.camera, camera);
    assert_eq!(before, (session.undo.len(), session.redo.len(), session.revision, session.evaluations, session.is_dirty()));
}

#[cfg(test)]
#[test]
fn render_workspace_shots_strip_is_a_validated_headless_preference_request() {
    let mut session = Session::default();
    let document = session.doc.clone();
    let before = (session.undo.len(), session.redo.len(), session.revision, session.evaluations, session.is_dirty());
    for visible in [false, true] {
        assert_eq!(session.execute("view.shots_strip", &json!({"visible":visible})).unwrap(), json!({"visible":visible}));
    }
    for params in [
        Value::Null,
        json!({}),
        json!([]),
        json!({"visible":null}),
        json!({"visible":"yes"}),
        json!({"visible":1e300}),
        json!({"visible":true,"unknown":true}),
    ] {
        assert!(session.execute("view.shots_strip", &params).is_err());
    }
    assert!(std::sync::Arc::ptr_eq(&document, &session.doc));
    assert_eq!(before, (session.undo.len(), session.redo.len(), session.revision, session.evaluations, session.is_dirty()));
}

#[cfg(test)]
#[test]
fn render_frame_validates_hostile_requests_without_saving_guides_or_evaluating() {
    let mut s = Session::default();
    let document = s.doc.clone();
    let before = (s.undo.len(), s.redo.len(), s.revision, s.evaluations, s.is_dirty());
    for mode in [crate::schema::ParamCheck::Off, crate::schema::ParamCheck::Strict] {
        s.param_check = mode;
        for aspect in ["16:9", "3:2", "1:1", "4:5", "9:16", "custom"] {
            let request = json!({"aspect":aspect,"thirds":true,"safe_area":false,"centre_mark":true});
            assert_eq!(s.execute("view.render_frame", &request).unwrap(), request);
        }
        for request in [json!({"thirds":false}), json!({"safe_area":true}), json!({"centre_mark":false})] {
            assert_eq!(s.execute("view.render_frame", &request).unwrap(), request);
        }
        for request in [
            Value::Null,
            json!({}),
            json!([]),
            json!({"thirds":null}),
            json!({"thirds":1e300}),
            json!({"safe_area":"yes"}),
            json!({"centre_mark":[]}),
            json!({"aspect":"4:3"}),
            json!({"aspect":"x".repeat(1025)}),
            json!({"aspect":null}),
            json!({"thirds":true,"extra":1}),
        ] {
            assert!(s.execute("view.render_frame", &request).is_err(), "{request}");
        }
    }
    assert!(std::sync::Arc::ptr_eq(&document, &s.doc));
    assert_eq!(before, (s.undo.len(), s.redo.len(), s.revision, s.evaluations, s.is_dirty()));
    let command = crate::find_command("view.render_frame").unwrap();
    assert!(command.contract.is_some() && command.output.is_some());
}

#[cfg(test)]
#[test]
fn render_workspace_stage_validates_without_document_changes_or_evaluation() {
    let mut session = Session::default();
    let document = session.doc.clone();
    let before = (session.undo.len(), session.redo.len(), session.revision, session.evaluations, session.is_dirty());
    for stage in ["look", "light", "frame", "output"] {
        assert_eq!(session.execute("view.render_stage", &json!({"stage":stage})).unwrap(), json!({"stage":stage}));
    }
    for params in [
        Value::Null,
        json!({}),
        json!([]),
        json!({"stage":true}),
        json!({"stage":1e300}),
        json!({"stage":"camera"}),
        json!({"stage":"look","extra":true}),
    ] {
        assert!(session.execute("view.render_stage", &params).is_err());
    }
    assert!(std::sync::Arc::ptr_eq(&document, &session.doc));
    assert_eq!(before, (session.undo.len(), session.redo.len(), session.revision, session.evaluations, session.is_dirty()));
}

#[cfg(test)]
#[test]
fn render_workspace_dock_validates_without_mutation() {
    let mut session = Session::default();
    session.execute("solid.box", &json!({"length":10,"width":10,"height":10})).unwrap();
    session.execute("edit.undo", &json!({})).unwrap();
    let document = session.doc.clone();
    let before = (session.undo.len(), session.redo.len(), session.revision, session.evaluations, session.is_dirty(), session.camera);
    for panel in ["inspector", "browser"] {
        for side in ["left", "right"] {
            let params = json!({"panel":panel,"side":side});
            assert_eq!(session.execute("view.render_dock", &params).unwrap(), params);
        }
    }
    for params in [
        Value::Null,
        json!([]),
        json!({}),
        json!({"panel":"inspector"}),
        json!({"side":"left"}),
        json!({"panel":true,"side":"left"}),
        json!({"panel":"inspector","side":null}),
        json!({"panel":"inspector","side":1e300}),
        json!({"panel":"other","side":"left"}),
        json!({"panel":"inspector","side":"top"}),
        json!({"panel":"browser","side":"left","unknown":true}),
    ] {
        assert!(session.execute("view.render_dock", &params).is_err(), "{params}");
    }
    assert!(std::sync::Arc::ptr_eq(&document, &session.doc));
    assert_eq!(before, (session.undo.len(), session.redo.len(), session.revision, session.evaluations, session.is_dirty(), session.camera));
}

#[cfg(test)]
#[test]
fn render_browser_focus_validates_without_document_changes_or_evaluation() {
    let mut session = Session::default();
    let doc = session.doc.clone();
    let before = (session.undo.len(), session.redo.len(), session.revision, session.evaluations, session.is_dirty());
    for request in [
        json!({"kind":"nothing"}),
        json!({"kind":"environment"}),
        json!({"kind":"wear"}),
        json!({"kind":"lighting"}),
        json!({"kind":"light","id":"sun:0"}),
        json!({"kind":"shot","id":"Hero"}),
        json!({"kind":"output"}),
        json!({"kind":"sampling"}),
        json!({"kind":"effects"}),
        json!({"kind":"check"}),
    ] {
        assert_eq!(session.execute("view.render_select", &request).unwrap(), request);
    }
    for request in [
        Value::Null,
        json!([]),
        json!({}),
        json!({"kind":"wear","id":"extra"}),
        json!({"kind":"wear","extra":true}),
        json!({"kind":"wear","id":1e300}),
        json!({"kind":"object"}),
        json!({"kind":"shot"}),
        json!({"kind":"light","id":1}),
        json!({"kind":"light","id":" "}),
        json!({"kind":"shot","id":"x".repeat(1025)}),
        json!({"kind":"output","id":"extra"}),
        json!({"kind":"sampling","id":"extra"}),
        json!({"kind":"effects","id":"extra"}),
        json!({"kind":"check","id":"extra"}),
        json!({"kind":"lighting","id":"extra"}),
        json!({"kind":"environment","extra":true}),
    ] {
        assert!(session.execute("view.render_select", &request).is_err(), "{request}");
    }
    assert!(std::sync::Arc::ptr_eq(&doc, &session.doc));
    assert_eq!(before, (session.undo.len(), session.redo.len(), session.revision, session.evaluations, session.is_dirty()));
    let description = session.execute("engine.describe", &json!({"command":"view.render_select"})).unwrap();
    for key in ["input", "output"] {
        assert!(description[key].is_object());
        assert!(description[key].to_string().contains("\"lighting\""));
    }
}

#[cfg(test)]
#[test]
fn render_select_wear_schema_and_strict_contract_agree() {
    let mut session = Session { param_check: crate::schema::ParamCheck::Strict, ..Session::default() };
    let spec = crate::find_command("view.render_select").unwrap();
    let contract = spec.contract.unwrap();
    assert_eq!(contract.allowed_keys().iter().map(String::as_str).collect::<Vec<_>>(), ["id", "kind"]);
    let input = contract.input_schema().to_value();
    let output = spec.output.unwrap()().to_value();
    for schema in [input, output] {
        assert!(schema["oneOf"][0]["properties"]["kind"]["enum"].as_array().unwrap().contains(&json!("wear")));
        assert_eq!(schema["oneOf"][0]["additionalProperties"], false);
    }
    let request = json!({"kind":"wear"});
    assert!(contract.check(&request).is_empty());
    assert_eq!(session.execute("view.render_select", &request).unwrap(), request);
    for request in [json!({"kind":"wear","id":"extra"}), json!({"kind":"wear","extra":true}), json!({"kind":"wear","id":1e300})] {
        assert!(!contract.check(&request).is_empty());
        assert!(session.execute("view.render_select", &request).is_err());
    }
    assert!(session.undo.is_empty() && session.redo.is_empty());
    assert_eq!(session.evaluations, 0);
}

#[cfg(test)]
#[test]
fn render_browser_controls_validate_without_document_changes_or_evaluation() {
    let mut session = Session::default();
    let document = session.doc.clone();
    let before = (session.undo.len(), session.redo.len(), session.revision, session.evaluations, session.is_dirty());
    for request in [json!({"by_look":true}), json!({"search":true,"query":"Copper"}), json!({"query":""})] {
        assert_eq!(session.execute("view.render_browser", &request).unwrap(), request);
    }
    for request in [
        Value::Null,
        json!([]),
        json!({}),
        json!({"by_look":null}),
        json!({"by_look":1}),
        json!({"search":null,"extra":true}),
        json!({"query":"x".repeat(1025)}),
    ] {
        assert!(session.execute("view.render_browser", &request).is_err());
    }
    assert!(std::sync::Arc::ptr_eq(&document, &session.doc));
    assert_eq!(before, (session.undo.len(), session.redo.len(), session.revision, session.evaluations, session.is_dirty()));
}

#[test]
fn render_inspector_visibility_is_validated_without_mutation() {
    let mut session = Session::default();
    let before = session.doc.to_json();
    let revision = session.revision;
    for visible in [false, true] {
        assert_eq!(session.execute("view.render_inspector", &json!({"visible":visible})).unwrap(), json!({"visible":visible}));
    }
    for value in [json!({}), json!({"visible":null}), json!({"visible":"false"}), json!({"visible":true,"extra":1})] {
        assert!(session.execute("view.render_inspector", &value).is_err());
    }
    assert_eq!(session.doc.to_json(), before);
    assert_eq!(session.revision, revision);
    assert!(session.undo.is_empty());
}
