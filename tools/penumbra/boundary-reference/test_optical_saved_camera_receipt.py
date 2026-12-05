import hashlib
import struct
import unittest

from optical_saved_camera_receipt import (CapturePins, DIMS, FILM, UNIFORM_BYTES,
                                          check_capture, primary_probe_window)


def fixture(*, sobol=1., lens=0., size=(40,36)):
    out = bytearray(UNIFORM_BYTES)
    struct.pack_into("<4f",out,0,0,0,7,1)
    struct.pack_into("<4f",out,16,3,0,0,sobol)
    struct.pack_into("<4f",out,32,0,2,0,19.)
    struct.pack_into("<4f",out,48,0,0,1,0)
    struct.pack_into("<f",out,92,lens)
    struct.pack_into("<4I",out,DIMS,*size,37,0)
    struct.pack_into("<4I",out,FILM,*size,0,0)
    data = dict(document=b"test-sc",frame=b"test immutable rebasing and generation",
                triangles=bytes(144),tree=bytes(32),uniforms=bytes(out))
    pins = CapturePins(*(hashlib.sha256(v).hexdigest() for v in data.values()))
    return pins,data


class SavedShotTests(unittest.TestCase):
    def test_pins_bind_camera_to_geometry_and_complete_coordinate_frame(self):
        pins,data = fixture()
        capture = check_capture(pins,**data)
        self.assertEqual(capture.sampler,"sobol")
        self.assertEqual(capture.window,(40,36,0,0,40,36,37,0))
        for field in data:
            with self.subTest(field=field), self.assertRaisesRegex(ValueError,"pin mismatch"):
                check_capture(pins,**{**data,field:data[field]+b"!"})

    def test_region_preserves_all_other_bits_including_sobol_lens_and_full_film(self):
        pins,data = fixture(lens=.125)
        capture = check_capture(pins,**data)
        region = primary_probe_window(capture,5,7,3,8,2)
        self.assertEqual(struct.unpack_from("<4I",region,DIMS),(3,8,37,2))
        self.assertEqual(struct.unpack_from("<4I",region,FILM),(40,36,5,7))
        for i,(before,after) in enumerate(zip(data["uniforms"],region)):
            if not (DIMS<=i<DIMS+16 or FILM<=i<FILM+16):
                self.assertEqual(before,after)
        with self.assertRaisesRegex(ValueError,"pin mismatch"):
            check_capture(pins,**{**data,"uniforms":region})

    def test_exact_pins_alone_cannot_admit_bad_sampler_or_lens(self):
        for changed in ({"sobol":2.},{"lens":-1.},{"lens":float("nan")},{"size":(0,40)}):
            with self.subTest(changed=changed), self.assertRaises(ValueError):
                pins,data = fixture(**changed)
                check_capture(pins,**data)

    def test_self_consistent_pcg_substitution_is_not_authored_sobol(self):
        saved,_ = fixture()
        _,changed = fixture(sobol=0.)
        with self.assertRaisesRegex(ValueError,"pin mismatch"):
            check_capture(saved,**changed)
        pins,data = fixture()
        with self.assertRaisesRegex(ValueError,"exceeds"):
            primary_probe_window(check_capture(pins,**data),39,0,2,1,0)
