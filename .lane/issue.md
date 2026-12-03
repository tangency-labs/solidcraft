With an importer plugin installed that reads a format (for example a plugin whose importer claims `.sldprt`), **Insert Part** (`file.insert_step`) still refuses that file:

> only STEP, IGES, FreeCAD and Rhino files (.step, .stp, .igs, .iges, .fcstd, .3dm) can be inserted

The refusal is the extension check at the top of `insert_step` (`crates/engine/src/cmd/file.rs:1372-1374` on v0.54.1): `solidcraft_io::is_step_path` lists only the built-in readers and never asks the installed importers.

**Insert Design** (`component.insert_design`) already accepts the same file: its `path` is "a .sc design, or a file an installed importer plugin reads" (`crates/engine/src/cmd/component_link.rs:74`), and `insert_importer` (`component_link.rs:3174`) finds the importer through `plugin::importer_for` / `slot_for` (`crates/engine/src/plugin/import.rs:120-140`), which picks the installed, enabled importer that claims the extension. So a user who reaches for Insert Part, the usual way to bring another program's part into a design, is told the file can't be inserted, while another command would insert it.

Steps:
1. Install an importer plugin that claims an extension SolidCraft doesn't read itself.
2. In a design, run Insert Part and pick such a file.
3. The command refuses it with the message above. Insert Design with the same file works.

Expected: Insert Part inserts a file an installed importer plugin claims, through that importer, the same way Insert Design does; or, at the least, its refusal names Insert Design when an importer claims the file, and its file dialog doesn't offer files it then refuses.
