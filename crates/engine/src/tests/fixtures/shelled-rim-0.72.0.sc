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
      "name": "Box2",
      "suppressed": false,
      "body_names": [
        "T0"
      ],
      "requested_body_names": [
        "T0"
      ],
      "param_names": [
        "d4",
        "d5",
        "d6"
      ],
      "type": "box",
      "corner": [8.74, 20.0, 0.05],
      "length": "6.62",
      "width": "6.62",
      "height": "8.59",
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
      "name": "Cylinder1",
      "suppressed": false,
      "body_names": [
        "T1"
      ],
      "requested_body_names": [
        "T1"
      ],
      "param_names": [
        "d7",
        "d8"
      ],
      "type": "cylinder",
      "base": [21.22, 24.27, -1.0],
      "axis": [0.0, 0.0, 1.0],
      "radius": "4.28",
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
        "d9"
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
        "d10"
      ],
      "face_names": [
        "F1:-z"
      ],
      "type": "shell",
      "faces": [
        [1.5, 1.5, 0.0]
      ],
      "thickness": "1",
      "body": "A"
    },
    {
      "id": 8,
      "name": "Fillet2",
      "suppressed": false,
      "param_names": [
        "d11"
      ],
      "edge_refs": [
        {
          "dir": [0.0, 1.0, 0.0],
          "min": [0.0, 0.0, -4.440892098500626e-16],
          "max": [40.0, 40.0, 20.0]
        }
      ],
      "edge_names": [
        "F1:-x#[F4:side,F7:inner(F2:+x),F7:inner(F2:+y),F7:inner(F2:-x),F7:inner(F2:-y),F7:inner(F4:side)]|F7:inner(F2:-x)"
      ],
      "type": "fillet",
      "edges": [
        [7.74, 21.07224215054389, 0.0]
      ],
      "radius": "0.1",
      "body": "A",
      "turn": "auto",
      "overflow": "keep_edges"
    }
  ],
  "next_id": 9,
  "next_component_color_index": 0
}