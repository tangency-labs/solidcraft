# Name faces in a STEP export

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
