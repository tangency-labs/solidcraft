{
  "format": "solidcraft/98",
  "name": "Untitled",
  "units": "mm",
  "params": [],
  "features": [
    {
      "id": 1,
      "name": "S",
      "suppressed": false,
      "type": "sketch",
      "plane": {
        "type": "custom",
        "plane": {
          "origin": [100000.0, 0.0, 0.0],
          "x_dir": [1.0, 0.0, 0.0],
          "y_dir": [0.0, 0.0, -1.0]
        }
      },
      "sketch": {
        "points": [
          {
            "id": "origin",
            "pos": [0.0, 0.0],
            "fixed": true
          },
          {
            "id": "l1.start",
            "pos": [0.0005, 0.0],
            "fixed": false
          },
          {
            "id": "l1.end",
            "pos": [5.0005, 0.0],
            "fixed": false
          },
          {
            "id": "l2.end",
            "pos": [5.0005, -6.8],
            "fixed": false
          },
          {
            "id": "l3.end",
            "pos": [0.0005, -6.8],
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
        "constraints": [],
        "counters": {
          "l": 4
        }
      }
    },
    {
      "id": 2,
      "name": "Revolve1",
      "suppressed": false,
      "body_names": [
        "A"
      ],
      "requested_body_names": [
        "A"
      ],
      "param_names": [
        "d1"
      ],
      "type": "revolve",
      "sketch": 1,
      "profiles": {
        "type": "all"
      },
      "axis": {
        "type": "line",
        "origin": [100000.0, 0.0, 0.0],
        "dir": [0.0, 0.0, 1.0]
      },
      "angle": "360 deg",
      "operation": "new_body",
      "convention": "sketch_normal",
      "join_profile_arcs": true,
      "join_profile_curves": true
    }
  ],
  "next_id": 3,
  "next_component_color_index": 0
}