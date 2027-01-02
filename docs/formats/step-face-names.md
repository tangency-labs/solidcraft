# Name faces in a STEP export

Select the exterior faces of an air box, right-click, choose **Save Named Selection** and name it
`outer`. Under **File > Export > CAD & 2D > STEP options**, check **Export named selections as STEP face names**
and save. Each exterior face now has the name `outer`. Interior faces stay unnamed unless they
belong to another saved face selection. The current selection does not matter.

The usual **STEP** command and its shortcut still go straight to Save. The checkbox appears
only for designs with at least one selection made entirely of faces, and starts off
for each export. Checking it uses SolidCraft's writer and flattens assemblies,
keeping each body at its placed position. Mixed selections and groups of other items are ignored.
Update a selection with missing faces or resolve conflicting names before exporting.

For the same operation in a script, pass `"named_selections": true` — or a list of chosen face-only
selection names such as `"named_selections": ["outer", "inlet"]` when the design also keeps other
overlapping face selections (for example, separate CFD and FEA boundary sets) — to
`file.export_step`. With `bodies`, only faces on those bodies participate. An explicit `face_names`
entry for the same face must agree with the selection name. Face names require a flat export.
Combining `named_selections` (`true` or a list) with `"structure": "products"` or `"component"`
fails before writing the file.

## Name individual faces

Read the persistent face names of a body with `model.faces`. Supply the faces you want to label in `file.export_step`. For example, if an extrusion reports `F2:top` and `F2:bottom`, the following command gives both faces the same boundary name.

```json
{
  "command": "file.export_step",
  "params": {
    "path": "air.step",
    "bodies": ["Air"],
    "face_names": {"Air": {"F2:top": "outer", "F2:bottom": "outer"}}
  }
}
```

Each selected face keeps its geometry and receives its own `ADVANCED_FACE` record with the name `outer`. Other faces keep their empty STEP names. An unknown reference or a label containing a control character stops the export before the destination is written. Mesh bodies without face labels are skipped with a warning.

To name every face, add `"persistent_face_names": true`: each exported face that `face_names` leaves out is named by its persistent name, the one `model.faces` lists, so a mesher or a solver can find the same face again after the part is edited and exported once more. That holds for faces whose names follow the feature history. A body made by an operation that does not report its history yet, or an imported mesh, has names worked out from geometry, or `Body:face:k` by index. An edit upstream can move such a name to a different face, so check a solver's face assignments after editing a body like that. Where `face_names` names a face, its name wins, so `{"Air": {"F2:top": "inlet"}}` with `persistent_face_names` writes `inlet` on that face and the persistent name on every other.

```json
{
  "command": "file.export_step",
  "params": {"path": "air.step", "persistent_face_names": true}
}
```

A design with a single body, built in SolidCraft or imported, exports its named faces without `bodies`. For Netgen, list the placed bodies of an assembly in `bodies` to create a flat STEP file. Netgen 6.2.2607 preserved names in flat exports but dropped them in a hierarchical assembly. The names are supplied for this export. Save the command in a modeling script to reuse the same selection after changing dimensions.
