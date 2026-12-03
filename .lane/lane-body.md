## Change

Insert Part now accepts files claimed by installed, enabled importer plugins and inserts them as linked components through Insert Design. The Insert Design picker sends claimed files directly to that command; toolbar and drop insertion keep the same engine routing.

STEP-only parameters and link: false are refused for importer files. Unsupported extensions explain that no installed importer reads them and suggest installing one from the Workshop. Built-in STEP readers retain their existing behavior. Input and output schemas describe the importer route.

Fixes #25987

Changes a default: no

## Validation

Added engine coverage comparing Insert Part and Insert Design body counts and importer link format, unsupported parameters, and missing-importer guidance. Added UI routing coverage using the existing importer fixture.

The requested buildq engine regression run queued (job 1796317860.572699-b16e4b28, three jobs ahead); results remain pending. The additional no-importer engine test and UI routing test remain for CI. Rust formatting was run using the standard toolchain path.

## Screenshots of the behavior (when observable)

Screenshots: none (command routing).

## Integration status

Started from the supplied fresh main worktree on fix-25987. No git or network operations performed, per lane instructions; upstream commit and PR status were not independently checked. Changes remain unstaged for the draft handoff. No integration conflicts encountered.

CI-FILTERS: solidcraft-engine insert_part_routes_an_importer_plugin_file_to_its_importer; solidcraft-engine insert_part_without_an_importer_explains_how_to_install_one; solidcraft-ui-egui insert_routing_uses_an_installed_importer
