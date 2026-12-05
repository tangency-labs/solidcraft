#!/usr/bin/env python3
"""Check the Querry Cu70Zn30 reference; never infer the alloy of the S2 part.

Six source rows bracket the three Penumbra wavelengths. The source table is
RefractiveIndex.INFO's CC0 transcription of Querry, report ADA158623:
https://github.com/polyanskiy/refractiveindex.info-database/blob/main/database/data/other/alloys/Cu-Zn/nk/Querry-Cu70Zn30.yml
Matched-index images isolate one interface's angular energy independently of
the glass slab; actual-index images check order invariance and attenuation.
"""
import argparse
import json
from pathlib import Path
import numpy as np
from check_rough_bonded_contact import integrate, read

ROWS = np.array([
    [0.4800, 0.816, 2.046],
    [0.4900, 0.745, 2.145],
    [0.5800, 0.468, 3.059],
    [0.5900, 0.460, 3.159],
    [0.6500, 0.444, 3.695],
    [0.6600, 0.445, 3.778],
])
WAVELENGTH_NM = [656.2725, 587.5618, 486.1327]
SOURCE_SHA256 = "43d00547dd1d9b1bbbf21e7dd887f59fec7325d8d7cbdd4ccc27d0668ae8b60b"
IOR = 1.51
ALPHA = 0.32**2


def constants():
    return [np.interp(np.array(WAVELENGTH_NM)/1000, ROWS[:,0], ROWS[:,i]) for i in (1,2)]


def verify(folder):
    receipt = json.loads((folder/"scope.json").read_text())
    assert receipt["dataset"] == "Querry 1985 Cu70Zn30"
    assert receipt["source_sha256"] == SOURCE_SHA256 and receipt["wavelength_nm"] == WAVELENGTH_NM
    assert receipt["authored_opus_material"] is False and receipt["actual_s2_geometry"] is False
    assert receipt["coefficient_per_mm"] == [0.0004, 0.00025, 0.0001]
    assert abs(receipt["glass_ior"] - IOR) < 1e-6 and abs(receipt["alpha"] - ALPHA) < 1e-6
    n,k = constants()
    np.testing.assert_allclose(receipt["n"], n, atol=1e-7, rtol=0)
    np.testing.assert_allclose(receipt["k"], k, atol=4e-7, rtol=0)
    env = read(folder/"reference-environment.exr")[..., :3].mean(axis=(0, 1), dtype=np.float64)
    results = {}
    for stem,angle in (("relative-normal",0.),("relative-oblique",0.42)):
        fine = integrate(angle, 220, 896, n/IOR, k/IOR, ALPHA)
        medium = integrate(angle, 160, 640, n/IOR, k/IOR, ALPHA)
        assert np.max(np.abs(fine-medium)) < 1e-9 and np.all((0 < fine) & (fine < 1))
        observed = read(folder/f"{stem}.exr")[..., :3].mean(axis=(0, 1), dtype=np.float64)
        expected = fine * env
        err = float(np.max(np.abs(observed-expected)))
        assert err < .003, (stem,observed,expected,err)
        wrong_air = integrate(angle, 160, 640, n, k, ALPHA)*env
        air_error = float(np.max(np.abs(observed-wrong_air)))
        assert air_error > .06, (stem,air_error)
        results[stem] = {"observed":observed.tolist(),"expected":expected.tolist(),
                         "max_absolute_error":err,"max_error_if_air_used":air_error}
    s2 = "s2-parameters-synthetic"
    for ext in ("exr","png"):
        assert (folder/f"{s2}.{ext}").read_bytes() == (folder/f"{s2}-reordered.{ext}").read_bytes()
    loss = read(folder/f"{s2}.exr")
    clean = read(folder/f"{s2}-lossless.exr")
    assert np.array_equal(loss[...,3],clean[...,3])
    delta = clean[...,:3]-loss[...,:3]
    assert delta.min()>-2e-6 and delta.mean(axis=(0,1)).min() > .001
    results["attenuation"]={"min_delta":float(delta.min()),"mean_deltas":delta.mean(axis=(0,1)).tolist()}
    return results

if __name__ == "__main__":
    cli=argparse.ArgumentParser(description=__doc__)
    cli.add_argument("folder",type=Path)
    print(json.dumps(verify(cli.parse_args().folder),indent=2))
