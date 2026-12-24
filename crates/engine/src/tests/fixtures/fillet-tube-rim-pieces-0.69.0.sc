{
  "format": "solidcraft/98",
  "name": "Untitled",
  "units": "mm",
  "params": [
    {
      "name": "d2",
      "expr": "100",
      "unit": "mm",
      "model": true
    },
    {
      "name": "d3",
      "expr": "100",
      "unit": "mm",
      "model": true
    },
    {
      "name": "d4",
      "expr": "10",
      "unit": "mm",
      "model": true
    }
  ],
  "features": [
    {
      "id": 2,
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
          },
          {
            "id": "l1.start",
            "pos": [-24.5, -7.0],
            "fixed": false
          },
          {
            "id": "l1.end",
            "pos": [-8.0, 27.5],
            "fixed": false
          },
          {
            "id": "l2.end",
            "pos": [33.0, 11.500000000000002],
            "fixed": false
          },
          {
            "id": "l3.end",
            "pos": [33.0, -21.0],
            "fixed": false
          },
          {
            "id": "l4.end",
            "pos": [-15.5, -20.999999999999993],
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
            "b": 5,
            "construction": false
          },
          {
            "id": "l5",
            "type": "line",
            "a": 5,
            "b": 1,
            "construction": false
          }
        ],
        "constraints": [
          {
            "id": "k1",
            "type": "vertical",
            "l": 2
          },
          {
            "id": "k2",
            "type": "horizontal",
            "l": 3
          }
        ],
        "counters": {
          "k": 2,
          "l": 5
        }
      }
    },
    {
      "id": 3,
      "name": "Extrude1",
      "suppressed": false,
      "body_names": [
        "Body1"
      ],
      "param_names": [
        "d1"
      ],
      "type": "extrude",
      "sketch": 2,
      "profiles": {
        "type": "curves",
        "loops": [
          [
            "l1",
            "l5",
            "l4",
            "l3",
            "l2"
          ]
        ],
        "sides": [
          [
            {
              "curve": "l1",
              "side": "right"
            },
            {
              "curve": "l2",
              "side": "right"
            },
            {
              "curve": "l3",
              "side": "right"
            },
            {
              "curve": "l4",
              "side": "right"
            },
            {
              "curve": "l5",
              "side": "right"
            }
          ]
        ]
      },
      "extent": {
        "distance": "98.00 mm",
        "convention": "total_distance",
        "direction": "positive"
      },
      "operation": "new_body"
    },
    {
      "id": 4,
      "name": "Remove1",
      "suppressed": false,
      "type": "remove",
      "bodies": [
        "Body1"
      ]
    },
    {
      "id": 5,
      "name": "Sketch2",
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
            "pos": [100.0, 100.0],
            "fixed": false
          },
          {
            "id": "p4",
            "pos": [0.0, 100.0],
            "fixed": false
          },
          {
            "id": "p5",
            "pos": [90.0, 90.0],
            "fixed": true
          },
          {
            "id": "p6",
            "pos": [10.0, 90.0],
            "fixed": true
          },
          {
            "id": "p7",
            "pos": [10.0, 10.0],
            "fixed": true
          },
          {
            "id": "p8",
            "pos": [90.0, 10.0],
            "fixed": true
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
          },
          {
            "id": "l5",
            "type": "line",
            "a": 5,
            "b": 6,
            "construction": false
          },
          {
            "id": "l6",
            "type": "line",
            "a": 6,
            "b": 7,
            "construction": false
          },
          {
            "id": "l7",
            "type": "line",
            "a": 7,
            "b": 8,
            "construction": false
          },
          {
            "id": "l8",
            "type": "line",
            "a": 8,
            "b": 5,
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
          },
          {
            "id": "k6",
            "type": "length",
            "l": 1,
            "value": 100.0,
            "param": "d2"
          },
          {
            "id": "k7",
            "type": "length",
            "l": 0,
            "value": 100.0,
            "param": "d3"
          },
          {
            "id": "k8",
            "type": "parallel",
            "a": 2,
            "b": 4
          },
          {
            "id": "k9",
            "type": "parallel",
            "a": 3,
            "b": 5
          },
          {
            "id": "k10",
            "type": "parallel",
            "a": 0,
            "b": 6
          },
          {
            "id": "k11",
            "type": "parallel",
            "a": 1,
            "b": 7
          },
          {
            "id": "k12",
            "type": "offset_distance",
            "output": "l5",
            "value": 10.0,
            "reverse": false,
            "param": "d4"
          }
        ],
        "offsets": [
          {
            "sources": [
              [
                "l3",
                true
              ],
              [
                "l4",
                true
              ],
              [
                "l1",
                true
              ],
              [
                "l2",
                true
              ]
            ],
            "outputs": [
              "l5",
              "l6",
              "l7",
              "l8"
            ],
            "distance": 10.0,
            "closed": true
          }
        ],
        "counters": {
          "k": 12,
          "l": 8,
          "p": 8
        }
      }
    },
    {
      "id": 6,
      "name": "Extrude2",
      "suppressed": false,
      "body_names": [
        "Body2"
      ],
      "param_names": [
        "d5"
      ],
      "type": "extrude",
      "sketch": 5,
      "profiles": {
        "type": "curves",
        "loops": [
          [
            "l1",
            "l2",
            "l3",
            "l4"
          ]
        ],
        "sides": [
          [
            {
              "curve": "l1",
              "side": "left"
            },
            {
              "curve": "l2",
              "side": "left"
            },
            {
              "curve": "l3",
              "side": "left"
            },
            {
              "curve": "l4",
              "side": "left"
            }
          ]
        ]
      },
      "extent": {
        "distance": "50",
        "convention": "total_distance",
        "direction": "positive"
      },
      "operation": "new_body"
    },
    {
      "id": 8,
      "name": "Fillet2",
      "suppressed": false,
      "param_names": [
        "d7"
      ],
      "face_names": [
        "F6:top"
      ],
      "type": "fillet",
      "faces": [
        [4.81884996013855, 87.20293697780976, 50.0]
      ],
      "edges": [],
      "radius": "5",
      "body": "Body2",
      "turn": "swept",
      "overflow": "roll_past"
    },
    {
      "id": 9,
      "name": "Fillet3",
      "suppressed": false,
      "param_names": [
        "d8"
      ],
      "face_names": [
        "F6:start"
      ],
      "type": "fillet",
      "faces": [
        [95.18115003986145, 87.20293697780976, 0.0]
      ],
      "edges": [],
      "radius": "5",
      "body": "Body2",
      "overflow": "roll_past"
    },
    {
      "id": 10,
      "name": "OffsetSurface1",
      "suppressed": false,
      "body_names": [
        "T"
      ],
      "requested_body_names": [
        "T"
      ],
      "param_names": [
        "d6"
      ],
      "face_names": [
        "F8:blend(F6:side:l4|F6:top)#[F6:top]#2"
      ],
      "type": "surface_offset",
      "faces": [
        [93.76002685289744, 7.1975826884853324, 49.990349227383795]
      ],
      "distance": "0",
      "stays_surface": true,
      "corners": "extended"
    },
    {
      "id": 11,
      "name": "OffsetSurface2",
      "suppressed": false,
      "body_names": [
        "U"
      ],
      "requested_body_names": [
        "U"
      ],
      "param_names": [
        "d9"
      ],
      "face_names": [
        "F8:blend(F6:side:l4|F6:top)#[F6:top]#3"
      ],
      "type": "surface_offset",
      "faces": [
        [7.1975826884853324, 93.76002685289744, 49.990349227383795]
      ],
      "distance": "0",
      "stays_surface": true,
      "corners": "extended"
    }
  ],
  "next_id": 12,
  "reserved_body_names": [
    "Body1",
    "Body2"
  ],
  "next_component_color_index": 0
}