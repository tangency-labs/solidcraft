{
  "format": "solidcraft/99",
  "name": "Untitled",
  "units": "mm",
  "params": [],
  "features": [
    {
      "id": 1,
      "name": "Base",
      "suppressed": false,
      "type": "sketch",
      "plane": {
        "type": "origin",
        "name": "XY"
      },
      "sketch": {
        "points": [
          {
            "id": "origin",
            "pos": [0.0, 0.0],
            "fixed": true
          },
          {
            "id": "p1",
            "pos": [0.0, 0.0],
            "fixed": false
          },
          {
            "id": "p2",
            "pos": [100.0, 0.0],
            "fixed": false
          },
          {
            "id": "p3",
            "pos": [100.0, 60.0],
            "fixed": false
          },
          {
            "id": "p4",
            "pos": [0.0, 60.0],
            "fixed": false
          }
        ],
        "curves": [
          {
            "id": "l1",
            "type": "line",
            "a": 1,
            "b": 2,
            "construction": false
          },
          {
            "id": "l2",
            "type": "line",
            "a": 2,
            "b": 3,
            "construction": false
          },
          {
            "id": "l3",
            "type": "line",
            "a": 3,
            "b": 4,
            "construction": false
          },
          {
            "id": "l4",
            "type": "line",
            "a": 4,
            "b": 1,
            "construction": false
          }
        ],
        "constraints": [
          {
            "id": "k1",
            "type": "horizontal",
            "l": 0
          },
          {
            "id": "k2",
            "type": "horizontal",
            "l": 2
          },
          {
            "id": "k3",
            "type": "vertical",
            "l": 1
          },
          {
            "id": "k4",
            "type": "vertical",
            "l": 3
          },
          {
            "id": "k5",
            "type": "coincident",
            "p": 0,
            "q": 1
          }
        ],
        "counters": {
          "k": 5,
          "l": 4,
          "p": 4
        }
      }
    },
    {
      "id": 2,
      "name": "BaseFlange1",
      "suppressed": false,
      "body_names": [
        "Body1"
      ],
      "type": "sheet_base",
      "sketch": 1,
      "profiles": {
        "type": "all"
      }
    },
    {
      "id": 3,
      "name": "EdgeFlange1",
      "suppressed": false,
      "param_names": [
        "d1",
        "d2"
      ],
      "edge_names": [
        "F2:side:l1|F2:top"
      ],
      "type": "sheet_flange",
      "edges": [
        [50.0, 0.0, 2.0]
      ],
      "height": "30",
      "angle": "90 deg",
      "position": "inside"
    },
    {
      "id": 4,
      "name": "Cylinder1",
      "suppressed": false,
      "param_names": [
        "d3",
        "d4"
      ],
      "name_kept_by": [],
      "type": "cylinder",
      "base": [50.0, 0.0, -10.0],
      "axis": [0.0, 0.0, 1.0],
      "radius": "5",
      "height": "20",
      "operation": "cut"
    }
  ],
  "next_id": 5,
  "reserved_body_names": [
    "Body1"
  ],
  "next_component_color_index": 0,
  "sheet": {
    "rules": [
      {
        "name": "Q",
        "thickness": "2 mm",
        "k_factor": "0.44",
        "bend_radius": "1.5 mm",
        "relief_width": "Thickness",
        "relief_depth": "Thickness * 0.5",
        "corner_relief": "Thickness * 4.0",
        "corner_relief_shape": "notch",
        "hem_gap": "0.01 mm",
        "gap": "0.5 mm"
      }
    ],
    "active": "Q"
  }
}