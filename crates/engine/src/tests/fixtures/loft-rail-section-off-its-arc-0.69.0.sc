{
  "format": "solidcraft/98",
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
        "type": "custom",
        "plane": {
          "origin": [0.0, 0.0, 0.0],
          "x_dir": [1.0, 0.0, 0.0],
          "y_dir": [0.0, 1.0, 0.0]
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
            "id": "c1.center",
            "pos": [0.0, 0.0],
            "fixed": false
          }
        ],
        "curves": [
          {
            "id": "c1",
            "type": "circle",
            "c": 1,
            "r": 48.0,
            "construction": false
          }
        ],
        "constraints": [
          {
            "id": "k1",
            "type": "coincident",
            "p": 0,
            "q": 1
          }
        ],
        "counters": {
          "c": 1,
          "k": 1
        }
      }
    },
    {
      "id": 2,
      "name": "Mid",
      "suppressed": false,
      "type": "sketch",
      "plane": {
        "type": "custom",
        "plane": {
          "origin": [0.0, 0.0, 85.699],
          "x_dir": [1.0, 0.0, 0.0],
          "y_dir": [0.0, 1.0, 0.0]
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
            "id": "c1.center",
            "pos": [0.0, 0.0],
            "fixed": false
          }
        ],
        "curves": [
          {
            "id": "c1",
            "type": "circle",
            "c": 1,
            "r": 41.9644241104616,
            "construction": false
          }
        ],
        "constraints": [
          {
            "id": "k1",
            "type": "coincident",
            "p": 0,
            "q": 1
          }
        ],
        "counters": {
          "c": 1,
          "k": 1
        }
      }
    },
    {
      "id": 3,
      "name": "Top",
      "suppressed": false,
      "type": "sketch",
      "plane": {
        "type": "custom",
        "plane": {
          "origin": [0.0, 0.0, 100.0],
          "x_dir": [1.0, 0.0, 0.0],
          "y_dir": [0.0, 1.0, 0.0]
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
            "id": "c1.center",
            "pos": [0.0, 0.0],
            "fixed": false
          }
        ],
        "curves": [
          {
            "id": "c1",
            "type": "circle",
            "c": 1,
            "r": 48.0,
            "construction": false
          }
        ],
        "constraints": [
          {
            "id": "k1",
            "type": "coincident",
            "p": 0,
            "q": 1
          }
        ],
        "counters": {
          "c": 1,
          "k": 1
        }
      }
    },
    {
      "id": 4,
      "name": "Rail",
      "suppressed": false,
      "type": "sketch",
      "plane": {
        "type": "origin",
        "name": "XZ"
      },
      "sketch": {
        "points": [
          {
            "id": "origin",
            "pos": [0.0, 0.0],
            "fixed": true
          },
          {
            "id": "arc.center",
            "pos": [146.16666666666666, -50.0],
            "fixed": false
          },
          {
            "id": "arc.start",
            "pos": [48.0, 0.0],
            "fixed": false
          },
          {
            "id": "arc.end",
            "pos": [48.0, -100.0],
            "fixed": false
          }
        ],
        "curves": [
          {
            "id": "arc",
            "type": "arc",
            "c": 1,
            "a": 2,
            "b": 3,
            "construction": false
          }
        ],
        "constraints": [],
        "counters": {}
      }
    },
    {
      "id": 5,
      "name": "Loft1",
      "suppressed": false,
      "body_names": [
        "B"
      ],
      "requested_body_names": [
        "B"
      ],
      "type": "loft",
      "sections": [
        {
          "sketch": 1,
          "profiles": {
            "type": "all"
          }
        },
        {
          "sketch": 2,
          "profiles": {
            "type": "all"
          }
        },
        {
          "sketch": 3,
          "profiles": {
            "type": "all"
          }
        }
      ],
      "operation": "new_body",
      "rails": [
        {
          "sketch": 4,
          "curves": [
            "arc"
          ]
        }
      ],
      "rail_fit": "stretch"
    }
  ],
  "next_id": 6,
  "next_component_color_index": 0
}