"""Verify the single-scene Penumbra material-library rendering."""
from pathlib import Path
import argparse
import json
import unittest
import numpy as np
import OpenEXR

def read(p):
    data=OpenEXR.File(str(p),separate_channels=True).channels()
    if set(data)!=set("RGBA"):raise ValueError("unexpected EXR channels")
    a=np.stack([data[k].pixels for k in "RGBA"],axis=2).astype(float)
    if not np.isfinite(a).all():raise ValueError("invalid EXR scalars")
    return a

def directional(a,step):
    y,x=a.shape
    z=(a-a.mean())*np.hanning(y)[:,None]*np.hanning(x)[None,:]
    energy=abs(np.fft.fft2(z))**2
    fy=np.fft.fftfreq(y)[:,None];fx=np.fft.fftfreq(x)[None,:]
    energy[np.hypot(fx,fy)<2/x]=0
    mx=np.sum(energy*fx*fx);my=np.sum(energy*fy*fy)
    if mx+my<=1e-10:raise ValueError("missing directional finish")
    yi,xi=np.unravel_index(energy.argmax(),energy.shape)
    return float(mx/(mx+my)),float(step/np.hypot(fx[0,xi],fy[yi,0]))

# The generated base-color tile has twelve main growth bands along U, and
# the saved planar frame maps a tile to 20 mm. Orthogonal crops must match
# this absolute scale, not just match each other.
WOOD_PITCH_MM = 20.0 / 12
FDM_PITCH_MM = 0.20


def resolved_pitch(signal, pixel_mm, axis):
    """Estimate the directional period on a finer grid than the 2-D FFT."""
    profile = signal.mean(axis=1-axis, dtype=np.float64)
    profile = (profile-profile.mean()) * np.hanning(profile.size)
    size = 32 * profile.size
    spectrum = np.abs(np.fft.rfft(profile, size))
    # Do not let the response to the DC/Hann lobe masquerade as real grain.
    spectrum[:2*size//profile.size] = 0.
    peak = int(spectrum.argmax())
    if not peak or spectrum[peak] <= 1e-10:
        raise ValueError("missing resolved directional period")
    return pixel_mm * size / peak


def verify_wood_pitch(wood_x, wood_y, step):
    pitches = [resolved_pitch(wood_x, step, 1), resolved_pitch(wood_y, step, 0)]
    if not all(abs(p/WOOD_PITCH_MM-1) <= .045 for p in pitches):
        raise ValueError(f"absolute wood world scale lost: {pitches} mm; expected {WOOD_PITCH_MM:.5f} mm")
    return pitches


def check(p):
    for suffix in ["png","exr"]:
        if (p/f"all-finishes.{suffix}").read_bytes()!=(p/f"reopened.{suffix}").read_bytes():
            raise ValueError(f"{suffix} changed after reopening")
    def front(k):
        a=read(p/f"{k}.exr")
        if a.shape!=(192,192,4):raise ValueError("unexpected macro dimensions")
        a=a[32:160,32:160,:]
        if (a[:,:,3]!=1).any():raise ValueError("unexpected transparent crop")
        return a[:,:,:3]
    tint=np.array([.2126,.7152,.0722])
    wood_x_img, wood_y_img = (front(k)@tint for k in ("wood-x", "wood-y"))
    wood_x=directional(wood_x_img,8.8/192)
    wood_y=directional(wood_y_img,8.8/192)
    if wood_x[0]<.90 or wood_y[0]>.10 or abs(wood_x[1]/wood_y[1]-1)>.01:
        raise ValueError(f"lost orthogonal wood grain or world scale: {wood_x}, {wood_y}")
    wood_pitch = verify_wood_pitch(wood_x_img, wood_y_img, 8.8/192)
    pla=front("pla"); flat=front("pla-control")
    signal=(pla-flat)@tint
    relief=directional(signal,6.4/192)
    pitch=resolved_pitch(signal,6.4/192,1)
    if (abs(relief[1]/FDM_PITCH_MM-1)>.08 or relief[0]<.90
            or abs(pitch/FDM_PITCH_MM-1)>.04):
        raise ValueError(f"lost PLA pitch or direction: {relief}, resolved {pitch:.5f} mm")
    return dict(png_exr_reopen_exact=True,wood_x_gradient_energy=wood_x[0],
       wood_y_gradient_energy=wood_y[0],wood_dominant_pitch_mm=[wood_x[1],wood_y[1]],
       wood_absolute_pitch_mm=wood_pitch,wood_expected_pitch_mm=WOOD_PITCH_MM,
       fdm_x_gradient_energy=relief[0],fdm_pitch_mm=relief[1],fdm_resolved_pitch_mm=pitch,
       fdm_relative_residual=float(np.linalg.norm(pla-flat)/np.linalg.norm(flat)))

class PitchTests(unittest.TestCase):
    @staticmethod
    def panel(pitch):
        step = 8.8/192
        x = np.arange(128)*step
        signal = .18 + .04*np.sin(2*np.pi*x/pitch)
        img = np.broadcast_to(signal, (128,128))
        return img, img.T, step

    def test_expected_scale_in_both_orientations(self):
        for pitch in verify_wood_pitch(*self.panel(WOOD_PITCH_MM)):
            self.assertAlmostEqual(pitch, WOOD_PITCH_MM, delta=.025)

    def test_common_scale_error_that_passes_relative_gate_is_rejected(self):
        for wrong in (.78, 1.15):
            with self.subTest(wrong=wrong):
                x,y,step = self.panel(WOOD_PITCH_MM*wrong)
                a,b = directional(x,step), directional(y,step)
                self.assertGreater(a[0],.9)
                self.assertLess(b[0],.1)
                self.assertAlmostEqual(a[1], b[1])
                with self.assertRaisesRegex(ValueError, "absolute wood world scale"):
                    verify_wood_pitch(x,y,step)

    def test_flat_signal_has_no_physical_period(self):
        with self.assertRaisesRegex(ValueError, "missing resolved directional period"):
            resolved_pitch(np.ones((128,128)), .04, 1)


if __name__=="__main__":
    cli=argparse.ArgumentParser(description=__doc__)
    cli.add_argument("backend",type=Path,nargs="*")
    cli.add_argument("--self-test",action="store_true")
    a=cli.parse_args()
    if a.self_test:
        suite = unittest.defaultTestLoader.loadTestsFromTestCase(PitchTests)
        raise SystemExit(not unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful())
    if not a.backend:
        cli.error("provide one or more native fixture directories")
    print(json.dumps({x.name:check(x) for x in a.backend},indent=2))
