//! ECAD module workspace, ribbon tabs, tool panels and left WORKSPACE drawer panel.

use egui::{pos2, vec2, Color32, FontId, Rect, Sense};
use serde::{Deserialize, Serialize};

use crate::ribbon::{self, ButtonSize, GROUP_HEIGHT, ICON_GROUP_HEIGHT, TAB_ROW_HEIGHT};
use crate::toolbar::RibbonShape;
use crate::ui_kit::{self as kit, app_bar, Container, Surface};
use crate::SolveApp;
use solidcraft_theme::{TabAccent, Tokens};

/// Workspaces in the ECAD module (PCBCraft schematic, layout, library & manufacturing stages).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EcadWorkspace {
    #[default]
    Schematic,
    Board,
    Library,
    SymbolEditor,
    FootprintEditor,
    Manufacturing,
    Render,
    Simulate,
}

impl EcadWorkspace {
    pub const ALL: [EcadWorkspace; 8] = [
        EcadWorkspace::Schematic,
        EcadWorkspace::Board,
        EcadWorkspace::Library,
        EcadWorkspace::SymbolEditor,
        EcadWorkspace::FootprintEditor,
        EcadWorkspace::Manufacturing,
        EcadWorkspace::Render,
        EcadWorkspace::Simulate,
    ];

    pub fn label(self) -> &'static str {
        match self {
            EcadWorkspace::Schematic => "Schematic",
            EcadWorkspace::Board => "PCB Layout",
            EcadWorkspace::Library => "Parts Library",
            EcadWorkspace::SymbolEditor => "Symbol Editor",
            EcadWorkspace::FootprintEditor => "Footprint Editor",
            EcadWorkspace::Manufacturing => "Manufacturing",
            EcadWorkspace::Render => "3D Render",
            EcadWorkspace::Simulate => "Simulate",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            EcadWorkspace::Schematic => "Capture circuits, place symbols and connect pins",
            EcadWorkspace::Board => "Inspect footprint placements and linked schematic components",
            EcadWorkspace::Library => "Browse and manage native libraries",
            EcadWorkspace::SymbolEditor => "Author symbol definitions and pins",
            EcadWorkspace::FootprintEditor => "Author footprint definitions and pads",
            EcadWorkspace::Manufacturing => "Review Gerber layers and drill hits from a fabrication ZIP",
            EcadWorkspace::Render => "Inspect the PCB outline, thickness and drill holes",
            EcadWorkspace::Simulate => "Set up circuit models, analyses and waveform probes",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            EcadWorkspace::Schematic => "ecad.symbol",
            EcadWorkspace::Board => "ecad.footprint",
            EcadWorkspace::Library => "ecad.library",
            EcadWorkspace::SymbolEditor => "ecad.symbol",
            EcadWorkspace::FootprintEditor => "ecad.footprint",
            EcadWorkspace::Manufacturing => "ecad.gerbers",
            EcadWorkspace::Render => "ecad.render",
            EcadWorkspace::Simulate => "ecad.simulate",
        }
    }

    pub fn tabs(self) -> &'static [EcadTab] {
        match self {
            EcadWorkspace::Schematic => &[
                EcadTab::Capture,
                EcadTab::Sheets,
                EcadTab::Analyze,
                EcadTab::Libraries,
                EcadTab::View,
            ],
            EcadWorkspace::Board => &[
                EcadTab::Layout,
                EcadTab::Draw,
                EcadTab::Analyze,
                EcadTab::Manufacture,
                EcadTab::Libraries,
                EcadTab::View,
            ],
            EcadWorkspace::Library => &[EcadTab::Manage, EcadTab::View],
            EcadWorkspace::SymbolEditor => &[EcadTab::Draw, EcadTab::Libraries, EcadTab::View],
            EcadWorkspace::FootprintEditor => &[EcadTab::Draw, EcadTab::Libraries, EcadTab::View],
            EcadWorkspace::Manufacturing => &[EcadTab::Review, EcadTab::View],
            EcadWorkspace::Render => &[EcadTab::View],
            EcadWorkspace::Simulate => &[EcadTab::Simulate, EcadTab::View],
        }
    }

    pub fn tabs_summary(self) -> &'static str {
        match self {
            EcadWorkspace::Schematic => "Capture · Sheets · Analyze · Libraries · View",
            EcadWorkspace::Board => "Layout · Draw · Analyze · Manufacture · Libraries · View",
            EcadWorkspace::Library => "Manage · View",
            EcadWorkspace::SymbolEditor => "Draw · Libraries · View",
            EcadWorkspace::FootprintEditor => "Draw · Libraries · View",
            EcadWorkspace::Manufacturing => "Review · View",
            EcadWorkspace::Render => "View",
            EcadWorkspace::Simulate => "Simulate · View",
        }
    }
}

/// Tabs in the ECAD module.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EcadTab {
    #[default]
    Capture,
    Layout,
    Draw,
    Sheets,
    Analyze,
    Manufacture,
    Libraries,
    View,
    Manage,
    Review,
    Simulate,
}

impl EcadTab {
    pub fn id(self) -> &'static str {
        match self {
            EcadTab::Capture => "capture",
            EcadTab::Layout => "layout",
            EcadTab::Draw => "draw",
            EcadTab::Sheets => "sheets",
            EcadTab::Analyze => "analyze",
            EcadTab::Manufacture => "manufacture",
            EcadTab::Libraries => "libraries",
            EcadTab::View => "view",
            EcadTab::Manage => "manage",
            EcadTab::Review => "review",
            EcadTab::Simulate => "simulate",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            EcadTab::Capture => "Capture",
            EcadTab::Layout => "Layout",
            EcadTab::Draw => "Draw",
            EcadTab::Sheets => "Sheets",
            EcadTab::Analyze => "Analyze",
            EcadTab::Manufacture => "Manufacture",
            EcadTab::Libraries => "Libraries",
            EcadTab::View => "View",
            EcadTab::Manage => "Manage",
            EcadTab::Review => "Review",
            EcadTab::Simulate => "Simulate",
        }
    }
}

/// A tool entry in the ECAD module ribbon.
#[derive(Clone, Copy, Debug)]
pub struct EcadTool {
    pub id: &'static str,
    pub label: &'static str,
    pub tab: EcadTab,
    pub panel: &'static str,
    pub tip: &'static str,
    pub icon: &'static str,
}

/// Active state for the ECAD module.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EcadState {
    pub workspace: EcadWorkspace,
    pub tab: EcadTab,
    pub drawer_open: bool,
    pub open_menu: Option<String>,
    pub active_tool: Option<String>,
}

impl Default for EcadState {
    fn default() -> Self {
        Self {
            workspace: EcadWorkspace::Schematic,
            tab: EcadTab::Capture,
            drawer_open: false,
            open_menu: None,
            active_tool: None,
        }
    }
}

pub static ECAD_TOOLS: &[EcadTool] = &[
    // ---- Capture Tab ----
    EcadTool { id: "ecad.symbol", label: "Symbol", tab: EcadTab::Capture, panel: "Place", tip: "Add schematic symbol (A)", icon: "ecad.symbol" },
    EcadTool { id: "ecad.ground", label: "Ground", tab: EcadTab::Capture, panel: "Place", tip: "Place ground power port", icon: "ecad.ground" },
    EcadTool { id: "ecad.text", label: "Text", tab: EcadTab::Capture, panel: "Place", tip: "Place schematic text (T)", icon: "ecad.text" },
    EcadTool { id: "ecad.wire", label: "Wire", tab: EcadTab::Capture, panel: "Connect", tip: "Draw wire (W)", icon: "ecad.wire" },
    EcadTool { id: "ecad.no_connect", label: "No Connect", tab: EcadTab::Capture, panel: "Connect", tip: "Mark unused pins or wire ends (Q)", icon: "ecad.no_connect" },
    EcadTool { id: "ecad.bus", label: "Bus", tab: EcadTab::Capture, panel: "Connect", tip: "Draw bus wires", icon: "ecad.bus" },
    EcadTool { id: "ecad.net_label", label: "Net Label", tab: EcadTab::Capture, panel: "Connect", tip: "Place net label (L)", icon: "ecad.net_label" },
    EcadTool { id: "ecad.sync", label: "Update PCB", tab: EcadTab::Capture, panel: "PCB", tip: "Update PCB layout from schematic", icon: "ecad.sync" },

    // ---- Sheets Tab ----
    EcadTool { id: "ecad.sheet", label: "New Sheet", tab: EcadTab::Sheets, panel: "Sheets", tip: "Create an independent sheet", icon: "ecad.sheet" },
    EcadTool { id: "ecad.subsheet", label: "Subsheet", tab: EcadTab::Sheets, panel: "Sheets", tip: "Place hierarchical sheet (S)", icon: "ecad.subsheet" },
    EcadTool { id: "ecad.hierarchical_label", label: "Hierarchical Label", tab: EcadTab::Sheets, panel: "Sheets", tip: "Place hierarchical label (H)", icon: "ecad.hierarchical_label" },

    // ---- Analyze Tab ----
    EcadTool { id: "ecad.erc", label: "ERC", tab: EcadTab::Analyze, panel: "Electrical", tip: "Electrical rule checking", icon: "ecad.erc" },
    EcadTool { id: "ecad.rules", label: "Rules", tab: EcadTab::Analyze, panel: "Electrical", tip: "Edit net classes, assignments and board rules", icon: "ecad.rules" },
    EcadTool { id: "ecad.annotate", label: "Annotate", tab: EcadTab::Analyze, panel: "Electrical", tip: "Annotate schematic references", icon: "ecad.annotate" },
    EcadTool { id: "ecad.components", label: "Fields", tab: EcadTab::Analyze, panel: "Reports", tip: "Review and edit component fields in a table", icon: "ecad.components" },
    EcadTool { id: "ecad.bom", label: "BOM", tab: EcadTab::Analyze, panel: "Reports", tip: "Generate bill of materials table", icon: "ecad.bom" },

    // ---- Layout Tab ----
    EcadTool { id: "ecad.footprint", label: "Footprint", tab: EcadTab::Layout, panel: "Place", tip: "Assign and place component footprints", icon: "ecad.footprint" },
    EcadTool { id: "ecad.zone", label: "Zone", tab: EcadTab::Layout, panel: "Place", tip: "Draw copper zone outlines", icon: "ecad.zone" },
    EcadTool { id: "ecad.track", label: "Track", tab: EcadTab::Layout, panel: "Route", tip: "Route copper tracks", icon: "ecad.track" },
    EcadTool { id: "ecad.via", label: "Via", tab: EcadTab::Layout, panel: "Route", tip: "Place layer transition via", icon: "ecad.via" },
    EcadTool { id: "ecad.unroute", label: "Unroute", tab: EcadTab::Layout, panel: "Route", tip: "Unroute selected tracks", icon: "ecad.unroute" },
    EcadTool { id: "ecad.teardrop", label: "Teardrop", tab: EcadTab::Layout, panel: "Route", tip: "Add teardrops to pad and via connections", icon: "ecad.teardrop" },
    EcadTool { id: "ecad.length_tuning", label: "Length Tuning", tab: EcadTab::Layout, panel: "Route", tip: "Tune track lengths and meanders", icon: "ecad.length_tuning" },
    EcadTool { id: "ecad.flip_layer", label: "Flip Layer", tab: EcadTab::Layout, panel: "Modify", tip: "Flip footprint to bottom layer", icon: "ecad.flip_layer" },
    EcadTool { id: "ecad.align_footprints", label: "Align Footprints", tab: EcadTab::Layout, panel: "Modify", tip: "Align or distribute selected footprints", icon: "ecad.align_footprints" },
    EcadTool { id: "ecad.merge_tracks", label: "Merge Tracks", tab: EcadTab::Layout, panel: "Modify", tip: "Merge collinear track segments", icon: "ecad.merge_tracks" },
    EcadTool { id: "ecad.board_materials", label: "Board Materials", tab: EcadTab::Layout, panel: "Board", tip: "Edit board stackup and layer materials", icon: "ecad.board_materials" },
    EcadTool { id: "ecad.net_classes", label: "Net Classes", tab: EcadTab::Layout, panel: "Board", tip: "Configure net clearance and width classes", icon: "ecad.net_classes" },
    EcadTool { id: "ecad.setup", label: "Setup", tab: EcadTab::Layout, panel: "Board", tip: "PCB design rules and grid setup", icon: "ecad.setup" },

    // ---- Manufacture Tab ----
    EcadTool { id: "ecad.gerbers", label: "Export Gerbers", tab: EcadTab::Manufacture, panel: "Fabrication", tip: "Export RS-274X Gerber layers", icon: "ecad.gerbers" },
    EcadTool { id: "ecad.drill", label: "Export Drill", tab: EcadTab::Manufacture, panel: "Fabrication", tip: "Export NC drill files", icon: "ecad.drill" },
    EcadTool { id: "ecad.pick_place", label: "Pick and Place", tab: EcadTab::Manufacture, panel: "Fabrication", tip: "Export component placement CSV", icon: "ecad.pick_place" },
    EcadTool { id: "ecad.manufacturing_review", label: "Review", tab: EcadTab::Manufacture, panel: "Fabrication", tip: "Review Gerber layers and drill hits from ZIP", icon: "ecad.manufacturing_review" },

    // ---- Libraries Tab ----
    EcadTool { id: "ecad.library", label: "Sources", tab: EcadTab::Libraries, panel: "Libraries", tip: "Manage native symbol and footprint library sources", icon: "ecad.library" },

    // ---- View Tab ----
    EcadTool { id: "ecad.cross_probe", label: "Cross-probe", tab: EcadTab::View, panel: "Inspect", tip: "Cross-probe between schematic and PCB layout", icon: "ecad.cross_probe" },
    EcadTool { id: "ecad.measure", label: "Measure", tab: EcadTab::View, panel: "Inspect", tip: "Measure clearance and distance", icon: "ecad.measure" },
];

/// Renders the WORKSPACE drawer popup anchored cleanly below the switcher button `ws_rect`.
pub(crate) fn render_ecad_workspace_drawer(app: &mut SolveApp, ui: &mut egui::Ui, ws_rect: Rect) {
    let t = Tokens::get();
    let is_dark = solidcraft_theme::is_dark();
    let accent_color = solidcraft_theme::TabAccent::current(ui.ctx()).color;

    let width = 360.0;
    let anchor_pos = pos2(ws_rect.left(), ws_rect.bottom() + 4.0);

    egui::Area::new(egui::Id::unique("ecad_workspace_drawer"))
        .order(egui::Order::Foreground)
        .fixed_pos(anchor_pos)
        .show(ui.ctx(), |ui| {
            let height = 520.0;
            let rect = Rect::from_min_size(anchor_pos, vec2(width, height));

            let frame_bg = if is_dark { Color32::from_rgb(24, 32, 42) } else { Color32::from_rgb(240, 244, 248) };
            let border_color = if is_dark { Color32::from_rgb(44, 58, 74) } else { Color32::from_rgb(215, 225, 235) };

            ui.painter().rect_filled(rect, 8.0, frame_bg);
            ui.painter().rect_stroke(rect, 8.0, egui::Stroke::new(1.0, border_color), egui::StrokeKind::Inside);

            let mut inner_ui = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(12.0)));
            inner_ui.vertical(|ui| {
                ui.label(egui::RichText::new("WORKSPACE").font(FontId::proportional(11.0)).strong().color(t.text_dim));
                ui.add_space(8.0);

                let current_ws = app.ui.ecad_state.workspace;

                egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                    for ws in EcadWorkspace::ALL {
                        let is_current = ws == current_ws;
                        let card_h = if ws == EcadWorkspace::Board || ws == EcadWorkspace::Schematic { 96.0 } else { 82.0 };
                        let (card_rect, response) = ui.allocate_exact_size(vec2(width - 32.0, card_h), Sense::click());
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
                            app.ui.ecad_state.workspace = ws;
                            app.ui.ecad_state.tab = ws.tabs()[0];
                            app.ui.ecad_state.drawer_open = false;
                        }

                        ui.add_space(6.0);
                    }
                });

                ui.add_space(8.0);
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                ui.set_max_width(width - 24.0);
                ui.label(
                    egui::RichText::new("Symbol and footprint definitions keep their own histories while schematic and PCB views share the project")
                        .font(FontId::proportional(11.0))
                        .color(t.text_dim),
                );
            });
        });
}

/// Main entry point for ECAD module ribbon & workspace header.
pub(crate) fn ecad_ribbon_contents(app: &mut SolveApp, ui: &mut egui::Ui, shape: RibbonShape) -> Option<bool> {
    // Install ECAD icons set into installed IconSet
    super::ecad_icons::install();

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
    let current_ws = app.ui.ecad_state.workspace;
    let switcher = app_bar::Switcher {
        name: current_ws.label(),
        caption: "Workspace",
        icon: current_ws.icon(),
        tip: "Change workspace",
        open: app.ui.ecad_state.drawer_open,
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
        app.ui.ecad_state.drawer_open = !app.ui.ecad_state.drawer_open;
    }

    // 2. Render Left WORKSPACE drawer popup anchored at switcher box `ws`
    if app.ui.ecad_state.drawer_open {
        render_ecad_workspace_drawer(app, ui, ws);
    }

    // 3. Ribbon Tab Row (top row of ribbon card)
    let tabs = current_ws.tabs();
    let current_tab = app.ui.ecad_state.tab;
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
            tab: "ecad_tab:",
            tab_rect: "ecad_tab_rect:",
            add: "ecad_tab_add",
            action: "ecad_tab_action:",
        },
    };

    let row_rect = Rect::from_min_max(pos2(ribbon_left, r.top()), pos2(r.right(), r.top() + TAB_ROW_HEIGHT));
    let tabs_out = ribbon::tabs(ui, &row, row_rect);

    for action in tabs_out.actions {
        if let ribbon::TabAction::Select { index, .. } = action
            && let Some(&tab) = tabs.get(index)
        {
            app.ui.ecad_state.tab = tab;
        }
    }

    // 4. Ribbon Panels and Tool Buttons for Active Tab
    let active_tab = app.ui.ecad_state.tab;
    let tools_for_tab: Vec<&EcadTool> = ECAD_TOOLS.iter().filter(|tool| tool.tab == active_tab).collect();

    let mut panels_map: Vec<(&'static str, Vec<&EcadTool>)> = Vec::new();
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

            let is_open = app.ui.ecad_state.open_menu.as_deref() == Some(*panel_name);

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
                        pressed: app.ui.ecad_state.active_tool.as_deref() == Some(tool.id),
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
        button: &["ecad_ribbon:"],
        button_rect: "ecad_ribbon_rect:",
        split: "ecad_ribbon_split:",
        cell: &["ecad_ribbon_cell:"],
        collapsed: "ecad_ribbon_collapsed:",
        section: "ecad_ribbon_section:",
        section_target: "ecad_ribbon_section_rect:",
        group: "ecad_ribbon_group:",
        running: "ecad_ribbon_running:",
        reveal: "ecad_ribbon_reveal",
        more: "ecad_ribbon_more",
        more_row: "ecad_ribbon_more:",
        collapsed_count: "ecad_ribbon_collapsed_count",
        more_count: "ecad_ribbon_more_count",
        trimmed_count: "ecad_ribbon_trimmed_count",
        drag: "ecad_ribbon_drag",
        drag_remove: "ecad_ribbon_drag_remove",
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
                app.ui.ecad_state.active_tool = Some((*id).to_string());
                app.ui.ecad_state.open_menu = None;
            }
            ribbon::Action::Section { group } | ribbon::Action::Open { group } => {
                if let Some((panel_name, _)) = panels_map.get(*group) {
                    if app.ui.ecad_state.open_menu.as_deref() == Some(*panel_name) {
                        app.ui.ecad_state.open_menu = None;
                    } else {
                        app.ui.ecad_state.open_menu = Some((*panel_name).to_string());
                    }
                }
            }
            _ => {}
        }
    }

    // 6. Render Open Panel Dropdown Menu Popover
    if let Some(open_panel_name) = app.ui.ecad_state.open_menu.clone() {
        if let Some((group_idx, (_, tools))) = panels_map.iter().enumerate().find(|(_, (name, _))| *name == open_panel_name) {
            let group_out = out.groups.iter().find(|g| g.group == group_idx);
            let anchor_rect = group_out.map_or(Rect::NOTHING, |g| if g.collapsed { g.rect } else { g.label });

            if anchor_rect.is_positive() {
                let popup_pos = pos2(anchor_rect.left(), anchor_rect.bottom() + 4.0);
                let min_w = anchor_rect.width().max(160.0);

                egui::Area::new(egui::Id::unique(("ecad_panel_dropdown", open_panel_name.clone())))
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
                                    app.ui.ecad_state.active_tool = Some(tool.id.to_string());
                                    app.ui.ecad_state.open_menu = None;
                                }
                            }
                        });
                    });
            }
        }
    }

    None
}
