#!/usr/bin/env python3
"""Check independent linear film evidence for the 50-body dispersed-glass fixture."""
from pathlib import Path
import argparse
import json
import numpy as np
from check_hires import Master

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("parent", type=Path, help="directory containing radeon and software output directories")
o = parser.parse_args().parent
answer={}
for backend in ('radeon','software'):
 p=o/backend
 if not (p/'distributed-50-last-tint.exr').is_file():
    raise SystemExit(f'missing distributed optical export for {backend}')
 def read(k):
    m=Master(p/(k+'.exr'))
    try: return np.stack(list(m.rows())).astype('float64')
    finally: m.close()
 a,b,c=[read(k) for k in ('distributed-50','distributed-control','distributed-50-last-tint')]
 same={ext:(p/('distributed-50.'+ext)).read_bytes()==(p/('distributed-50-reversed.'+ext)).read_bytes() for ext in ('png','exr')}
 assert all(same.values())
 assert np.array_equal(a[:,:,3],b[:,:,3]) and np.array_equal(a[:,:,3],c[:,:,3])
 mse=lambda q,r: float(np.sqrt(np.mean((q[:,:,:3]-r[:,:,:3])**2)))
 scaled=mse(a,b)
 changed=(a[:,:,:3]!=c[:,:,:3]).any(axis=-1)
 assert scaled < 0.0003,(backend,scaled)
 assert changed.sum()>100
 answer[backend]=dict(reversed_input_byte_identical=same,pixels_with_changed_rgb_last_tint=int(changed.sum()),
                      control_vs_dispersed_linear_rgb_rmse=scaled,peak_absolute_difference=float(np.max(np.abs(a-b))),
                      alpha_exact=True,output_pixels=list(a.shape[1::-1]))
assert answer
print(json.dumps(answer,indent=2))
