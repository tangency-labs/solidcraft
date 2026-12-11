---
name: solidcraft-ui
description: "Use when adding or changing a SolidCraft dialog, panel, menu, overlay, canvas, camera input, slider, icon or colour in crates/ui-egui. Covers the single UI container, the UI kit, navigation::handle, theme tokens, command icons and UI scenarios."
---

# Dialogs and UI

The UI is thin: it reads engine state and acts through `app.run(id, params)` or `app.start(id)`. A dialog is a form that builds the parameters of a command (`.agents/skills/solidcraft-commands/SKILL.md`). The full control list is `docs/ui-kit.md`.

## One outer container
- All panels, floating sheets, menus, overlays and platform UI windows use `ui_kit::Container`, directly or through `Panel`, `Window`, `Confirm` and `Menu`. Declare the semantic `Surface`; workspace panels use its shared layout policy and chrome.
- System and report windows use `ui_kit::Window`; its low-level host builder is kit-private.
- Do not construct raw egui hosts, outer popup or window frames, or shadows in feature modules.
- Tooltips go through `ui_kit::BackingTooltipExt` (`backing_on_hover_text` and friends), which gives them the themed backing and blur; egui's own `on_hover_*` and `show_tooltip_*` methods are not called outside the kit. A tooltip egui draws inside its own widget (an elided label) is outside this rule.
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
Every label, tooltip and message goes through the catalogs: `.agents/skills/solidcraft-ui-text/SKILL.md`. A new behaviour that is on by default: `.agents/skills/solidcraft-preferences/SKILL.md`.

## Drawing workspace
Follow `docs/design/drawing-ui/README.md` and `docs/design/drawing-ui/decisions.md` for layout, ribbon, panel footers and state words. Cite the boards and decision numbers in the PR; explain deviations.

## Start-page samples
A built-in sample is a command script in `crates/engine/src/sample.rs` plus its card picture in `assets/samples/exports/<n>.png`, listed in `SAMPLE_PICTURES` (`crates/ui-egui/src/home.rs`). Never draw or resize the picture by hand: SolidCraft's own renderer makes it with `home::tests::regenerate_sample_thumbnails` (the command is in `assets/samples/README.md`). A card picture is a 512 x 384 PNG of at most 512 KiB, the same rule as a design's portable picture (`docs/design-container.md`, "Portable thumbnail"). A picture that breaks it shows a placeholder cube and logs a warning with the reason; `shipped_sample_pictures_are_bounded_and_match_the_current_scripts` fails naming the sample and the size it found.

## Look at the result
Run the app, drive it and read the screenshot: `.agents/skills/solidcraft-agent-tools/SKILL.md`. A UI scenario (`crates/ui-egui/tests/scenarios/*.json`) covers the clicks; see `.agents/skills/solidcraft-tests/SKILL.md`. Work that takes long must not block the window: `.agents/skills/solidcraft-performance/SKILL.md`.
