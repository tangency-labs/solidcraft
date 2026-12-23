{
  "format": "solidcraft/99",
  "name": "Untitled",
  "units": "mm",
  "params": [],
  "features": [
    {
      "id": 1,
      "name": "LB0",
      "suppressed": false,
      "type": "sketch",
      "plane": {
        "type": "custom",
        "plane": {
          "origin": [0.0, 0.0, 0.0],
          "x_dir": [1.0, 0.0, 0.0],
          "y_dir": [-0.0, 1.0, 0.0]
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
            "pos": [12.908635044673202, 0.0],
            "fixed": false
          },
          {
            "id": "p2",
            "pos": [9.127783375950735, 6.375299271405333],
            "fixed": false
          },
          {
            "id": "p3",
            "pos": [7.904259294410194e-16, 9.016034693808734],
            "fixed": false
          },
          {
            "id": "p4",
            "pos": [-9.127783375950733, 6.375299271405334],
            "fixed": false
          },
          {
            "id": "p5",
            "pos": [-12.908635044673202, 1.1041458028774354e-15],
            "fixed": false
          },
          {
            "id": "p6",
            "pos": [-9.127783375950735, -6.375299271405333],
            "fixed": false
          },
          {
            "id": "p7",
            "pos": [-2.371277788323058e-15, -9.016034693808734],
            "fixed": false
          },
          {
            "id": "p8",
            "pos": [9.127783375950731, -6.375299271405336],
            "fixed": false
          },
          {
            "id": "p9",
            "pos": [12.908635044673202, 0.0],
            "fixed": false
          }
        ],
        "curves": [
          {
            "id": "s1",
            "type": "spline",
            "pts": [1, 2, 3, 4, 5, 6, 7, 8, 9],
            "degree": 3,
            "construction": false
          }
        ],
        "constraints": [],
        "counters": {
          "p": 9,
          "s": 1
        }
      }
    },
    {
      "id": 2,
      "name": "LB1",
      "suppressed": false,
      "type": "sketch",
      "plane": {
        "type": "custom",
        "plane": {
          "origin": [-2.923332272486401, -1.232101095889813, 8.67467950074909],
          "x_dir": [1.0, 0.0, 0.0],
          "y_dir": [-0.0, 1.0, 0.0]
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
            "r": 12.045360454161685,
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
      "name": "LB2",
      "suppressed": false,
      "type": "sketch",
      "plane": {
        "type": "custom",
        "plane": {
          "origin": [0.0, 1.7284707238788437, 17.34935900149818],
          "x_dir": [1.0, 0.0, 0.0],
          "y_dir": [-0.0, 1.0, 0.0]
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
            "pos": [-6.707281902343743, -9.390194663281239],
            "fixed": false
          },
          {
            "id": "l1.end",
            "pos": [6.707281902343743, -9.390194663281239],
            "fixed": false
          },
          {
            "id": "a1.center",
            "pos": [6.707281902343742, 0.0],
            "fixed": false
          },
          {
            "id": "a1.end",
            "pos": [6.707281902343743, 9.390194663281239],
            "fixed": false
          },
          {
            "id": "l2.end",
            "pos": [-6.707281902343743, 9.390194663281239],
            "fixed": false
          },
          {
            "id": "a2.center",
            "pos": [-6.707281902343742, 0.0],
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
      "id": 4,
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
      "measured_spacing": true
    },
    {
      "id": 5,
      "name": "Shell1",
      "suppressed": false,
      "param_names": [
        "d1"
      ],
      "face_names": [
        "F4:end"
      ],
      "type": "shell",
      "faces": [
        [0.3, 0.1, 17.34935900149818]
      ],
      "thickness": "0.78561"
    }
  ],
  "next_id": 6,
  "next_component_color_index": 0
}