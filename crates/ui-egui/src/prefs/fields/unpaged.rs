//! Stored preferences with no Preferences page (no page's Defaults resets them).
//!
//! Each entry is one field of `Prefs`, in `preference_settings!`'s form:
//! `field: Type = default, PAGE[, accept(range)][ => control(...)];`. Add a new preference
//! to the file of the page whose Defaults resets it, in alphabetical order by field name, so
//! two new preferences rarely land on the same line.

macro_rules! unpaged_preferences {
    ($next:ident $(, $rest:ident)* ; $($fields:tt)*) => {
        $next! { $($rest),* ; $($fields)*
            /// "Always allow" answers: per agent, the tools it may use without asking.
            agent_always_allow: std::collections::BTreeMap<String, Vec<String>> = Default::default();
            /// Read with 24 no longer the default agent chat limit. Missing (false) only in preferences
            /// saved before this was recorded, where 24 may be the old default: [`migrate`] reads it as
            /// no limit once and sets this, so 24 chosen from then on stays.
            #[serde(default)]
            agent_chat_turn_limit_migrated: bool = true;
            /// Discovered non-model harness configuration options cached per agent id so Preferences displays them even offline.
            agent_config_cache: std::collections::BTreeMap<String, Vec<crate::agent_chat::acp::ConfigOption>> = Default::default();
            /// The agent a new conversation starts with (an agent's id; empty: the first one available).
            agent_default: String = String::new();
            /// Custom instructions (#8220): text the agent chat adds to its system note when a session
            /// starts (`agent_chat::acp::system_note`). No page reset discards this user-authored text.
            agent_instructions: String = String::new();
            /// The agent the chat last started (an agent's id; empty: none yet).
            agent_last: String = String::new();
            /// Discovered models cached per harness/agent id so Preferences lists them across restarts.
            agent_model_cache: std::collections::BTreeMap<String, Vec<crate::agent_chat::agents::CachedAgentModel>> = Default::default();
            /// The model last chosen in the chat, per agent: put back when the agent offers it again.
            agent_models: std::collections::BTreeMap<String, String> = Default::default();
            /// Agents the user added (the installed ones are found by themselves). API keys are never
            /// here: they live in the system keychain.
            agents: Vec<crate::agent_chat::agents::AgentConfig> = Vec::new();
            /// Read with ambient occlusion on by default. Missing (false) only in preferences saved
            /// before that, which all carry `ambient_occlusion: false` unless it was turned on:
            /// [`migrate`] turns it on once and sets this, so turning it off again stays.
            #[serde(default)]
            ambient_occlusion_migrated: bool = true;
            /// The programs the user added to Send to App (RFC 0018): a name, a program, an argument
            /// template and the formats it takes. Added and removed in the Send to App window; no
            /// command adds one, so a script can start only what the user chose.
            app_targets: Vec<solidcraft_engine::apps::AppTarget> = Vec::new();
            /// The local appearance library the Appearance panel loads whenever it opens (#20361); empty:
            /// none, the panel opens with no library, as it always has. Set by the panel's own checkbox.
            appearance_library: String = String::new();
            /// Whether Move/Copy and the Capture Position question add a Capture Position entry to the
            /// timeline (#42112). Default true, as before; Move/Copy's Add to Timeline remembers the last choice.
            capture_in_timeline: bool = true;
            /// The programs the user added to the slicer list, newest first.
            custom_slicers: Vec<String> = Vec::new();
            /// Imported theme files (`theme_files`), kept here so they also work in the browser.
            #[serde(deserialize_with = "themes_that_read")]
            custom_themes: Vec<crate::theme_files::ThemeFile> = Vec::new();
            /// Command dialogs docked beside the navigation bar: per dialog title, "left" or "right" of
            /// the bar. Set by dropping a dialog by its title next to the bar, removed by dragging it
            /// away; no Preferences page shows or resets it, like a panel's place.
            dialog_dock: std::collections::BTreeMap<String, String> = Default::default();
            /// The Dimension tool puts each new value halfway between the ends of its dimension line, at
            /// the pointer's distance, however far along the line the pointer is (#26661). A mode of the
            /// Dimension tool, set in the Sketch Palette and kept for the next time; no Preferences page
            /// shows or resets it. Values already placed, and a value dragged afterwards, stay where they
            /// are. Off (the default): the value goes where the pointer is, as before.
            dimension_values_centred: bool = false;
            /// A driven (reference) dimension the Dimension tool places gets the readable name the name prompt
            /// suggests (`sketch1_length`) as its read-only parameter, and a click on one without a name while a
            /// value is typed names it without asking (#37434). A mode of the Dimension tool, set in the Sketch
            /// Palette while it runs and kept; no Preferences page shows or resets it. Off (the default): a driven
            /// dimension has no name until it is given one.
            driven_dimension_auto_names: bool = false;
            /// With `driven_dimension_auto_names`: the name starts with `sketch_`, unless it starts with `sketch`
            /// already, as one made in Sketch1 does. Set below it in the Sketch Palette. Off by default.
            driven_dimension_name_prefix: bool = false;
            /// The user has agreed to Open with EasyPrint uploading a model to Printables' servers.
            easyprint_consent: bool = false;
            /// Read with double Esc no longer finishing a sketch by default. Missing (false) only in
            /// preferences saved before that, which all carry `escape_twice_finishes_sketch: true`
            /// whether it was chosen or not: [`migrate`] turns it off once and sets this, so turning it
            /// back on in Preferences stays.
            #[serde(default)]
            escape_twice_migrated: bool = true;
            /// File › Export › Visible bodies only (#26619): ticked, an export from the File menu writes only
            /// the bodies the view shows, and Export STL and Export 3MF start with them in Bodies. Kept as
            /// last ticked, across restarts too. Set by the menu's own tick; no Preferences page shows or
            /// resets it. Off until the person first ticks it: every body, as before.
            export_visible_only: bool = false;
            /// The distance the last new extrude was applied with, in mm (empty until one is); kept when
            /// defaults are restored.
            extrude_last_distance: String = String::new();
            /// An image (Canvas or Decal) placed on the plane of the sketch being edited gets a
            /// construction rectangle around it in that sketch and follows it, so the sketch's constraints
            /// and dimensions place and size the image (#18405). A mode of the Canvas and Decal tools, set
            /// in the Sketch Palette while one runs and kept for the next time; no Preferences page shows
            /// or resets it. Off by default, so placing an image works as it always has: on its own, with
            /// Frame Sketch to tie it to a rectangle when asked.
            frame_images_in_sketch: bool = false;
            /// The grid turns to the upright origin plane facing a side view (#1470). Off by default: the
            /// grid stays on the ground plane (XY) whatever the view.
            grid_follows_view: bool = false => check_id("ui.grid_follows_view");
            /// The settings of the last new Hole applied while `hole_remember` was on, without geometry
            /// references, for the next new Hole. Set by the app; no page reset discards it.
            hole_last: crate::hole_presets::LastHole = crate::hole_presets::LastHole::default();
            /// A Single hole's pick near a sketch point that lies off the picked face (a sketch on
            /// another plane, a projected circle centre) takes the point, where it lands on the face
            /// along the face's normal, and the hole follows it (#34771). A mode of the Hole tool, set
            /// in the Options of its dialog and kept for the next time, across restarts too; no
            /// Preferences page shows or resets it. Off by default: such a pick stays where it was
            /// clicked.
            hole_off_face_points: bool = false;
            /// Personal Hole parameter combinations, shared by every design in this profile.
            /// No page reset discards this user-authored library.
            hole_presets: crate::hole_presets::Library = crate::hole_presets::Library::default();
            /// A new Hole opens with the settings of the last new hole applied (`hole_last`): its type,
            /// sizes, extent and thread or clearance, never its picks. A mode of the Hole tool, set in
            /// the Options of a new Hole's dialog and kept for the next time, across restarts too; no
            /// Preferences page shows or resets it. Off (the default): a new Hole opens with the usual
            /// defaults (or the session's, with `remember_dialog_values`).
            hole_remember: bool = false;
            /// Company joint rule sets, offered by the Joint Plate dialog of every design in this profile
            /// (#21885). No page reset discards this user-authored library.
            joint_rule_sets: crate::joint_rule_sets::Library = crate::joint_rule_sets::Library::default();
            /// The material library entries the user starred, by qualified id (`<library id>/<entry id>`),
            /// across every library (`library.entry.favorite`). A starred appearance entry is in
            /// `render_library_favorites`, by its look. Per user, never the design; no page reset
            /// discards them.
            #[serde(deserialize_with = "strings_that_read")]
            library_favorites: std::collections::BTreeSet<String> = Default::default();
            /// The user's library places, in the order their libraries are used, after the built-in library
            /// and My Library (`library_places`). Changed through `library.places.*`; no page reset
            /// discards them.
            #[serde(deserialize_with = "places_that_read")]
            library_places: Vec<solidcraft_engine::io::library::PlaceRow> = Vec::new();
            /// The library entries the user copied into a design (`material.assign` or `appearance.assign`
            /// with `entry`), newest first, by qualified id. No page reset discards them.
            #[serde(deserialize_with = "strings_that_read")]
            library_recent: std::collections::VecDeque<String> = Default::default();
            /// In the Line tool, the way the pointer leaves the chain's last point says how an arc
            /// starts there: tangent to the last line, or square to it (#41399). It also offers a
            /// switch between lines and arcs. A mode of the Line tool, set in the Sketch Palette
            /// while it runs and kept for the next time; no Preferences page shows or resets it. Off
            /// (the default): every arc of the chain is tangent, as before.
            line_arc_by_direction: bool = false;
            /// My Library: the folder new libraries are saved to, listed right after the built-in library.
            /// Empty where there is no data folder (the browser): then there is no My Library.
            my_library_folder: String = solidcraft_engine::recovery::data_dir().map(|d| d.join("libraries").to_string_lossy().into_owned()).unwrap_or_default();
            /// Read with Modeled as the custom navigator's default texture. Missing (false) only in
            /// preferences saved before that, which all carry `themed` whether it was chosen or not:
            /// [`migrate`] reads that as Modeled once and sets this, so a later Themed stays.
            #[serde(default)]
            navigator_texture_migrated: bool = true;
            /// The user's own finishes, in their order: the Finish list of every design offers them first
            /// (#36066, [`crate::finish_field`]). Edited in that list; no page reset discards them.
            #[serde(deserialize_with = "strings_that_read")]
            own_finishes: Vec<String> = Vec::new();
            /// The Parameters dialog applies an expression as soon as its field is left (#9279). Off: the
            /// edits wait in the dialog until Apply or OK sets them together, in one rebuild and one undo
            /// step. Its checkbox is in the dialog itself.
            parameters_apply_live: bool = true;
            /// Model Parameters are listed under the component each feature belongs to (#20648); off keeps
            /// the flat list in listing order. Its check box is in the Parameters window, next to the list.
            params_group_by_component: bool = false;
            /// What each pen button does, once the user has set any (`pen_buttons`). One set for every
            /// pen: a browser can't tell two pens apart. Kept, like the 3D mouse's buttons, when settings are reset.
            #[serde(deserialize_with = "crate::pen_buttons::jobs_that_read")]
            pen_buttons: std::collections::BTreeMap<crate::pen_buttons::PenButton, crate::pen_buttons::PenJob> = Default::default();
            /// The first-pen offer of Pencil mode (`pen_offer`) was answered, by its button or its close (×).
            /// A pen has no identity to remember, so it is offered once. Kept when settings are reset, like
            /// `space_mouse_offered`.
            pen_offered: bool = false;
            /// Personal Sheet Metal Rules, offered by the rule manager of every design in this profile
            /// (#9346). No page reset discards this user-authored library.
            personal_sheet_rules: crate::personal_sheet_rules::Library = crate::personal_sheet_rules::Library::default();
            /// Approved install permissions survive page resets and Cancel, like installed files.
            plugin_grants: std::collections::BTreeMap<String, solidcraft_engine::plugin::Grants> = std::collections::BTreeMap::new();
            /// Importer options, by plugin id and entry name: each entry's own "Remember these options"
            /// choice and its last-run values. Bookkeeping, never design data.
            plugin_importer_options: std::collections::BTreeMap<String, std::collections::BTreeMap<String, crate::plugin_menu::ImporterMemory>> = std::collections::BTreeMap::new();
            /// Resource identities and history belong to the user, never the design.
            render_library_favorites: std::collections::BTreeSet<(String, String)> = Default::default();
            render_library_recent: std::collections::VecDeque<(String, String)> = Default::default();
            /// Render shell preference, independent of the document and Design history.
            render_shots_strip: bool = true;
            /// A problem report attaches the model (.sc file): ticked or not on the last report, kept for
            /// the next, across restarts too. Set by the report's own check box; no Preferences page shows
            /// or resets it. Off until the person first ticks it.
            report_include_design: bool = false;
            /// A problem report's kernel case box ("Include the failing operation's geometry"): ticked or not
            /// the last time a report offered it, kept for the next. Set by the box only; no Preferences
            /// page shows or resets it. Off until the person first ticks it.
            report_kernel_case: bool = false;
            /// Drawn of the last row Add Drawing Revision added: its window opens with it for the next row,
            /// in any design and across restarts, so a name is typed once. Set by the window; no
            /// Preferences page shows or resets it. Empty until a row is added with one.
            revision_drawn_last: String = String::new();
            /// Save as mesh: how curved faces were last meshed with the Custom quality (`shaped`, the
            /// default, or `chord`: refined to the tolerance alone, in fewer triangles, #11654).
            save_mesh_curved_faces: String = "shaped".into();
            /// Save as mesh: how flat faces were last meshed (`shaped`, the default, or `compact`: each
            /// flat face from its boundary alone, so a solid converted from a mesh keeps its triangle count).
            save_mesh_flat_faces: String = "shaped".into();
            /// Save as mesh: the last format (`stl` or `3mf`). Older versions also kept a "send to slicer"
            /// choice here (`save_mesh_send`, `save_mesh_slicer`); a settings file that still has them loads,
            /// and they are ignored.
            save_mesh_format: String = "stl".into();
            /// Save as mesh: the last quality (`standard`, `fine` or `finest`, #4747; `custom` uses
            /// `save_mesh_tolerance`, #11654).
            save_mesh_quality: String = "standard".into();
            /// Save as mesh: whether the last file had its parts laid out side by side (#36380). A choice of that
            /// window, kept for its next opening; no Preferences page shows it.
            save_mesh_side_by_side: bool = false;
            /// Save as mesh and the Send windows: the clearance last typed for threads modeled in the
            /// file (#24613), as typed. No Preferences page shows or resets it.
            save_mesh_thread_clearance: String = String::new();
            /// Save as mesh and the Send windows: a design's cosmetic threads are modeled in the file
            /// (#24613). Set in those windows, which show it for a design that has such threads, and
            /// kept for the next one; no Preferences page shows or resets it. Off (the default): the
            /// file shows them as the design does.
            save_mesh_threads: bool = false;
            /// Save as mesh: the Custom quality's last tolerance, in mm (#11654).
            save_mesh_tolerance: f64 = crate::dialogs_save_mesh::START_TOLERANCE;
            /// Send to App: the last app used (an app target's id).
            send_app: String = String::new();
            /// Send to Slicer: the format last sent to each slicer, by its key in the slicer list (`3mf`,
            /// `stl` or `step`). A slicer that is not in it starts from its own default, 3MF for most.
            send_formats: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
            /// Send to Slicer: the last slicer used (an installed slicer's id or a program path).
            send_slicer: String = String::new();
            /// A shape's shortcut (C, R, ...) starts the tool the menu lists it next to (#22247). A mode of
            /// the shape tools, set in the Sketch Palette's Feature Options while one runs and kept; no
            /// Preferences page shows or resets it. Off (the default): the key starts the family's tool
            /// used last, as before (#4308).
            shortcut_starts_listed_tool: bool = false;
            /// The 3-Point Arc's third point snaps to the arc tangent to the line or arc it starts or ends, or to the arc
            /// whose centre is on a sketch point, and the click adds the Tangent or Coincident constraint (#20719). A mode of the 3-Point Arc tool, set
            /// in the Sketch Palette while it runs and kept for the next time; no Preferences page shows or
            /// resets it. It also turns on that tool's Radius and Sweep boxes for the third point and the cross at
            /// the arc's centre. Off (the default): the tool is as it always was, its point snaps on the curve and
            /// shows only the pointer's coordinates.
            sketch_arc_tangent_snap: bool = false;
            /// The open sketch's degrees of freedom, in the Sketch Palette, the status bar and the Sketch
            /// Report, leave out those that move construction geometry only (#28954). Set in the Sketch
            /// Palette and kept for the next sketch; no Preferences page shows or resets it. Off (the
            /// default): they count everything the constraints leave free.
            sketch_dof_without_construction: bool = false;
            /// A new sketch starts with its Sketch Grid off (#28838): the choice made last in an open sketch,
            /// in the Sketch Palette or with the Display menu's Grid. Each sketch saves its own option, so one
            /// that is already there keeps it; no Preferences page shows or resets this. Off (the default): a
            /// new sketch shows its grid.
            sketch_grid_hidden: bool = false;
            /// Line's Infer constraints option in the Sketch Palette. Point snaps still connect
            /// the endpoints when it is off.
            sketch_infer_constraints: bool = true;
            /// While a sketch is edited, clicks, tool picks, snaps and Select Other in the view find only
            /// that sketch's own curves, points and profiles, and an origin axis that is its own x or y
            /// axis (#29459). Project, Intersect, Include 3D Geometry, Project To Surface, Intersection
            /// Curve and Repair Link still pick in the model, and so do dialogs. Set in the Sketch
            /// Palette and kept for the next sketch; no Preferences page shows or resets it. Off (the
            /// default): picks are as they always were.
            sketch_picks_inside_only: bool = false;
            /// The step, in millimetres, a sketch's points snap to instead of the drawn grid, whatever the
            /// zoom (#2604). Set in the Sketch Palette under More and kept for the next sketch; no
            /// Preferences page shows or resets it. Zero (the default): the step follows the drawn grid.
            sketch_snap_step_mm: f64 = 0.0;
            /// While drawing, a sketch point snaps to a shown point-cloud sample near the cursor, projected
            /// straight onto the sketch plane (#14352). A drawing mode, set in the Sketch Palette beside
            /// Snap while a sketch is open and kept for the next sketch; no Preferences page shows or
            /// resets it. The point keeps plain coordinates: moving, reloading or deleting the cloud
            /// leaves it where it is. Off (the default): clouds take no snap.
            sketch_snap_to_point_clouds: bool = false;
            /// The variant last started in each split tool family (Rectangle, Circle, Arc, Slot, Polygon, Line,
            /// Spline): the family's button and shortcut start it again (`sketch_families`).
            sketch_variants: crate::sketch_families::Choices = crate::sketch_families::Choices::default();
            /// Send to Slicer: the folder the file is kept in for each saved design (its path), asked for in
            /// the Send window (#18311). A design with no entry keeps it in the slicer folder; one that was
            /// never saved has none.
            slicer_copy_folders: std::collections::BTreeMap<String, String> = Default::default();
            /// Send to Slicer: a file kept in a folder is replaced each time, not numbered (#18311).
            slicer_copy_overwrite: bool = false;
            /// The line about sending again replacing the slicer's file has been shown.
            slicer_resend_hint_seen: bool = false;
            /// Send to Slicer: each body of a 3MF sent as an object of its own, not a placed component's
            /// bodies as one (#35939); the Send window's choice, kept for the next send.
            slicer_separate_objects: bool = false;
            /// The 3D mice read through smed (`smed V:P`) that are done taking over what was saved for them
            /// read directly (`space_mouse::adopt_direct_settings`): they have a calibration or button jobs of
            /// their own, carried over or set before, so a later reset of those stays a reset. Kept when settings
            /// are reset, like `space_mouse_offered`.
            #[serde(deserialize_with = "devices_that_read")]
            space_mouse_adopted: std::collections::BTreeSet<String> = Default::default();
            /// Per 3D mouse, what each of its buttons does, by number from 1, once the user has changed
            /// any of them; until then a measured device has its printed keys' jobs
            /// (`space_mouse::default_button_jobs`). Kept, like calibrations, when settings are reset.
            #[serde(deserialize_with = "button_jobs_that_read")]
            space_mouse_buttons: std::collections::BTreeMap<String, std::collections::BTreeMap<u8, crate::space_mouse::ButtonJob>> = Default::default();
            /// Per 3D mouse (`space_mouse::Input::device`), the calibration that puts its axes on
            /// 3Dconnexion's. A device without one is read as it reports. Page resets keep calibrations.
            #[serde(deserialize_with = "calibrations_that_read")]
            space_mouse_calibrations: std::collections::BTreeMap<String, solidcraft_space_mouse::Calibration> = Default::default();
            /// Per 3D mouse, what each button does when held past the device's long-press threshold, once the
            /// user has changed any; until then the measured defaults (`space_mouse::default_long_button_jobs`).
            /// A button without one does its short job. Only devices read through a driver that reports long
            /// presses (smed) have them. Kept like `space_mouse_buttons` when settings are reset.
            #[serde(deserialize_with = "button_jobs_that_read")]
            space_mouse_long_buttons: std::collections::BTreeMap<String, std::collections::BTreeMap<u8, crate::space_mouse::ButtonJob>> = Default::default();
            /// The 3D mice (`space_mouse::Input::device`) whose calibration has been offered and dismissed, so
            /// the offer (`space_mouse_offer`) is made once per device. A saved entry that is not text is dropped.
            /// Kept when settings are reset, like the calibrations and button mappings it goes with: resetting
            /// the page would otherwise bring the offer back for every device.
            #[serde(deserialize_with = "devices_that_read")]
            space_mouse_offered: std::collections::BTreeSet<String> = Default::default();
            /// Oldest-first bounded file answers; resetting settings preserves user history.
            stand_up_answers: crate::stand_up::Answers = Default::default();
            /// Saved custom thread sizes, offered under the Custom series of the Thread and Hole dialogs
            /// of every design in this profile (#6134). No page reset discards this user-authored library.
            thread_sizes: crate::thread_sizes::Library = crate::thread_sizes::Library::default();
            /// The user has set touchscreen navigation themselves (in Preferences, or another way
            /// that changed it). Until they have, the first pen turns it on (`pencil::pen_turns_on_touch`),
            /// so fingers move the view on a device with a pen; once they have, their choice stays.
            /// Settings loaded from another tab or an older build are not a change made here.
            touchscreen_navigation_set_by_user: bool = false;
            /// Remember the opt-in from the Trace Region card. Off keeps Alt-wheel for camera zoom.
            trace_tolerance_wheel: bool = false;
            /// When the last update check ran, and the versions skipped or put off (`update::Memo`).
            update: crate::update::Memo = crate::update::Memo::default();
            /// URDF export writes motion links as `<mimic>`. Default false: each joint is free, as
            /// before; the options dialog remembers the last choice.
            urdf_mimic: bool = false;
            /// Export URDF with Options writes the meshes where the mesh prefix points, making its
            /// folder. Default false: next to the URDF whatever the prefix says; the options dialog
            /// remembers the last choice.
            urdf_place_meshes: bool = false;
            /// Share anonymous usage statistics (docs/privacy.md, `usage_stats`): on unless the person,
            /// the environment or the organization turns them off. A build without the `usage-stats`
            /// feature keeps the value and does nothing with it.
            usage_statistics: bool = true;
            /// The side of the navigation bar a command's value box is docked to (#25568): "left",
            /// "right" or "inward" (above a bar at the bottom, below one at the top); empty: not docked,
            /// the box opens by its handle. Set by dropping the box near the bar or away from it; no
            /// Preferences page shows or resets it, like a panel's place.
            value_box_dock: String = String::new();
            /// A small dot at every vertex wherever edges are drawn (#7834). Off by default: the viewport
            /// draws edges only, as it always has.
            vertex_markers: bool = false;
            /// Hidden edges in the current-view DXF export (false: omit, true: dashed).
            view_dxf_dashed: bool = false;
            /// Model-space chord tolerance for current-view DXF curves, in millimetres.
            view_dxf_tolerance: f64 = 0.01;
            /// Where the current-view DXF drawing puts its 0,0: "target" (the point the camera looks
            /// at) or "origin" (the model's origin as seen from the camera).
            view_dxf_zero: String = "target".into();
            /// Named, app-wide arrangements of design windows.
            view_window_setups: BTreeMap<String, serde_json::Value> = BTreeMap::new();
            /// The metal last picked or typed for a new weld-on part, saved at OK; empty: none yet, each kind opens with its
            /// own default, as does a kind that does not come in it. No Preferences page shows or resets it.
            weld_part_material: String = String::new();
            /// For a metal typed by name, the listed one it takes its density and look from.
            weld_part_material_like: String = String::new();
            /// The last new weld-on part was placed without its weld symbol, so the next one is too. Set by the box in its
            /// panel, saved at OK; no Preferences page shows or resets it. Off (the default): each weld has its symbol.
            weld_part_no_symbol: bool = false;
            /// Personal weld presets, shared by every design in this profile.
            /// No page reset discards this user-authored library.
            weld_presets: crate::dialogs_weld::presets::Library = crate::dialogs_weld::presets::Library::default();
        }
    };
}
