{
  "format": "solidcraft/104",
  "name": "Untitled",
  "units": "mm",
  "params": [],
  "features": [
    {
      "id": 1,
      "name": "S1",
      "suppressed": false,
      "type": "sketch",
      "plane": {
        "type": "origin",
        "name": "YZ"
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
          },
          {
            "id": "c2.center",
            "pos": [0.0, 0.0],
            "fixed": false
          }
        ],
        "curves": [
          {
            "id": "c1",
            "type": "circle",
            "c": 1,
            "r": 31.75,
            "construction": false
          },
          {
            "id": "c2",
            "type": "circle",
            "c": 2,
            "r": 12.7,
            "construction": false
          }
        ],
        "constraints": [
          {
            "id": "k1",
            "type": "coincident",
            "p": 0,
            "q": 1
          },
          {
            "id": "k2",
            "type": "coincident",
            "p": 0,
            "q": 2
          }
        ],
        "counters": {
          "c": 2,
          "k": 2
        }
      }
    },
    {
      "id": 2,
      "name": "Extrude1",
      "suppressed": false,
      "body_names": [
        "Ring"
      ],
      "requested_body_names": [
        "Ring"
      ],
      "param_names": [
        "d1"
      ],
      "type": "extrude",
      "sketch": 1,
      "profiles": {
        "type": "curves",
        "loops": [
          [
            "c1"
          ]
        ],
        "sides": [
          [
            {
              "curve": "c1",
              "side": "inside"
            }
          ]
        ],
        "holes": [
          [
            [
              "c2"
            ]
          ]
        ]
      },
      "extent": {
        "distance": "12.7",
        "convention": "total_distance",
        "direction": "positive"
      },
      "operation": "new_body"
    },
    {
      "id": 3,
      "name": "S2",
      "suppressed": false,
      "param_names": [
        "d2"
      ],
      "type": "sketch",
      "plane": {
        "type": "offset",
        "base": {
          "type": "origin",
          "name": "YZ"
        },
        "distance": "-9.525"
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
            "pos": [0.000015, 0.0],
            "fixed": false
          }
        ],
        "curves": [
          {
            "id": "c1",
            "type": "circle",
            "c": 1,
            "r": 12.7,
            "construction": false
          }
        ],
        "constraints": [],
        "counters": {
          "c": 1
        }
      }
    },
    {
      "id": 4,
      "name": "Extrude2",
      "suppressed": false,
      "body_names": [
        "Rod"
      ],
      "requested_body_names": [
        "Rod"
      ],
      "param_names": [
        "d3"
      ],
      "type": "extrude",
      "sketch": 3,
      "profiles": {
        "type": "all"
      },
      "extent": {
        "distance": "152.4",
        "convention": "total_distance",
        "direction": "positive"
      },
      "operation": "new_body"
    },
    {
      "id": 5,
      "name": "Combine1",
      "suppressed": false,
      "name_kept_by": [],
      "type": "combine",
      "target": "Ring",
      "tools": [
        "Rod"
      ],
      "operation": "join",
      "keep_tools": false
    }
  ],
  "next_id": 6,
  "next_component_color_index": 0
}