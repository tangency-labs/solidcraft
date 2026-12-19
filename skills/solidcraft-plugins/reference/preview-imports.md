# Live preview imports

A command entry's preview edits a disposable scratch design. With the approved `file`
command group it can use `component.insert_design`, `file.insert_step`, `file.insert_mesh`,
`file.insert_gerber`, `sketch.insert_dxf`, `sketch.insert_svg`, `canvas.insert`,
`pointcloud.insert`, and `parts.insert`. File paths must remain inside approved read
folders under the existing manifest and folder checks. Preview cannot write files or
run other grouped commands; a write grant does not change this. `plugin.preview` lets
an entry omit expensive detail. New folder consent is unavailable during preview.
