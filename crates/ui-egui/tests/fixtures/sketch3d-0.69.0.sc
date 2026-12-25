{
  "format": "solidcraft/98",
  "name": "Untitled",
  "units": "mm",
  "params": [],
  "features": [
    {
      "id": 1,
      "name": "Sketch1",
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
          }
        ],
        "curves": [],
        "constraints": [],
        "wires": [
          {
            "id": "w1",
            "pts": [
              [0.0, 0.0, 0.0],
              [30.0, 0.0, 0.0]
            ],
            "space": "component",
            "fit": [
              [0.0, 0.0, 0.0],
              [30.0, 0.0, 0.0]
            ]
          },
          {
            "id": "w2",
            "pts": [
              [30.0, 0.0, 0.0],
              [30.0, 20.0, 15.0]
            ],
            "space": "component",
            "fit": [
              [30.0, 0.0, 0.0],
              [30.0, 20.0, 15.0]
            ]
          }
        ],
        "wire_constraints": [
          {
            "id": "k1",
            "type": "coincident",
            "a": {
              "wire": "w2",
              "index": 0
            },
            "b": {
              "wire": "w1",
              "index": 1
            }
          }
        ],
        "wires_joined": true,
        "counters": {
          "k": 1,
          "w": 2
        },
        "view": {
          "three_d": true
        }
      }
    },
    {
      "id": 2,
      "name": "Picked",
      "suppressed": false,
      "type": "sketch",
      "plane": {
        "type": "custom",
        "plane": {
          "origin": [0.0, 0.0, 25.0],
          "x_dir": [1.0, 0.0, 0.0],
          "y_dir": [-0.0, 0.0, 1.0]
        }
      },
      "sketch": {
        "points": [
          {
            "id": "origin",
            "pos": [0.0, 0.0],
            "fixed": true
          }
        ],
        "curves": [],
        "constraints": [],
        "wires": [
          {
            "id": "w1",
            "pts": [
              [-10.0, 0.0, 30.0],
              [-40.0, 0.0, 45.0]
            ],
            "space": "component",
            "fit": [
              [-10.0, 0.0, 30.0],
              [-40.0, 0.0, 45.0]
            ]
          }
        ],
        "wires_joined": true,
        "counters": {
          "w": 1
        },
        "view": {
          "three_d": true
        }
      }
    }
  ],
  "next_id": 3,
  "next_component_color_index": 0
}