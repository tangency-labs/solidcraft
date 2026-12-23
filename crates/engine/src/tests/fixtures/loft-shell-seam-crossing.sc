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
            "r": 10.000015907520027,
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
      "name": "LB1",
      "suppressed": false,
      "type": "sketch",
      "plane": {
        "type": "custom",
        "plane": {
          "origin": [1.413746722129428, -2.3210348754208097, 12.00448827045554],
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
            "pos": [-3.415753173581512, -4.7820544430141165],
            "fixed": false
          },
          {
            "id": "l1.end",
            "pos": [3.415753173581512, -4.7820544430141165],
            "fixed": false
          },
          {
            "id": "a1.center",
            "pos": [3.4157531735815123, 0.0],
            "fixed": false
          },
          {
            "id": "a1.end",
            "pos": [3.415753173581512, 4.7820544430141165],
            "fixed": false
          },
          {
            "id": "l2.end",
            "pos": [-3.415753173581512, 4.7820544430141165],
            "fixed": false
          },
          {
            "id": "a2.center",
            "pos": [-3.4157531735815123, 0.0],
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
      "id": 3,
      "name": "LB2",
      "suppressed": false,
      "type": "sketch",
      "plane": {
        "type": "custom",
        "plane": {
          "origin": [0.0, -0.9002323901061926, 24.00897654091108],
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
            "pos": [10.54146851401182, 0.0],
            "fixed": false
          },
          {
            "id": "p2",
            "pos": [7.453943869922237, 6.081094032145685],
            "fixed": false
          },
          {
            "id": "p3",
            "pos": [6.45478783699859e-16, 8.599965654326517],
            "fixed": false
          },
          {
            "id": "p4",
            "pos": [-7.453943869922235, 6.0810940321456854],
            "fixed": false
          },
          {
            "id": "p5",
            "pos": [-10.54146851401182, 1.0531920411348144e-15],
            "fixed": false
          },
          {
            "id": "p6",
            "pos": [-7.453943869922238, -6.081094032145685],
            "fixed": false
          },
          {
            "id": "p7",
            "pos": [-1.936436351099577e-15, -8.599965654326517],
            "fixed": false
          },
          {
            "id": "p8",
            "pos": [7.4539438699222345, -6.081094032145686],
            "fixed": false
          },
          {
            "id": "p9",
            "pos": [10.54146851401182, 0.0],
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
        [0.3, 0.1, 24.00897654091108]
      ],
      "thickness": "0.318"
    }
  ],
  "next_id": 6,
  "next_component_color_index": 0
}