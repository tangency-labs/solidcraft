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
            "pos": [2000.0, 0.0],
            "fixed": false
          },
          {
            "id": "p3",
            "pos": [2000.0, 2000.0],
            "fixed": false
          },
          {
            "id": "p4",
            "pos": [0.0, 2000.0],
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
      "name": "Patch1",
      "suppressed": false,
      "body_names": [
        "Sheet"
      ],
      "requested_body_names": [
        "Sheet"
      ],
      "type": "patch",
      "sketch": 1,
      "profiles": {
        "type": "all"
      }
    },
    {
      "id": 3,
      "name": "RuledSurface1",
      "suppressed": false,
      "body_names": [
        "Strip"
      ],
      "requested_body_names": [
        "Strip"
      ],
      "param_names": [
        "d1",
        "d2"
      ],
      "type": "surface_ruled",
      "body": "Sheet",
      "edges": [
        [2000.0, 1000.0, 0.0],
        [1000.0, 2000.0, 0.0]
      ],
      "distance": "9",
      "mode": "angle",
      "angle": "60",
      "corners": "round",
      "stays_surface": true
    },
    {
      "id": 4,
      "name": "Trim1",
      "suppressed": false,
      "type": "surface_trim",
      "body": "Strip",
      "plane": {
        "type": "custom",
        "plane": {
          "origin": [0.0, 0.0, 4.0],
          "x_dir": [1.0, 0.0, 0.0],
          "y_dir": [0.0, 1.0, 0.0]
        }
      },
      "keep": [2000.01, 1000.0, 0.0057735],
      "keep_more": [
        [1000.0, 2000.01, 0.0057735]
      ]
    }
  ],
  "next_id": 5,
  "next_component_color_index": 0
}