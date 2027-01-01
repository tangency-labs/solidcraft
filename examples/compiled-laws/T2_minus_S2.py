"""Remove the verified S2 IGES solid from the verified T2 IGES solid."""
from iges_boolean import run


if __name__ == "__main__":
    run("cut", "T2_minus_S2")
