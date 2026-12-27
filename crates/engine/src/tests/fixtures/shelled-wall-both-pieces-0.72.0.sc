{
  "format": "solidcraft/101",
  "name": "Untitled",
  "units": "mm",
  "params": [],
  "features": [
    {
      "id": 1,
      "name": "Box1",
      "suppressed": false,
      "body_names": [
        "A"
      ],
      "requested_body_names": [
        "A"
      ],
      "param_names": [
        "d1",
        "d2",
        "d3"
      ],
      "type": "box",
      "corner": [0.0, 0.0, 0.0],
      "length": "40",
      "width": "40",
      "height": "20",
      "operation": "new_body"
    },
    {
      "id": 2,
      "name": "Cylinder1",
      "suppressed": false,
      "body_names": [
        "T0"
      ],
      "requested_body_names": [
        "T0"
      ],
      "param_names": [
        "d4",
        "d5"
      ],
      "type": "cylinder",
      "base": [13.16, 20.9, 0.05],
      "axis": [0.0, 0.0, 1.0],
      "radius": "4.25",
      "height": "11.93",
      "operation": "new_body"
    },
    {
      "id": 3,
      "name": "Combine1",
      "suppressed": false,
      "name_kept_by": [],
      "type": "combine",
      "target": "A",
      "tools": [
        "T0"
      ],
      "operation": "cut",
      "keep_tools": false
    },
    {
      "id": 4,
      "name": "Cylinder2",
      "suppressed": false,
      "body_names": [
        "T1"
      ],
      "requested_body_names": [
        "T1"
      ],
      "param_names": [
        "d6",
        "d7"
      ],
      "type": "cylinder",
      "base": [20.682, 13.645, -1.0],
      "axis": [0.0, 0.0, 1.0],
      "radius": "5.32",
      "height": "30",
      "operation": "new_body"
    },
    {
      "id": 5,
      "name": "Combine2",
      "suppressed": false,
      "name_kept_by": [],
      "type": "combine",
      "target": "A",
      "tools": [
        "T1"
      ],
      "operation": "cut",
      "keep_tools": false
    },
    {
      "id": 6,
      "name": "Fillet1",
      "suppressed": false,
      "param_names": [
        "d8"
      ],
      "edge_refs": [
        {
          "dir": [0.0, 0.0, 1.0],
          "min": [0.0, 0.0, 0.0],
          "max": [40.0, 40.0, 20.0]
        }
      ],
      "edge_names": [
        "F1:-x|F1:-y"
      ],
      "type": "fillet",
      "edges": [
        [0.0, 0.0, 10.0]
      ],
      "radius": "1",
      "body": "A",
      "turn": "auto",
      "overflow": "keep_edges"
    },
    {
      "id": 7,
      "name": "Shell1",
      "suppressed": false,
      "param_names": [
        "d9"
      ],
      "face_names": [
        "F1:-z"
      ],
      "type": "shell",
      "faces": [
        [38.0, 38.0, 0.0]
      ],
      "thickness": "0.5",
      "body": "A"
    },
    {
      "id": 8,
      "name": "OffsetFace1",
      "suppressed": false,
      "param_names": [
        "d10"
      ],
      "face_names": [
        "F7:inner(F2:side)",
        "F7:inner(F1:+z)#[F1:-z,F7:inner(F2:side),F7:inner(F2:top)]"
      ],
      "type": "offset_face",
      "faces": [
        [10.870178408369146, 25.06163634625866, 2.31],
        [17.824155107784872, 21.7989756006279, 0.7827004619170708]
      ],
      "distance": "-0.1",
      "body": "A"
    }
  ],
  "next_id": 9,
  "next_component_color_index": 0
}