---
name: solidcraft-ui
description: "Use when adding or changing a SolidCraft dialog, panel, menu, overlay, canvas, camera input, slider, icon or colour in crates/ui-egui. Covers the single UI container, the UI kit, navigation::handle, theme tokens, command icons and UI scenarios."
---

# Dialogs and UI

Read engine state. Use `app.run(id, params)` or `app.start(id)`. Dialogs supply command parameters (`.agents/skills/solidcraft-commands/SKILL.md`). Controls: `docs/ui-kit.md`.

## One outer container
- All panels, floating sheets, menus, overlays and platform UI windows use `ui_kit::Container`, directly or through `Panel`, `Window`, `Confirm` and `Menu`. Declare the semantic `Surface`; workspace panels use its shared layout policy and chrome.
- System and report windows use `ui_kit::Window`; its low-level host builder is kit-private.
- Do not construct raw egui hosts, outer popup or window frames, or shadows in feature modules.
- Use `ui_kit::BackingTooltipExt` for themed tooltips and blur. Raw `on_hover_*` and `show_tooltip_*` calls stay in the kit. Internal egui tooltips for clipped labels are exempt.
- `cargo xtask ui-containers` checks source and examples in all current and future crates and apps, recursively, for raw hosts and raw tooltip calls. It runs in the fast repository CI job and in `cargo xtask ci`, with no caller allowances. The inventory and the legitimate content and native exceptions are in `docs/ui-container-audit.md`.

## Controls and colour
- Colours, typography, dimensions and spacing come from `theme::Tokens` (`crates/ui-egui/src/theme.rs`). No literal colours in feature code.
- Sliders only through `ui_kit::slider`. Form rows use `row`, `expr_row`, `text_row`, `choice_row` and `count_row` from `crate::ui_kit` (`crates/ui-kit/src/`).
- File previews: only `ui_kit::file_preview` (`docs/ui-kit.md`).
- Confirmations use `ui_kit::Confirm`; the old `Prompt` element is gone.

## One set of camera controls
Every page or canvas with a camera (viewport, Render preview, a flat pattern or drawing page) calls `navigation::handle` (`crates/ui-egui/src/navigation.rs`) with its `NavCaps` (orbit off for flat 2D pages). Never hand-roll camera input from drags, the wheel or pinch; `hand_rolled_camera_input_is_rejected` fails if a page does.

## Icons
Command icons are original SVG masters compiled by the look crate (`crates/look/src/icons.rs`). Read `assets/AGENTS.md`, `crates/look/icons/AGENTS.md` and `crates/look/icons/STYLE_GUIDE.md` first, add the ATTRIBUTION.md row, and run `cargo xtask icons` and `cargo xtask assets`. See `.agents/skills/solidcraft-ground-rules/SKILL.md`.

## Text
Follow [UI wording](../../../docs/localization.md#english-ui-text-by-role). Hover help explains what a control changes.
Every label, tooltip and message goes through the catalogs: `.agents/skills/solidcraft-ui-text/SKILL.md`. A new behaviour that is on by default: `.agents/skills/solidcraft-preferences/SKILL.md`.

## Drawing workspace
Follow `docs/design/drawing-ui/README.md` and `docs/design/drawing-ui/decisions.md` for layout, ribbon, panel footers and state words. Cite the boards and decision numbers in the PR; explain deviations.

## Look at the result
Run the app, drive it and read the screenshot: `.agents/skills/solidcraft-agent-tools/SKILL.md`. A UI scenario (`crates/ui-egui/tests/scenarios/*.json`) covers the clicks; see `.agents/skills/solidcraft-tests/SKILL.md`. Work that takes long must not block the window: `.agents/skills/solidcraft-performance/SKILL.md`.
