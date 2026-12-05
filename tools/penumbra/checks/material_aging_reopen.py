#!/usr/bin/env python3
"""Check stable aging binding from before/after render.scene inventories."""
import argparse
import json
from pathlib import Path
import unittest


def target_key(value):
    required={"definition","feature","component","occurrence_path"}
    if not isinstance(value,dict) or set(value)!=required:
        raise ValueError("invalid stable target shape")
    d,f,c,p=(value[k] for k in ("definition","feature","component","occurrence_path"))
    if not isinstance(d,str) or not d or not isinstance(p,list):
        raise ValueError("invalid stable target definition or path")
    if any(type(x) is not int or not 0<=x<2**64 for x in (f,c,*p)):
        raise ValueError("invalid stable target identifiers")
    return d,f,c,tuple(p)


def inventory(scene):
    out={}
    ordinals=set()
    for b in scene["bodies"]:
        i=b["ordinal"]
        if type(i) is not int or i<0 or i in ordinals:
            raise ValueError("duplicate or invalid ordinal")
        ordinals.add(i)
        if b.get("stable_target") is not None:
            k=target_key(b["stable_target"])
            if k in out:
                raise ValueError("ambiguous stable occurrence")
            out[k]=b
    return out


def qualify(before, after, targets):
    """Report new ordinals without ever binding by transient ordinal or display name."""
    a,b=inventory(before),inventory(after)
    reports=[]
    seen=set()
    for target in targets:
        k=target_key(target)
        if k in seen:
            raise ValueError("duplicate requested aging target")
        seen.add(k)
        if k not in a:
            raise ValueError("target was absent before reopening")
        if k not in b:
            raise ValueError("target missing after reopening; no ordinal fallback")
        reports.append({"stable_target":target,"before_ordinal":a[k]["ordinal"],
                        "after_ordinal":b[k]["ordinal"],"display_name":b[k]["name"]})
    if not reports:
        raise ValueError("no supplied aging targets")
    return reports


class Tests(unittest.TestCase):
    def setUp(self):
        self.target={"definition":"Coupon","feature":42,"component":3,"occurrence_path":[1,11]}
        self.other=dict(self.target,occurrence_path=[1,12])
        self.wrap=lambda *items: {"bodies":[{"ordinal":i,"name":n,"stable_target":t} for i,n,t in items]}
        self.before=self.wrap((0,"First",self.target),(1,"Second",self.other))

    def test_follow_stable_occurrence_after_same_definition_reorder(self):
        after=self.wrap((0,"Second",self.other),(1,"Renamed",self.target))
        found=qualify(self.before,after,[self.target])[0]
        self.assertEqual((found["before_ordinal"],found["after_ordinal"],found["display_name"]),(0,1,"Renamed"))

    def test_removed_occurrence_never_rebinds_to_display_name_or_ordinal(self):
        with self.assertRaisesRegex(ValueError,"no ordinal fallback"):
            qualify(self.before,self.wrap((0,"First",self.other)),[self.target])

    def test_duplicate_identity_is_rejected(self):
        with self.assertRaisesRegex(ValueError,"ambiguous"):
            qualify(self.before,self.wrap((0,"First",self.target),(1,"Clone",self.target)),[self.target])

    def test_repeated_requested_target_does_not_generate_two_bindings(self):
        with self.assertRaisesRegex(ValueError,"duplicate requested"):
            qualify(self.before,self.before,[self.target,self.target])

    def test_feature_replacement_does_not_inherit_bindings(self):
        with self.assertRaisesRegex(ValueError,"no ordinal fallback"):
            qualify(self.before,self.wrap((0,"First",dict(self.target,feature=43))),[self.target])


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--self-test",action="store_true")
    p.add_argument("json",nargs="*",type=Path,help="before render.scene, after render.scene, and array of selected stable targets")
    args=p.parse_args()
    if args.self_test:
        result=unittest.TextTestRunner(verbosity=2).run(unittest.defaultTestLoader.loadTestsFromTestCase(Tests))
        raise SystemExit(int(not result.wasSuccessful()))
    if len(args.json)!=3:
        p.error("provide before/after inventories and selected stable targets")
    print(json.dumps(qualify(*(json.loads(x.read_text()) for x in args.json)),indent=2))
