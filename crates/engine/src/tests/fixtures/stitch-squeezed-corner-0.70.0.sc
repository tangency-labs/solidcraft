{
  "format": "solidcraft/99",
  "name": "a",
  "units": "mm",
  "params": [
    {
      "name": "cr",
      "expr": "25.4 mm",
      "unit": "mm",
      "model": false
    },
    {
      "name": "h",
      "expr": "90 mm",
      "unit": "mm",
      "model": false
    },
    {
      "name": "ya",
      "expr": "0 mm",
      "unit": "mm",
      "model": false
    },
    {
      "name": "bl",
      "expr": "10 mm",
      "unit": "mm",
      "model": false
    },
    {
      "name": "xb",
      "expr": "0 mm",
      "unit": "mm",
      "model": false
    },
    {
      "name": "bm",
      "expr": "8 mm",
      "unit": "mm",
      "model": false
    },
    {
      "name": "gap",
      "expr": "15 mm",
      "unit": "mm",
      "model": false
    },
    {
      "name": "ext",
      "expr": "40 mm",
      "unit": "mm",
      "model": false
    }
  ],
  "features": [
    {
      "id": 1,
      "name": "Fin A S1",
      "suppressed": false,
      "param_names": [
        "d1"
      ],
      "type": "sketch",
      "plane": {
        "type": "offset",
        "base": {
          "type": "origin",
          "name": "XY"
        },
        "distance": "-20 mm"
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
            "pos": [-100.0, 0.0],
            "fixed": true,
            "exprs": {
              "y": "ya"
            }
          },
          {
            "id": "p2",
            "pos": [-60.0, 10.0],
            "fixed": true,
            "exprs": {
              "y": "ya+bl"
            }
          },
          {
            "id": "p3",
            "pos": [-15.0, 0.0],
            "fixed": true,
            "exprs": {
              "x": "-gap",
              "y": "ya"
            }
          }
        ],
        "curves": [
          {
            "id": "s1",
            "type": "spline",
            "pts": [1, 2, 3],
            "degree": 3,
            "construction": false
          }
        ],
        "constraints": [],
        "counters": {
          "p": 3,
          "s": 1
        }
      }
    },
    {
      "id": 2,
      "name": "Fin A S2",
      "suppressed": false,
      "param_names": [
        "d2"
      ],
      "type": "sketch",
      "plane": {
        "type": "offset",
        "base": {
          "type": "origin",
          "name": "XY"
        },
        "distance": "30"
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
            "pos": [-100.0, 2.0],
            "fixed": true,
            "exprs": {
              "y": "ya+2"
            }
          },
          {
            "id": "p2",
            "pos": [-60.0, 13.0],
            "fixed": true,
            "exprs": {
              "y": "ya+bl+3"
            }
          },
          {
            "id": "p3",
            "pos": [-15.0, 2.0],
            "fixed": true,
            "exprs": {
              "x": "-gap",
              "y": "ya+2"
            }
          }
        ],
        "curves": [
          {
            "id": "s1",
            "type": "spline",
            "pts": [1, 2, 3],
            "degree": 3,
            "construction": false
          }
        ],
        "constraints": [],
        "counters": {
          "p": 3,
          "s": 1
        }
      }
    },
    {
      "id": 3,
      "name": "Fin A S3",
      "suppressed": false,
      "param_names": [
        "d3"
      ],
      "type": "sketch",
      "plane": {
        "type": "offset",
        "base": {
          "type": "origin",
          "name": "XY"
        },
        "distance": "h"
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
            "pos": [-100.0, 3.0],
            "fixed": true,
            "exprs": {
              "y": "ya+3"
            }
          },
          {
            "id": "p2",
            "pos": [-60.0, 16.0],
            "fixed": true,
            "exprs": {
              "y": "ya+bl+6"
            }
          },
          {
            "id": "p3",
            "pos": [-15.0, 3.0],
            "fixed": true,
            "exprs": {
              "x": "-gap",
              "y": "ya+3"
            }
          }
        ],
        "curves": [
          {
            "id": "s1",
            "type": "spline",
            "pts": [1, 2, 3],
            "degree": 3,
            "construction": false
          }
        ],
        "constraints": [],
        "counters": {
          "p": 3,
          "s": 1
        }
      }
    },
    {
      "id": 4,
      "name": "Fin A Surface",
      "suppressed": false,
      "body_names": [
        "Fin A"
      ],
      "requested_body_names": [
        "Fin A"
      ],
      "type": "surface_loft",
      "sections": [
        {
          "sketch": 1,
          "curves": [
            "s1"
          ]
        },
        {
          "sketch": 2,
          "curves": [
            "s1"
          ]
        },
        {
          "sketch": 3,
          "curves": [
            "s1"
          ]
        }
      ],
      "faced": true,
      "stays_surface": true,
      "measured_spacing": true
    },
    {
      "id": 5,
      "name": "Fin B S1",
      "suppressed": false,
      "param_names": [
        "d4"
      ],
      "type": "sketch",
      "plane": {
        "type": "offset",
        "base": {
          "type": "origin",
          "name": "XY"
        },
        "distance": "-20 mm"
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
            "pos": [0.0, -100.0],
            "fixed": true,
            "exprs": {
              "x": "xb"
            }
          },
          {
            "id": "p2",
            "pos": [8.0, -60.0],
            "fixed": true,
            "exprs": {
              "x": "xb+bm"
            }
          },
          {
            "id": "p3",
            "pos": [0.0, -15.0],
            "fixed": true,
            "exprs": {
              "x": "xb",
              "y": "-gap"
            }
          }
        ],
        "curves": [
          {
            "id": "s1",
            "type": "spline",
            "pts": [1, 2, 3],
            "degree": 3,
            "construction": false
          }
        ],
        "constraints": [],
        "counters": {
          "p": 3,
          "s": 1
        }
      }
    },
    {
      "id": 6,
      "name": "Fin B S2",
      "suppressed": false,
      "param_names": [
        "d5"
      ],
      "type": "sketch",
      "plane": {
        "type": "offset",
        "base": {
          "type": "origin",
          "name": "XY"
        },
        "distance": "30"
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
            "pos": [2.0, -100.0],
            "fixed": true,
            "exprs": {
              "x": "xb+2"
            }
          },
          {
            "id": "p2",
            "pos": [10.0, -60.0],
            "fixed": true,
            "exprs": {
              "x": "xb+bm+2"
            }
          },
          {
            "id": "p3",
            "pos": [2.0, -15.0],
            "fixed": true,
            "exprs": {
              "x": "xb+2",
              "y": "-gap"
            }
          }
        ],
        "curves": [
          {
            "id": "s1",
            "type": "spline",
            "pts": [1, 2, 3],
            "degree": 3,
            "construction": false
          }
        ],
        "constraints": [],
        "counters": {
          "p": 3,
          "s": 1
        }
      }
    },
    {
      "id": 7,
      "name": "Fin B S3",
      "suppressed": false,
      "param_names": [
        "d6"
      ],
      "type": "sketch",
      "plane": {
        "type": "offset",
        "base": {
          "type": "origin",
          "name": "XY"
        },
        "distance": "h"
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
            "pos": [3.0, -100.0],
            "fixed": true,
            "exprs": {
              "x": "xb+3"
            }
          },
          {
            "id": "p2",
            "pos": [12.0, -60.0],
            "fixed": true,
            "exprs": {
              "x": "xb+bm+4"
            }
          },
          {
            "id": "p3",
            "pos": [3.0, -15.0],
            "fixed": true,
            "exprs": {
              "x": "xb+3",
              "y": "-gap"
            }
          }
        ],
        "curves": [
          {
            "id": "s1",
            "type": "spline",
            "pts": [1, 2, 3],
            "degree": 3,
            "construction": false
          }
        ],
        "constraints": [],
        "counters": {
          "p": 3,
          "s": 1
        }
      }
    },
    {
      "id": 8,
      "name": "Fin B Surface",
      "suppressed": false,
      "body_names": [
        "Fin B"
      ],
      "requested_body_names": [
        "Fin B"
      ],
      "type": "surface_loft",
      "sections": [
        {
          "sketch": 5,
          "curves": [
            "s1"
          ]
        },
        {
          "sketch": 6,
          "curves": [
            "s1"
          ]
        },
        {
          "sketch": 7,
          "curves": [
            "s1"
          ]
        }
      ],
      "faced": true,
      "stays_surface": true,
      "measured_spacing": true
    },
    {
      "id": 9,
      "name": "EFin A",
      "suppressed": false,
      "param_names": [
        "d7"
      ],
      "type": "surface_extend",
      "body": "Fin A",
      "edges": [
        [-15.0, 2.0, 30.0]
      ],
      "distance": "40",
      "stays_surface": true,
      "picks_on_bodies": true
    },
    {
      "id": 10,
      "name": "EFin B",
      "suppressed": false,
      "param_names": [
        "d8"
      ],
      "type": "surface_extend",
      "body": "Fin B",
      "edges": [
        [2.0, -15.0, 30.0]
      ],
      "distance": "40",
      "stays_surface": true,
      "picks_on_bodies": true
    },
    {
      "id": 11,
      "name": "Trim1",
      "suppressed": false,
      "type": "surface_trim",
      "body": "Fin A",
      "plane": {
        "type": "origin",
        "name": "XY"
      },
      "keep": [-60.0, 13.0, 40.0],
      "with": "Fin B",
      "keep_with": [
        [11.0, -60.0, 40.0]
      ]
    },
    {
      "id": 12,
      "name": "Stitch1",
      "suppressed": false,
      "param_names": [
        "d9"
      ],
      "type": "stitch",
      "bodies": [
        "Fin A",
        "Fin B"
      ],
      "tolerance": "0"
    }
  ],
  "next_id": 13,
  "next_component_color_index": 0
}