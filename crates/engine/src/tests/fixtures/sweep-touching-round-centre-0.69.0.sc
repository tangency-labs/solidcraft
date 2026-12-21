{
  "format": "solidcraft/98",
  "name": "sweep-touching-round-centre-0.69.0",
  "features": [
    {
      "id": 1,
      "name": "Box1",
      "type": "box",
      "length": "100",
      "width": "100",
      "height": "20",
      "corner": [
        0,
        0,
        0
      ],
      "operation": "new_body",
      "body_names": [
        "Base"
      ],
      "requested_body_names": [
        "Base"
      ],
      "suppressed": false
    },
    {
      "id": 2,
      "name": "Fillet1",
      "type": "fillet",
      "body": "Base",
      "edges": [
        [
          100,
          0,
          10
        ]
      ],
      "radius": "2",
      "suppressed": false
    },
    {
      "id": 3,
      "name": "Profile",
      "type": "sketch",
      "plane": {
        "type": "origin",
        "name": "YZ"
      },
      "sketch": {
        "points": [
          {
            "id": "origin",
            "pos": [
              0,
              0
            ],
            "fixed": true
          },
          {
            "id": "p1",
            "pos": [
              0,
              18
            ],
            "fixed": true
          },
          {
            "id": "p2",
            "pos": [
              2,
              18
            ],
            "fixed": true
          },
          {
            "id": "p3",
            "pos": [
              2,
              20
            ],
            "fixed": true
          },
          {
            "id": "p4",
            "pos": [
              0,
              20
            ],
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
          }
        ],
        "constraints": [],
        "counters": {
          "l": 4
        }
      },
      "suppressed": false
    },
    {
      "id": 4,
      "name": "Sweep1",
      "type": "sweep",
      "sketch": 3,
      "profiles": {
        "type": "all"
      },
      "path_sketch": 0,
      "path": [],
      "path_body": "Base",
      "path_edges": [
        [
          50,
          0,
          20
        ],
        [
          99.414,
          0.586,
          20
        ],
        [
          100,
          50,
          20
        ]
      ],
      "operation": "cut",
      "targets": [
        "Base"
      ],
      "whole_curves": true,
      "suppressed": false
    }
  ],
  "next_id": 5,
  "next_component_color_index": 0,
  "params": [],
  "units": "mm"
}
