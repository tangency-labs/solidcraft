{
  "format": "solidcraft/99",
  "name": "Untitled",
  "units": "mm",
  "params": [
    {
      "name": "r",
      "expr": "1 mm",
      "unit": "mm",
      "model": false
    }
  ],
  "features": [
    {
      "id": 1,
      "name": "Path",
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
            "pos": [0.0, -20.0],
            "fixed": false
          },
          {
            "id": "l1.end",
            "pos": [0.0, 0.0],
            "fixed": false
          },
          {
            "id": "a1.center",
            "pos": [10.0, -0.0],
            "fixed": false
          },
          {
            "id": "a1.start",
            "pos": [20.0, 0.0],
            "fixed": false
          },
          {
            "id": "a1.end",
            "pos": [0.0, 0.0],
            "fixed": false
          },
          {
            "id": "l2.end",
            "pos": [20.0, -20.0],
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
            "a": 4,
            "b": 5,
            "construction": false,
            "reversed": true
          },
          {
            "id": "l2",
            "type": "line",
            "a": 4,
            "b": 6,
            "construction": false
          }
        ],
        "constraints": [
          {
            "id": "k1",
            "type": "coincident",
            "p": 0,
            "q": 2
          },
          {
            "id": "k2",
            "type": "coincident",
            "p": 0,
            "q": 5
          }
        ],
        "counters": {
          "a": 1,
          "k": 2,
          "l": 2
        }
      }
    },
    {
      "id": 2,
      "name": "Section",
      "suppressed": false,
      "type": "sketch",
      "plane": {
        "type": "custom",
        "plane": {
          "origin": [0.0, -20.0, 0.0],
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
            "id": "p1",
            "pos": [-8.0, 0.0],
            "fixed": false
          },
          {
            "id": "p2",
            "pos": [10.0, 0.0],
            "fixed": false
          },
          {
            "id": "p3",
            "pos": [10.0, 10.0],
            "fixed": false
          },
          {
            "id": "p4",
            "pos": [-8.0, 10.0],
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
          }
        ],
        "counters": {
          "k": 4,
          "l": 4,
          "p": 4
        }
      }
    },
    {
      "id": 3,
      "name": "Sweep1",
      "suppressed": false,
      "body_names": [
        "U"
      ],
      "requested_body_names": [
        "U"
      ],
      "type": "sweep",
      "sketch": 2,
      "profiles": {
        "type": "all"
      },
      "path_sketch": 1,
      "path": [
        "l1",
        "a1",
        "l2"
      ],
      "operation": "new_body",
      "whole_curves": true
    },
    {
      "id": 4,
      "name": "Fillet1",
      "suppressed": false,
      "param_names": [
        "d1"
      ],
      "edge_refs": [
        {
          "dir": [0.0, 1.0, 0.0],
          "min": [-8.0, -20.0, 0.0],
          "max": [28.0, 18.0, 10.0]
        }
      ],
      "edge_names": [
        "F3:side:l1#[F3:side:l2,F3:start]#1|F3:side:l4#[F3:start]#1"
      ],
      "type": "fillet",
      "edges": [
        [-8.0, -10.0, 0.0]
      ],
      "radius": "r",
      "turn": "auto",
      "overflow": "keep_edges"
    },
    {
      "id": 5,
      "name": "Fillet2",
      "suppressed": false,
      "param_names": [
        "d2"
      ],
      "edge_refs": [
        {
          "dir": [0.0, -1.0, 0.0],
          "min": [-8.0, -20.0, 0.0],
          "max": [28.0, 18.0, 10.0]
        }
      ],
      "edge_names": [
        "F3:side:l3#[F3:side:l2,F3:start]#2|F3:side:l4#[F3:start]#2"
      ],
      "type": "fillet",
      "edges": [
        [28.0, -10.0, 10.0]
      ],
      "radius": "r",
      "turn": "auto",
      "overflow": "keep_edges"
    }
  ],
  "next_id": 6,
  "next_component_color_index": 0
}