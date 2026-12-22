{
  "format": "solidcraft/98",
  "name": "Untitled",
  "units": "mm",
  "params": [
    {
      "name": "R",
      "expr": "1 mm",
      "unit": "mm",
      "model": false
    }
  ],
  "features": [
    {
      "id": 1,
      "name": "Box1",
      "suppressed": false,
      "body_names": [
        "Part"
      ],
      "requested_body_names": [
        "Part"
      ],
      "param_names": [
        "d1",
        "d2",
        "d3"
      ],
      "type": "box",
      "corner": [-30.0, 13.0, -31.0],
      "length": "60",
      "width": "20",
      "height": "58",
      "operation": "new_body"
    },
    {
      "id": 2,
      "name": "Bore",
      "suppressed": false,
      "type": "sketch",
      "plane": {
        "type": "custom",
        "plane": {
          "origin": [0.0, 20.0, 0.0],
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
            "r": 19.0,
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
      "name": "Extrude1",
      "suppressed": false,
      "param_names": [
        "d4"
      ],
      "name_kept_by": [],
      "type": "extrude",
      "sketch": 2,
      "profiles": {
        "type": "all"
      },
      "extent": {
        "distance": "15",
        "convention": "total_distance",
        "direction": "negative"
      },
      "operation": "cut"
    },
    {
      "id": 4,
      "name": "Slot",
      "suppressed": false,
      "type": "sketch",
      "plane": {
        "type": "custom",
        "plane": {
          "origin": [0.0, 0.0, 37.0],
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
            "id": "l1.start",
            "pos": [-3.0, 20.5],
            "fixed": false
          },
          {
            "id": "l1.end",
            "pos": [3.0, 20.5],
            "fixed": false
          },
          {
            "id": "a1.center",
            "pos": [3.0, 25.0],
            "fixed": false
          },
          {
            "id": "a1.end",
            "pos": [3.0, 29.5],
            "fixed": false
          },
          {
            "id": "l2.end",
            "pos": [-3.0, 29.5],
            "fixed": false
          },
          {
            "id": "a2.center",
            "pos": [-3.0, 25.0],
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
            "id": "a1",
            "type": "arc",
            "c": 3,
            "a": 2,
            "b": 4,
            "construction": false
          },
          {
            "id": "l2",
            "type": "line",
            "a": 4,
            "b": 5,
            "construction": false
          },
          {
            "id": "a2",
            "type": "arc",
            "c": 6,
            "a": 5,
            "b": 1,
            "construction": false
          }
        ],
        "constraints": [],
        "counters": {
          "a": 2,
          "l": 2
        }
      }
    },
    {
      "id": 5,
      "name": "Extrude2",
      "suppressed": false,
      "param_names": [
        "d5"
      ],
      "name_kept_by": [],
      "type": "extrude",
      "sketch": 4,
      "profiles": {
        "type": "all"
      },
      "extent": {
        "distance": "19.7",
        "convention": "total_distance",
        "direction": "negative"
      },
      "operation": "cut"
    },
    {
      "id": 6,
      "name": "Round",
      "suppressed": false,
      "param_names": [
        "d6"
      ],
      "edge_refs": [
        {
          "dir": [0.0, 0.0, 0.0],
          "min": [-30.0, 13.0, -31.0],
          "max": [30.0, 33.0, 27.000000000000004]
        },
        {
          "dir": [0.0, 0.0, 0.0],
          "min": [-30.0, 13.0, -31.0],
          "max": [30.0, 33.0, 27.000000000000004]
        },
        {
          "dir": [0.0, 0.0, 0.0],
          "min": [-30.0, 13.0, -31.0],
          "max": [30.0, 33.0, 27.000000000000004]
        },
        {
          "dir": [0.0, 0.0, 0.0],
          "min": [-30.0, 13.0, -31.0],
          "max": [30.0, 33.0, 27.000000000000004]
        },
        {
          "dir": [0.0, 0.0, 0.0],
          "min": [-30.0, 13.0, -31.0],
          "max": [30.0, 33.0, 27.000000000000004]
        }
      ],
      "edge_names": [
        "F3:side:c1|F5:side:a2",
        "F3:side:c1|F5:side:l1",
        "F3:side:c1|F5:side:a1",
        "F3:side:c1|F5:side:a1",
        "F3:side:c1|F5:side:l2"
      ],
      "type": "fillet",
      "edges": [
        [-7.5, 25.0, 17.4570902503],
        [0.0, 20.5, 19.0],
        [6.3978, 22.0496, 17.8905],
        [6.3978, 27.9504, 17.8905],
        [0.0, 29.5, 19.0]
      ],
      "radius": "R",
      "body": "Part",
      "turn": "auto",
      "overflow": "keep_edges"
    }
  ],
  "next_id": 7,
  "next_component_color_index": 0
}