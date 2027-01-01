{
  "format": "solidcraft/98",
  "name": "Untitled",
  "units": "mm",
  "params": [],
  "features": [
    {
      "id": 1,
      "name": "Box1",
      "suppressed": false,
      "body_names": [
        "Plate"
      ],
      "requested_body_names": [
        "Plate"
      ],
      "param_names": [
        "d1",
        "d2",
        "d3"
      ],
      "type": "box",
      "corner": [0.0, 0.0, 0.0],
      "length": "60",
      "width": "40",
      "height": "10",
      "operation": "new_body"
    }
  ],
  "next_id": 2,
  "next_component_color_index": 0,
  "drawings": [
    {
      "format": "solidcraft-drawing/31",
      "id": "cxa59qmgn27bx",
      "name": "Saved ASME",
      "sources": [
        {
          "id": "0ev1rq4rt9cxc"
        }
      ],
      "units": "follow_model",
      "projection": "third",
      "language": "en",
      "line_group": "0.5",
      "text_height": 3.5,
      "sheets": [
        {
          "id": "a5f5rv7tf1f73",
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
            "source": "0ev1rq4rt9cxc",
            "component": 0
          },
          "excluded": {
            "count": false,
            "print": false
          }
        }
      ],
      "gdt_standard": "asme_y14_5_2018"
    }
  ]
}