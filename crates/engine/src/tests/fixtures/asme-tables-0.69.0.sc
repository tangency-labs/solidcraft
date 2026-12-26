{
  "format": "solidcraft/98",
  "name": "Untitled",
  "units": "mm",
  "params": [],
  "features": [
    {
      "id": 1,
      "name": "Block",
      "suppressed": false,
      "body_names": [
        "Body1"
      ],
      "param_names": [
        "d1",
        "d2",
        "d3"
      ],
      "type": "box",
      "corner": [0.0, 0.0, 0.0],
      "length": "80",
      "width": "40",
      "height": "20",
      "operation": "new_body"
    }
  ],
  "next_id": 2,
  "reserved_body_names": [
    "Body1"
  ],
  "next_component_color_index": 0,
  "assembly": {
    "item_numbers": [
      {
        "source": 0,
        "levels": "flat",
        "group_by": "part_number",
        "items": [
          {
            "member": {
              "component": 0,
              "bom_type": "normal"
            },
            "number": 1
          }
        ]
      }
    ]
  },
  "drawings": [
    {
      "format": "solidcraft-drawing/31",
      "id": "11vmea0v8sxa9",
      "name": "Saved ASME",
      "sources": [
        {
          "id": "0bf9h1jj11dpn"
        }
      ],
      "units": "follow_model",
      "projection": "third",
      "language": "en",
      "line_group": "0.5",
      "text_height": 3.5,
      "sheets": [
        {
          "id": "9339b2mjc8gpk",
          "name": "Sheet 1",
          "sheet": {
            "size": {
              "standard": "ansi_b"
            },
            "orientation": "landscape"
          },
          "border": {
            "margins": {
              "left_mm": 10.0,
              "right_mm": 10.0,
              "top_mm": 10.0,
              "bottom_mm": 10.0
            },
            "filing_margin": false,
            "drawing_border_line_mm": 0.7,
            "grid": {
              "from_centre": {
                "field_mm": 50.0
              }
            },
            "skip_i_and_o": true,
            "label_sides": "iso",
            "zone_labels": true,
            "grid_border_mm": 5.0,
            "centring_mark_mm": 0.0,
            "centring_mark_start": "sheet_edge",
            "trimming_mark_mm": null
          },
          "title_block": {
            "size_mm": [180.0, 61.0],
            "outline_line_mm": 0.7,
            "cell_line_mm": 0.35,
            "cells": [
              {
                "name": "title",
                "rect_mm": [-180.0, 0.0, -68.0, 14.0],
                "label": {
                  "text": "Title",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [
                      {
                        "field": {
                          "source": "component",
                          "key": "name",
                          "format": {
                            "unit": null,
                            "decimals": null
                          }
                        }
                      }
                    ],
                    "cap_mm": 5.0,
                    "align": "left",
                    "fit": {
                      "max_chars": 25,
                      "wide_max_chars": 30,
                      "wrap": false
                    }
                  }
                }
              },
              {
                "name": "identification_number",
                "rect_mm": [-68.0, 0.0, 0.0, 14.0],
                "label": {
                  "text": "Identification number",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [
                      {
                        "field": {
                          "source": "drawing",
                          "key": "number",
                          "format": {
                            "unit": null,
                            "decimals": null
                          }
                        }
                      }
                    ],
                    "cap_mm": 5.0,
                    "align": "left",
                    "fit": {
                      "max_chars": 16,
                      "wide_max_chars": null,
                      "wrap": false
                    }
                  }
                }
              },
              {
                "name": "created_by",
                "rect_mm": [-180.0, 14.0, -121.0, 24.0],
                "label": {
                  "text": "Created by",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [
                      {
                        "field": {
                          "source": "revision",
                          "key": "designer",
                          "format": {
                            "unit": null,
                            "decimals": null
                          }
                        }
                      }
                    ],
                    "cap_mm": 3.5,
                    "align": "left",
                    "fit": {
                      "max_chars": 20,
                      "wide_max_chars": null,
                      "wrap": false
                    }
                  }
                }
              },
              {
                "name": "approved_by",
                "rect_mm": [-121.0, 14.0, -62.0, 24.0],
                "label": {
                  "text": "Approved by",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [
                      {
                        "field": {
                          "source": "revision",
                          "key": "checker",
                          "format": {
                            "unit": null,
                            "decimals": null
                          }
                        }
                      }
                    ],
                    "cap_mm": 3.5,
                    "align": "left",
                    "fit": {
                      "max_chars": 20,
                      "wide_max_chars": null,
                      "wrap": false
                    }
                  }
                }
              },
              {
                "name": "date_of_issue",
                "rect_mm": [-62.0, 14.0, -30.0, 24.0],
                "label": {
                  "text": "Date of issue",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [
                      {
                        "field": {
                          "source": "revision",
                          "key": "date",
                          "format": {
                            "unit": null,
                            "decimals": null
                          }
                        }
                      }
                    ],
                    "cap_mm": 3.5,
                    "align": "left",
                    "fit": {
                      "max_chars": 10,
                      "wide_max_chars": null,
                      "wrap": false
                    }
                  }
                }
              },
              {
                "name": "sheet",
                "rect_mm": [-30.0, 14.0, 0.0, 24.0],
                "label": {
                  "text": "Sheet",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [
                      {
                        "field": {
                          "source": "sheet",
                          "key": "number",
                          "format": {
                            "unit": null,
                            "decimals": null
                          }
                        }
                      },
                      {
                        "text": "/"
                      },
                      {
                        "field": {
                          "source": "sheet",
                          "key": "count",
                          "format": {
                            "unit": null,
                            "decimals": null
                          }
                        }
                      }
                    ],
                    "cap_mm": 3.5,
                    "align": "centre",
                    "fit": {
                      "max_chars": 9,
                      "wide_max_chars": null,
                      "wrap": false
                    }
                  }
                }
              },
              {
                "name": "material",
                "rect_mm": [-180.0, 24.0, -100.0, 34.0],
                "label": {
                  "text": "Material",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [
                      {
                        "field": {
                          "source": "component",
                          "key": "material",
                          "format": {
                            "unit": null,
                            "decimals": null
                          }
                        }
                      }
                    ],
                    "cap_mm": 3.5,
                    "align": "left",
                    "fit": {
                      "max_chars": null,
                      "wide_max_chars": null,
                      "wrap": false
                    }
                  }
                }
              },
              {
                "name": "finish",
                "rect_mm": [-100.0, 24.0, -30.0, 34.0],
                "label": {
                  "text": "Finish",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [
                      {
                        "field": {
                          "source": "component",
                          "key": "finish",
                          "format": {
                            "unit": null,
                            "decimals": null
                          }
                        }
                      }
                    ],
                    "cap_mm": 3.5,
                    "align": "left",
                    "fit": {
                      "max_chars": null,
                      "wide_max_chars": null,
                      "wrap": false
                    }
                  }
                }
              },
              {
                "name": "mass",
                "rect_mm": [-30.0, 24.0, 0.0, 34.0],
                "label": {
                  "text": "Mass",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [
                      {
                        "field": {
                          "source": "component",
                          "key": "mass",
                          "format": {
                            "unit": null,
                            "decimals": null
                          }
                        }
                      }
                    ],
                    "cap_mm": 3.5,
                    "align": "centre",
                    "fit": {
                      "max_chars": null,
                      "wide_max_chars": null,
                      "wrap": false
                    }
                  }
                }
              },
              {
                "name": "legal_owner",
                "rect_mm": [-180.0, 34.0, -100.0, 49.0],
                "label": {
                  "text": "Legal owner",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [
                      {
                        "field": {
                          "source": "drawing",
                          "key": "organization",
                          "format": {
                            "unit": null,
                            "decimals": null
                          }
                        }
                      }
                    ],
                    "cap_mm": 3.5,
                    "align": "left",
                    "fit": {
                      "max_chars": null,
                      "wide_max_chars": null,
                      "wrap": true
                    }
                  }
                }
              },
              {
                "name": "general_tolerances",
                "rect_mm": [-100.0, 34.0, -30.0, 49.0],
                "label": {
                  "text": "General tolerances",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [],
                    "cap_mm": 2.5,
                    "align": "left",
                    "fit": {
                      "max_chars": null,
                      "wide_max_chars": null,
                      "wrap": true
                    }
                  }
                }
              },
              {
                "name": "projection",
                "rect_mm": [-30.0, 34.0, 0.0, 49.0],
                "label": {
                  "text": "Projection",
                  "cap_mm": 2.5
                },
                "kind": "projection_symbol"
              },
              {
                "name": "scale",
                "rect_mm": [-180.0, 49.0, -158.0, 61.0],
                "label": {
                  "text": "Scale",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [
                      {
                        "field": {
                          "source": "sheet",
                          "key": "scale",
                          "format": {
                            "unit": null,
                            "decimals": null
                          }
                        }
                      }
                    ],
                    "cap_mm": 3.5,
                    "align": "centre",
                    "fit": {
                      "max_chars": 9,
                      "wide_max_chars": null,
                      "wrap": false
                    }
                  }
                }
              },
              {
                "name": "document_type",
                "rect_mm": [-158.0, 49.0, -116.0, 61.0],
                "label": {
                  "text": "Document type",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [],
                    "cap_mm": 3.5,
                    "align": "left",
                    "fit": {
                      "max_chars": 24,
                      "wide_max_chars": null,
                      "wrap": false
                    }
                  }
                }
              },
              {
                "name": "document_status",
                "rect_mm": [-116.0, 49.0, -86.0, 61.0],
                "label": {
                  "text": "Document status",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [],
                    "cap_mm": 3.5,
                    "align": "left",
                    "fit": {
                      "max_chars": 16,
                      "wide_max_chars": null,
                      "wrap": false
                    }
                  }
                }
              },
              {
                "name": "language",
                "rect_mm": [-86.0, 49.0, -68.0, 61.0],
                "label": {
                  "text": "Lang.",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [
                      {
                        "field": {
                          "source": "drawing",
                          "key": "language",
                          "format": {
                            "unit": null,
                            "decimals": null
                          }
                        }
                      }
                    ],
                    "cap_mm": 3.5,
                    "align": "centre",
                    "fit": {
                      "max_chars": 5,
                      "wide_max_chars": null,
                      "wrap": false
                    }
                  }
                }
              },
              {
                "name": "revision",
                "rect_mm": [-68.0, 49.0, -48.0, 61.0],
                "label": {
                  "text": "Revision",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [
                      {
                        "field": {
                          "source": "revision",
                          "key": "revision",
                          "format": {
                            "unit": null,
                            "decimals": null
                          }
                        }
                      }
                    ],
                    "cap_mm": 3.5,
                    "align": "centre",
                    "fit": {
                      "max_chars": 6,
                      "wide_max_chars": null,
                      "wrap": false
                    }
                  }
                }
              },
              {
                "name": "units",
                "rect_mm": [-48.0, 49.0, -22.0, 61.0],
                "label": {
                  "text": "Dimensions in",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [
                      {
                        "field": {
                          "source": "drawing",
                          "key": "units",
                          "format": {
                            "unit": null,
                            "decimals": null
                          }
                        }
                      }
                    ],
                    "cap_mm": 3.5,
                    "align": "centre",
                    "fit": {
                      "max_chars": 8,
                      "wide_max_chars": null,
                      "wrap": false
                    }
                  }
                }
              },
              {
                "name": "department",
                "rect_mm": [-22.0, 49.0, 0.0, 61.0],
                "label": {
                  "text": "Department",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [],
                    "cap_mm": 3.5,
                    "align": "left",
                    "fit": {
                      "max_chars": 11,
                      "wide_max_chars": null,
                      "wrap": false
                    }
                  }
                }
              }
            ]
          },
          "title_block_overrides": {
            "document_type": "Part drawing",
            "general_tolerances": "Unless stated: linear ±0.2 mm, angles ±0.5°. Break sharp edges 0.2 mm."
          },
          "dpi": 300.0,
          "documents": {
            "source": "0bf9h1jj11dpn",
            "component": 0
          },
          "excluded": {
            "count": false,
            "print": false
          }
        },
        {
          "id": "e83x7sj5hy5nr",
          "name": "A3",
          "sheet": {
            "size": {
              "standard": "a3"
            },
            "orientation": "landscape"
          },
          "border": {
            "margins": {
              "left_mm": 10.0,
              "right_mm": 10.0,
              "top_mm": 10.0,
              "bottom_mm": 10.0
            },
            "filing_margin": false,
            "drawing_border_line_mm": 0.7,
            "grid": {
              "from_centre": {
                "field_mm": 50.0
              }
            },
            "skip_i_and_o": true,
            "label_sides": "iso",
            "zone_labels": true,
            "grid_border_mm": 5.0,
            "centring_mark_mm": 0.0,
            "centring_mark_start": "sheet_edge",
            "trimming_mark_mm": null
          },
          "title_block": {
            "size_mm": [180.0, 61.0],
            "outline_line_mm": 0.7,
            "cell_line_mm": 0.35,
            "cells": [
              {
                "name": "title",
                "rect_mm": [-180.0, 0.0, -68.0, 14.0],
                "label": {
                  "text": "Title",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [
                      {
                        "field": {
                          "source": "component",
                          "key": "name",
                          "format": {
                            "unit": null,
                            "decimals": null
                          }
                        }
                      }
                    ],
                    "cap_mm": 5.0,
                    "align": "left",
                    "fit": {
                      "max_chars": 25,
                      "wide_max_chars": 30,
                      "wrap": false
                    }
                  }
                }
              },
              {
                "name": "identification_number",
                "rect_mm": [-68.0, 0.0, 0.0, 14.0],
                "label": {
                  "text": "Identification number",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [
                      {
                        "field": {
                          "source": "drawing",
                          "key": "number",
                          "format": {
                            "unit": null,
                            "decimals": null
                          }
                        }
                      }
                    ],
                    "cap_mm": 5.0,
                    "align": "left",
                    "fit": {
                      "max_chars": 16,
                      "wide_max_chars": null,
                      "wrap": false
                    }
                  }
                }
              },
              {
                "name": "created_by",
                "rect_mm": [-180.0, 14.0, -121.0, 24.0],
                "label": {
                  "text": "Created by",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [
                      {
                        "field": {
                          "source": "revision",
                          "key": "designer",
                          "format": {
                            "unit": null,
                            "decimals": null
                          }
                        }
                      }
                    ],
                    "cap_mm": 3.5,
                    "align": "left",
                    "fit": {
                      "max_chars": 20,
                      "wide_max_chars": null,
                      "wrap": false
                    }
                  }
                }
              },
              {
                "name": "approved_by",
                "rect_mm": [-121.0, 14.0, -62.0, 24.0],
                "label": {
                  "text": "Approved by",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [
                      {
                        "field": {
                          "source": "revision",
                          "key": "checker",
                          "format": {
                            "unit": null,
                            "decimals": null
                          }
                        }
                      }
                    ],
                    "cap_mm": 3.5,
                    "align": "left",
                    "fit": {
                      "max_chars": 20,
                      "wide_max_chars": null,
                      "wrap": false
                    }
                  }
                }
              },
              {
                "name": "date_of_issue",
                "rect_mm": [-62.0, 14.0, -30.0, 24.0],
                "label": {
                  "text": "Date of issue",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [
                      {
                        "field": {
                          "source": "revision",
                          "key": "date",
                          "format": {
                            "unit": null,
                            "decimals": null
                          }
                        }
                      }
                    ],
                    "cap_mm": 3.5,
                    "align": "left",
                    "fit": {
                      "max_chars": 10,
                      "wide_max_chars": null,
                      "wrap": false
                    }
                  }
                }
              },
              {
                "name": "sheet",
                "rect_mm": [-30.0, 14.0, 0.0, 24.0],
                "label": {
                  "text": "Sheet",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [
                      {
                        "field": {
                          "source": "sheet",
                          "key": "number",
                          "format": {
                            "unit": null,
                            "decimals": null
                          }
                        }
                      },
                      {
                        "text": "/"
                      },
                      {
                        "field": {
                          "source": "sheet",
                          "key": "count",
                          "format": {
                            "unit": null,
                            "decimals": null
                          }
                        }
                      }
                    ],
                    "cap_mm": 3.5,
                    "align": "centre",
                    "fit": {
                      "max_chars": 9,
                      "wide_max_chars": null,
                      "wrap": false
                    }
                  }
                }
              },
              {
                "name": "material",
                "rect_mm": [-180.0, 24.0, -100.0, 34.0],
                "label": {
                  "text": "Material",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [
                      {
                        "field": {
                          "source": "component",
                          "key": "material",
                          "format": {
                            "unit": null,
                            "decimals": null
                          }
                        }
                      }
                    ],
                    "cap_mm": 3.5,
                    "align": "left",
                    "fit": {
                      "max_chars": null,
                      "wide_max_chars": null,
                      "wrap": false
                    }
                  }
                }
              },
              {
                "name": "finish",
                "rect_mm": [-100.0, 24.0, -30.0, 34.0],
                "label": {
                  "text": "Finish",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [
                      {
                        "field": {
                          "source": "component",
                          "key": "finish",
                          "format": {
                            "unit": null,
                            "decimals": null
                          }
                        }
                      }
                    ],
                    "cap_mm": 3.5,
                    "align": "left",
                    "fit": {
                      "max_chars": null,
                      "wide_max_chars": null,
                      "wrap": false
                    }
                  }
                }
              },
              {
                "name": "mass",
                "rect_mm": [-30.0, 24.0, 0.0, 34.0],
                "label": {
                  "text": "Mass",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [
                      {
                        "field": {
                          "source": "component",
                          "key": "mass",
                          "format": {
                            "unit": null,
                            "decimals": null
                          }
                        }
                      }
                    ],
                    "cap_mm": 3.5,
                    "align": "centre",
                    "fit": {
                      "max_chars": null,
                      "wide_max_chars": null,
                      "wrap": false
                    }
                  }
                }
              },
              {
                "name": "legal_owner",
                "rect_mm": [-180.0, 34.0, -100.0, 49.0],
                "label": {
                  "text": "Legal owner",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [
                      {
                        "field": {
                          "source": "drawing",
                          "key": "organization",
                          "format": {
                            "unit": null,
                            "decimals": null
                          }
                        }
                      }
                    ],
                    "cap_mm": 3.5,
                    "align": "left",
                    "fit": {
                      "max_chars": null,
                      "wide_max_chars": null,
                      "wrap": true
                    }
                  }
                }
              },
              {
                "name": "general_tolerances",
                "rect_mm": [-100.0, 34.0, -30.0, 49.0],
                "label": {
                  "text": "General tolerances",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [],
                    "cap_mm": 2.5,
                    "align": "left",
                    "fit": {
                      "max_chars": null,
                      "wide_max_chars": null,
                      "wrap": true
                    }
                  }
                }
              },
              {
                "name": "projection",
                "rect_mm": [-30.0, 34.0, 0.0, 49.0],
                "label": {
                  "text": "Projection",
                  "cap_mm": 2.5
                },
                "kind": "projection_symbol"
              },
              {
                "name": "scale",
                "rect_mm": [-180.0, 49.0, -158.0, 61.0],
                "label": {
                  "text": "Scale",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [
                      {
                        "field": {
                          "source": "sheet",
                          "key": "scale",
                          "format": {
                            "unit": null,
                            "decimals": null
                          }
                        }
                      }
                    ],
                    "cap_mm": 3.5,
                    "align": "centre",
                    "fit": {
                      "max_chars": 9,
                      "wide_max_chars": null,
                      "wrap": false
                    }
                  }
                }
              },
              {
                "name": "document_type",
                "rect_mm": [-158.0, 49.0, -116.0, 61.0],
                "label": {
                  "text": "Document type",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [],
                    "cap_mm": 3.5,
                    "align": "left",
                    "fit": {
                      "max_chars": 24,
                      "wide_max_chars": null,
                      "wrap": false
                    }
                  }
                }
              },
              {
                "name": "document_status",
                "rect_mm": [-116.0, 49.0, -86.0, 61.0],
                "label": {
                  "text": "Document status",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [],
                    "cap_mm": 3.5,
                    "align": "left",
                    "fit": {
                      "max_chars": 16,
                      "wide_max_chars": null,
                      "wrap": false
                    }
                  }
                }
              },
              {
                "name": "language",
                "rect_mm": [-86.0, 49.0, -68.0, 61.0],
                "label": {
                  "text": "Lang.",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [
                      {
                        "field": {
                          "source": "drawing",
                          "key": "language",
                          "format": {
                            "unit": null,
                            "decimals": null
                          }
                        }
                      }
                    ],
                    "cap_mm": 3.5,
                    "align": "centre",
                    "fit": {
                      "max_chars": 5,
                      "wide_max_chars": null,
                      "wrap": false
                    }
                  }
                }
              },
              {
                "name": "revision",
                "rect_mm": [-68.0, 49.0, -48.0, 61.0],
                "label": {
                  "text": "Revision",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [
                      {
                        "field": {
                          "source": "revision",
                          "key": "revision",
                          "format": {
                            "unit": null,
                            "decimals": null
                          }
                        }
                      }
                    ],
                    "cap_mm": 3.5,
                    "align": "centre",
                    "fit": {
                      "max_chars": 6,
                      "wide_max_chars": null,
                      "wrap": false
                    }
                  }
                }
              },
              {
                "name": "units",
                "rect_mm": [-48.0, 49.0, -22.0, 61.0],
                "label": {
                  "text": "Dimensions in",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [
                      {
                        "field": {
                          "source": "drawing",
                          "key": "units",
                          "format": {
                            "unit": null,
                            "decimals": null
                          }
                        }
                      }
                    ],
                    "cap_mm": 3.5,
                    "align": "centre",
                    "fit": {
                      "max_chars": 8,
                      "wide_max_chars": null,
                      "wrap": false
                    }
                  }
                }
              },
              {
                "name": "department",
                "rect_mm": [-22.0, 49.0, 0.0, 61.0],
                "label": {
                  "text": "Department",
                  "cap_mm": 2.5
                },
                "kind": {
                  "text": {
                    "content": [],
                    "cap_mm": 3.5,
                    "align": "left",
                    "fit": {
                      "max_chars": 11,
                      "wide_max_chars": null,
                      "wrap": false
                    }
                  }
                }
              }
            ]
          },
          "dpi": 300.0,
          "documents": null,
          "excluded": {
            "count": false,
            "print": false
          }
        }
      ],
      "views": [
        {
          "id": "dm3h71yzqj34z",
          "sheet": "9339b2mjc8gpk",
          "kind": {
            "base": {
              "source": "0bf9h1jj11dpn",
              "view": "top"
            }
          },
          "place": {
            "at": [60.0, 200.0]
          },
          "settings": {
            "scale": "1:1"
          }
        }
      ],
      "tables": [
        {
          "id": "2jhpm46189mzf",
          "sheet": "9339b2mjc8gpk",
          "kind": {
            "parts_list": {
              "of": {
                "source": "0bf9h1jj11dpn",
                "component": 0
              },
              "levels": "flat",
              "group_by": "part_number",
              "mass": {
                "unit": "kg",
                "decimals": 2
              },
              "press_in_hardware": true
            }
          },
          "table": {
            "columns": [
              {
                "name": "item",
                "heading": "ITEM",
                "content": [
                  {
                    "field": {
                      "source": "row",
                      "key": "item",
                      "format": {
                        "unit": null,
                        "decimals": null
                      }
                    }
                  }
                ],
                "width_mm": null,
                "align": "centre"
              },
              {
                "name": "quantity",
                "heading": "QTY",
                "content": [
                  {
                    "field": {
                      "source": "row",
                      "key": "quantity",
                      "format": {
                        "unit": null,
                        "decimals": null
                      }
                    }
                  }
                ],
                "width_mm": null,
                "align": "centre"
              },
              {
                "name": "name",
                "heading": "NAME",
                "content": [
                  {
                    "field": {
                      "source": "row",
                      "key": "name",
                      "format": {
                        "unit": null,
                        "decimals": null
                      }
                    }
                  }
                ],
                "width_mm": null,
                "align": "left"
              },
              {
                "name": "description",
                "heading": "DESCRIPTION",
                "content": [
                  {
                    "field": {
                      "source": "row",
                      "key": "description",
                      "format": {
                        "unit": null,
                        "decimals": null
                      }
                    }
                  }
                ],
                "width_mm": null,
                "align": "left"
              },
              {
                "name": "material",
                "heading": "MATERIAL",
                "content": [
                  {
                    "field": {
                      "source": "row",
                      "key": "material",
                      "format": {
                        "unit": null,
                        "decimals": null
                      }
                    }
                  }
                ],
                "width_mm": null,
                "align": "left"
              },
              {
                "name": "mass",
                "heading": "MASS",
                "content": [
                  {
                    "field": {
                      "source": "row",
                      "key": "mass",
                      "format": {
                        "unit": null,
                        "decimals": null
                      }
                    }
                  }
                ],
                "width_mm": null,
                "align": "right"
              },
              {
                "name": "ballooned",
                "heading": "BALLOONED",
                "content": [
                  {
                    "field": {
                      "source": "row",
                      "key": "ballooned",
                      "format": {
                        "unit": null,
                        "decimals": null
                      }
                    }
                  }
                ],
                "width_mm": null,
                "align": "centre",
                "printed": false
              }
            ],
            "heading": "top",
            "row_height_mm": 7.0,
            "cap_mm": 3.5,
            "outline_line_mm": 0.7,
            "cell_line_mm": 0.35,
            "filter": {
              "only": null,
              "text": []
            },
            "overrides": []
          },
          "place": {
            "anchor": {
              "corner": "top_right",
              "offset_mm": [0.0, 0.0]
            }
          }
        },
        {
          "id": "7cn5c88qkage4",
          "sheet": "9339b2mjc8gpk",
          "kind": "revision",
          "table": {
            "columns": [
              {
                "name": "revision",
                "heading": "REV",
                "content": [
                  {
                    "field": {
                      "source": "row",
                      "key": "revision",
                      "format": {
                        "unit": null,
                        "decimals": null
                      }
                    }
                  }
                ],
                "width_mm": null,
                "align": "centre"
              },
              {
                "name": "description",
                "heading": "DESCRIPTION",
                "content": [
                  {
                    "field": {
                      "source": "row",
                      "key": "description",
                      "format": {
                        "unit": null,
                        "decimals": null
                      }
                    }
                  }
                ],
                "width_mm": null,
                "align": "left"
              },
              {
                "name": "designer",
                "heading": "DRAWN",
                "content": [
                  {
                    "field": {
                      "source": "row",
                      "key": "designer",
                      "format": {
                        "unit": null,
                        "decimals": null
                      }
                    }
                  }
                ],
                "width_mm": null,
                "align": "left"
              },
              {
                "name": "checker",
                "heading": "CHECKED",
                "content": [
                  {
                    "field": {
                      "source": "row",
                      "key": "checker",
                      "format": {
                        "unit": null,
                        "decimals": null
                      }
                    }
                  }
                ],
                "width_mm": null,
                "align": "left"
              },
              {
                "name": "date",
                "heading": "DATE",
                "content": [
                  {
                    "field": {
                      "source": "row",
                      "key": "date",
                      "format": {
                        "unit": null,
                        "decimals": null
                      }
                    }
                  }
                ],
                "width_mm": null,
                "align": "left"
              }
            ],
            "heading": "top",
            "row_height_mm": 7.0,
            "cap_mm": 3.5,
            "outline_line_mm": 0.7,
            "cell_line_mm": 0.35,
            "filter": {
              "only": null,
              "text": []
            },
            "overrides": []
          },
          "place": {
            "anchor": {
              "corner": "bottom_left",
              "offset_mm": [0.0, 0.0]
            }
          }
        },
        {
          "id": "9xwcygnrayth4",
          "sheet": "e83x7sj5hy5nr",
          "kind": "revision",
          "table": {
            "columns": [
              {
                "name": "revision",
                "heading": "REV",
                "content": [
                  {
                    "field": {
                      "source": "row",
                      "key": "revision",
                      "format": {
                        "unit": null,
                        "decimals": null
                      }
                    }
                  }
                ],
                "width_mm": null,
                "align": "centre"
              },
              {
                "name": "description",
                "heading": "DESCRIPTION",
                "content": [
                  {
                    "field": {
                      "source": "row",
                      "key": "description",
                      "format": {
                        "unit": null,
                        "decimals": null
                      }
                    }
                  }
                ],
                "width_mm": null,
                "align": "left"
              },
              {
                "name": "designer",
                "heading": "DRAWN",
                "content": [
                  {
                    "field": {
                      "source": "row",
                      "key": "designer",
                      "format": {
                        "unit": null,
                        "decimals": null
                      }
                    }
                  }
                ],
                "width_mm": null,
                "align": "left"
              },
              {
                "name": "checker",
                "heading": "CHECKED",
                "content": [
                  {
                    "field": {
                      "source": "row",
                      "key": "checker",
                      "format": {
                        "unit": null,
                        "decimals": null
                      }
                    }
                  }
                ],
                "width_mm": null,
                "align": "left"
              },
              {
                "name": "date",
                "heading": "DATE",
                "content": [
                  {
                    "field": {
                      "source": "row",
                      "key": "date",
                      "format": {
                        "unit": null,
                        "decimals": null
                      }
                    }
                  }
                ],
                "width_mm": null,
                "align": "left"
              }
            ],
            "heading": "top",
            "row_height_mm": 7.0,
            "cap_mm": 3.5,
            "outline_line_mm": 0.7,
            "cell_line_mm": 0.35,
            "filter": {
              "only": null,
              "text": []
            },
            "overrides": []
          },
          "place": {
            "anchor": {
              "corner": "bottom_left",
              "offset_mm": [0.0, 0.0]
            }
          }
        },
        {
          "id": "a0014tccqws59",
          "sheet": "e83x7sj5hy5nr",
          "kind": {
            "parts_list": {
              "of": {
                "source": "0bf9h1jj11dpn",
                "component": 0
              },
              "levels": "flat",
              "group_by": "part_number",
              "mass": {
                "unit": "kg",
                "decimals": 2
              },
              "press_in_hardware": true
            }
          },
          "table": {
            "columns": [
              {
                "name": "item",
                "heading": "ITEM",
                "content": [
                  {
                    "field": {
                      "source": "row",
                      "key": "item",
                      "format": {
                        "unit": null,
                        "decimals": null
                      }
                    }
                  }
                ],
                "width_mm": null,
                "align": "centre"
              },
              {
                "name": "quantity",
                "heading": "QTY",
                "content": [
                  {
                    "field": {
                      "source": "row",
                      "key": "quantity",
                      "format": {
                        "unit": null,
                        "decimals": null
                      }
                    }
                  }
                ],
                "width_mm": null,
                "align": "centre"
              },
              {
                "name": "name",
                "heading": "NAME",
                "content": [
                  {
                    "field": {
                      "source": "row",
                      "key": "name",
                      "format": {
                        "unit": null,
                        "decimals": null
                      }
                    }
                  }
                ],
                "width_mm": null,
                "align": "left"
              },
              {
                "name": "description",
                "heading": "DESCRIPTION",
                "content": [
                  {
                    "field": {
                      "source": "row",
                      "key": "description",
                      "format": {
                        "unit": null,
                        "decimals": null
                      }
                    }
                  }
                ],
                "width_mm": null,
                "align": "left"
              },
              {
                "name": "material",
                "heading": "MATERIAL",
                "content": [
                  {
                    "field": {
                      "source": "row",
                      "key": "material",
                      "format": {
                        "unit": null,
                        "decimals": null
                      }
                    }
                  }
                ],
                "width_mm": null,
                "align": "left"
              },
              {
                "name": "mass",
                "heading": "MASS",
                "content": [
                  {
                    "field": {
                      "source": "row",
                      "key": "mass",
                      "format": {
                        "unit": null,
                        "decimals": null
                      }
                    }
                  }
                ],
                "width_mm": null,
                "align": "right"
              },
              {
                "name": "ballooned",
                "heading": "BALLOONED",
                "content": [
                  {
                    "field": {
                      "source": "row",
                      "key": "ballooned",
                      "format": {
                        "unit": null,
                        "decimals": null
                      }
                    }
                  }
                ],
                "width_mm": null,
                "align": "centre",
                "printed": false
              }
            ],
            "heading": "top",
            "row_height_mm": 7.0,
            "cap_mm": 3.5,
            "outline_line_mm": 0.7,
            "cell_line_mm": 0.35,
            "filter": {
              "only": null,
              "text": []
            },
            "overrides": []
          },
          "place": {
            "anchor": {
              "corner": "top_right",
              "offset_mm": [0.0, 0.0]
            }
          }
        }
      ],
      "gdt_standard": "asme_y14_5_2018",
      "revisions": {
        "numbering": {
          "start": 1
        },
        "per_sheet": false,
        "rows": [
          {
            "id": "3xam7axvm3hat",
            "sheet": null,
            "revision": "1",
            "description": "First issue",
            "designer": "",
            "checker": "",
            "date": "",
            "hidden": false,
            "model_version": null
          }
        ],
        "issued": [],
        "tags": []
      }
    }
  ]
}