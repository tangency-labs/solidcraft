{
  "format": "solidcraft/98",
  "name": "Untitled",
  "units": "mm",
  "params": [
    {
      "name": "R",
      "expr": "2 mm",
      "unit": "mm",
      "model": false
    }
  ],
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
            "pos": [6.0, 0.0],
            "fixed": false
          },
          {
            "id": "p3",
            "pos": [6.0, 24.0],
            "fixed": false
          },
          {
            "id": "p4",
            "pos": [0.0, 24.0],
            "fixed": false
          },
          {
            "id": "c1.center",
            "pos": [3.5, 4.0],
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
          },
          {
            "id": "c1",
            "type": "circle",
            "c": 5,
            "r": 3.0,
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
          "c": 1,
          "k": 5,
          "l": 4,
          "p": 4
        }
      }
    },
    {
      "id": 2,
      "name": "Block",
      "suppressed": false,
      "body_names": [
        "Part"
      ],
      "requested_body_names": [
        "Part"
      ],
      "param_names": [
        "d1"
      ],
      "type": "extrude",
      "sketch": 1,
      "profiles": {
        "type": "points",
        "points": [
          [1.0, 12.0],
          [3.5, 4.0]
        ]
      },
      "extent": {
        "distance": "20",
        "convention": "total_distance",
        "direction": "positive"
      },
      "operation": "new_body"
    },
    {
      "id": 3,
      "name": "Boss",
      "suppressed": false,
      "param_names": [
        "d2"
      ],
      "type": "extrude",
      "sketch": 1,
      "profiles": {
        "type": "points",
        "points": [
          [6.25, 4.0]
        ]
      },
      "extent": {
        "distance": "8",
        "convention": "total_distance",
        "direction": "positive"
      },
      "operation": "join"
    },
    {
      "id": 4,
      "name": "Round",
      "suppressed": false,
      "param_names": [
        "d3"
      ],
      "edge_refs": [
        {
          "dir": [0.0, 0.0, 0.0],
          "min": [0.0, 0.0, 0.0],
          "max": [6.500000000000001, 24.0, 20.0]
        }
      ],
      "edge_names": [
        "F3:side:c1|F3:top"
      ],
      "type": "fillet",
      "edges": [
        [6.5, 4.0, 8.0]
      ],
      "radius": "R",
      "body": "Part",
      "turn": "auto",
      "overflow": "roll_past"
    }
  ],
  "next_id": 5,
  "next_component_color_index": 0
}