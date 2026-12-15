# Exporters

Exporter byte calls may list `sheet.flat_pattern`, `sheet.export_dxf` and
`file.export_step` in `runtime.commands`, without file permissions. Inside an exporter,
these calls only return data: flat-pattern inspection adds no feature; DXF returns `dxf`;
STEP returns `step` (UTF-8 STEP text), with `bytes` and warnings. Parse the command's JSON
reply and return the selected string's UTF-8 bytes from `export-file`.
For a cutting outline use `sheet.export_dxf` with
`{"units":"inches","bend_lines":false}`. STEP accepts the existing `bodies`,
`face_names`, `pmi` and `stamp` options. Omit `path` entirely; file paths are refused,
and a DXF `profile` must be an inline object. No external files are accessible.
These variants apply only inside exporters: design-changing commands remain forbidden,
and ordinary export commands keep their file permissions.
