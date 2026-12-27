{
  "format": "solidcraft/100",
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
      "base": [12.133744598689356, 23.549211874633166, 0.05],
      "axis": [0.0, 0.0, 1.0],
      "radius": "3.3759864456074125",
      "height": "9.903716439555943",
      "operation": "new_body"
    },
    {
      "id": 3,
      "name": "C0",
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
      "base": [20.060630464299553, 24.749728662288877, -1.0],
      "axis": [0.0, 0.0, 1.0],
      "radius": "5.44129231034202",
      "height": "30",
      "operation": "new_body"
    },
    {
      "id": 5,
      "name": "C1",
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
      "name": "Cylinder3",
      "suppressed": false,
      "body_names": [
        "T2"
      ],
      "requested_body_names": [
        "T2"
      ],
      "param_names": [
        "d8",
        "d9"
      ],
      "type": "cylinder",
      "base": [14.417859402859143, 29.85235783517573, 5.8233699693578584],
      "axis": [0.0, 0.0, 1.0],
      "radius": "3.859630017829442",
      "height": "30",
      "operation": "new_body"
    },
    {
      "id": 7,
      "name": "C2",
      "suppressed": false,
      "name_kept_by": [],
      "type": "combine",
      "target": "A",
      "tools": [
        "T2"
      ],
      "operation": "cut",
      "keep_tools": false
    },
    {
      "id": 8,
      "name": "Fillet1",
      "suppressed": false,
      "param_names": [
        "d10"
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
      "id": 9,
      "name": "Shell1",
      "suppressed": false,
      "param_names": [
        "d11"
      ],
      "face_names": [
        "F1:-z"
      ],
      "type": "shell",
      "faces": [
        [2.0, 38.0, 0.0]
      ],
      "thickness": "0.8",
      "body": "A"
    },
    {
      "id": 10,
      "name": "OffsetFace1",
      "suppressed": false,
      "param_names": [
        "d12"
      ],
      "face_names": [
        "F9:inner(F4:side)#[F9:inner(F2:top)]"
      ],
      "type": "offset_face",
      "faces": [
        [21.801125239885973, 18.756031335989285, 0.600134736386047]
      ],
      "distance": "0.07",
      "body": "A"
    }
  ],
  "next_id": 11,
  "next_component_color_index": 0
}