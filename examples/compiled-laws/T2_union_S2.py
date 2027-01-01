"""Join the two verified IGES solids at their original placements."""
from iges_boolean import run


if __name__ == "__main__":
    run("join", "T2_union_S2")
