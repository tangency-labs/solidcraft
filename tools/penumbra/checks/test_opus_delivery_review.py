"""Fail-closed Opus delivery evidence contract and independent review tests.

This validates evidence linkage and scope, not the authenticity of numbers
reported by an image analyzer or device capture.
"""
from pathlib import Path
import math
import re
import sys
import unittest

sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from opus_release_gates import Refused,need
from opus_storyboard_gate import SHOTS,FPS,DIMENSIONS


def sha(value):
    return isinstance(value,str) and re.fullmatch(r"[a-f0-9]{64}",value) is not None


def finite(value):
    return type(value) in (float,int) and math.isfinite(value)


def temporal_regions(value):
    expected={"motion","static","hard_edge"}
    if not isinstance(value,dict) or set(value)!=expected:
        return False
    # Expected upstream analyzer measurements are relative to the raw,
    # motion-aligned reference, not a comparison of absolute brightness
    # between intentional animation frames. Conservative initial review
    # gates: no extra ghost/flicker per region; positive analyzed coverage;
    # reject summaries whose comparison has no supporting pixels.
    for region in value.values():
        if not isinstance(region,dict):
            return False
        pixels=region.get("support_pixels")
        g,f=region.get("extra_ghosting"),region.get("extra_flicker")
        if not (type(pixels) is int and pixels>0 and finite(g) and finite(f) and g<=0 and f<=0):
            return False
    return True


def review(evidence, expected_scene, expected_engine, *, still=False):
    """Only whole, scene/engine-pinned renders qualify; missing records refuse."""
    need(sha(expected_scene) and sha(expected_engine),"need trusted scene and engine pins")
    need(evidence.get("scene_sha256")==expected_scene and
         evidence.get("engine_sha256")==expected_engine,"wrong source scene or engine")
    need(evidence.get("profile")=="authored-opus-v" and evidence.get("source")=="native" and
         evidence.get("renderer")=="penumbra" and evidence.get("device_class")=="radeon-vulkan",
         "not native authored Penumbra Radeon evidence")
    dims=(7680,4320) if still else DIMENSIONS
    need(evidence.get("dimensions")==list(dims) and evidence.get("upscaled") is False,
         "wrong native film dimensions or upscale")
    expected = ["still"] if still else [s[0] for s in SHOTS for _ in range(s[1]*FPS)]
    need(still or evidence.get("fps")==FPS,"wrong delivery cadence")
    rows=evidence.get("frames")
    need(isinstance(rows,list) and len(rows)==len(expected),"incomplete delivery")
    exposure = None
    raw_seen, outputs_seen = set(),set()
    for i,(r,name) in enumerate(zip(rows,expected)):
        need(isinstance(r,dict) and type(r.get("index")) is int and
             r["index"]==i and r.get("shot")==name,"lost, reordered or substituted shot/frame")
        need(r.get("raw_format")=="exr" and sha(r.get("raw_sha256")) and sha(r.get("denoised_sha256"))
             and r["raw_sha256"]!=r["denoised_sha256"] and r.get("denoise_input_sha256")==r["raw_sha256"],
             "no linked linear EXR master and denoised derivative")
        need(r["raw_sha256"] not in raw_seen and r["denoised_sha256"] not in outputs_seen,
             "duplicate frame evidence")
        raw_seen.add(r["raw_sha256"])
        outputs_seen.add(r["denoised_sha256"])
        ev=r.get("exposure_ev")
        need(finite(ev) and (exposure is None or ev==exposure),"untracked display exposure change")
        exposure=ev
        need(r.get("native_completed") is True and r.get("denoise_validated") is True and
             r.get("coverage_complete") is True and r.get("alpha_preserved") is True and
             type(r.get("valid_pixels")) is int and r["valid_pixels"]==dims[0]*dims[1],
             "missing full-resolution validity/coverage")
        spp=r.get("spp")
        need(type(spp) is int and spp>=64,"insufficient verified samples for this review")
        expected_pair=i>0 and expected[i-1]==name
        t=r.get("temporal_pair")
        if expected_pair:
            need(isinstance(t,dict) and t.get("prev_raw_sha256")==rows[i-1]["raw_sha256"] and
                 t.get("prev_denoised_sha256")==rows[i-1]["denoised_sha256"] and
                 t.get("shot_full_frame") is True and temporal_regions(t.get("regions")) and
                 t.get("no_excess_flicker") is True and t.get("no_ghosting") is True,
                 "missing or failing whole-shot temporal pair")
        else:
            need(t is None,"temporal evidence must not cross a cut or compare a still")
    need(not raw_seen.intersection(outputs_seen),"raw frame reused as a denoised derivative")
    return {"frames":len(rows),"temporal_pairs":len(rows)-(1 if still else len(SHOTS)),
            "scope":"evidence_contract_not_image_or_device_attestation"}


def fake(still=False):
    import hashlib
    rows=[]
    for i,name in enumerate(["still"] if still else [s[0] for s in SHOTS for _ in range(s[1]*FPS)]):
        h=lambda kind: hashlib.sha256(f"{kind}-{i}".encode()).hexdigest()
        frame=dict(index=i,shot=name,raw_format="exr",raw_sha256=h("raw"),
                   denoised_sha256=h("oidn"),denoise_input_sha256=h("raw"),spp=64,
                   alpha_preserved=True,native_completed=True,denoise_validated=True,
                   coverage_complete=True,valid_pixels=(7680*4320 if still else 3840*2160),exposure_ev=0.)
        if i and rows[-1]["shot"]==name:
            frame["temporal_pair"]=dict(prev_raw_sha256=rows[-1]["raw_sha256"],
                          prev_denoised_sha256=rows[-1]["denoised_sha256"],shot_full_frame=True,
                          regions={k:dict(support_pixels=100,extra_ghosting=0.,extra_flicker=0.)
                                   for k in ("motion","static","hard_edge")},
                          no_excess_flicker=True,no_ghosting=True)
        rows.append(frame)
    return dict(dimensions=[7680,4320] if still else list(DIMENSIONS),
                scene_sha256="b"*64,engine_sha256="c"*64, profile="authored-opus-v",source="native",
                renderer="penumbra",device_class="radeon-vulkan",upscaled=False,fps=FPS,frames=rows)


class OpusDeliveryReview(unittest.TestCase):
    def accept(self,evidence,still=False):
        return review(evidence,"b"*64,"c"*64,still=still)

    def test_complete_plan_and_still_are_different_contracts(self):
        self.assertEqual(self.accept(fake())["temporal_pairs"],1434)
        self.assertEqual(self.accept(fake(True),True)["frames"],1)
        with self.assertRaisesRegex(Refused,"dimensions"):
            self.accept(fake(True))

    def test_still_source_exact_pins_and_resolution(self):
        for key,bad in (("engine_sha256","a"*64),("scene_sha256","a"*64),("profile","compatibility"),
                        ("device_class","software-vulkan"),("upscaled",True)):
            with self.subTest(key=key),self.assertRaises(Refused):
                self.accept(fake(True) | {key:bad},True)

    def test_reject_exposure_drift_incomplete_coverage_preview_or_unlinked_denoise(self):
        for key,bad in (("spp",16),("valid_pixels",1),("exposure_ev",.02),
                        ("denoise_input_sha256","a"*64),("alpha_preserved",False)):
            with self.subTest(key=key),self.assertRaises(Refused):
                sample=fake()
                sample["frames"][597][key]=bad
                self.accept(sample)

    def test_temporal_check_required_in_tail_and_must_not_cross_cut(self):
        for index in (191,192,1439):
            with self.subTest(index=index),self.assertRaisesRegex(Refused,"temporal"):
                sample=fake()
                sample["frames"][index]["temporal_pair"]=sample["frames"][191]["temporal_pair"].copy()
                sample["frames"][index]["temporal_pair"]["shot_full_frame"]=False
                self.accept(sample)

    def test_motion_and_hard_edges_need_measurable_nonregressing_support(self):
        for role,key,bad in (("motion","support_pixels",0),("static","extra_flicker",.01),
                             ("hard_edge","extra_ghosting",.01)):
            with self.subTest(role=role,key=key),self.assertRaisesRegex(Refused,"temporal"):
                sample=fake()
                sample["frames"][597]["temporal_pair"]["regions"][role][key]=bad
                self.accept(sample)

    def test_cannot_infer_delivery_from_framing_count(self):
        with self.assertRaisesRegex(Refused,"incomplete"):
            self.accept(fake() | {"frames":[]})
        with self.assertRaisesRegex(Refused,"reordered"):
            sample=fake()
            sample["frames"][704]["shot"]="establish"
            self.accept(sample)


if __name__=="__main__":
    unittest.main()
