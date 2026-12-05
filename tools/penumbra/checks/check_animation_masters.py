"""Audit an ordered native raw animation export against a trusted offline ledger."""
import argparse
import json
from pathlib import Path
import re
import sys

from check_hires import audit_master
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from opus_release_gates import read, need  # bounded snapshot with SHA pin

SHA256 = re.compile(r"[0-9a-f]{64}")
FIELDS = {"schema", "scene_sha256", "width", "height", "fps", "frame_count", "frames"}
FRAME = {"index", "pose_sha256", "exr_sha256"}


def integer(value, low, high):
    return type(value) is int and low <= value <= high


def digest(value):
    return isinstance(value, str) and SHA256.fullmatch(value) is not None


def match_pose_plan(data, path, trusted_sha256):
    """Compare an independent pre-render pose plan, not actual GPU execution."""
    need(digest(trusted_sha256), "a trusted pose-plan digest is required")
    plan = read(path, trusted_sha256, limit=1 << 20)
    need(set(plan) == (FIELDS - {"frames"}) | {"poses"}, "invalid pose plan shape")
    for field in FIELDS - {"frames"}:
        need(type(plan[field]) is type(data[field]) and plan[field] == data[field],
             "pose plan identity or timeline differs")
    poses = plan["poses"]
    need(type(poses) is list and len(poses) == data["frame_count"]
         and all(digest(pose) for pose in poses), "invalid pose plan entries")
    need(poses == [frame["pose_sha256"] for frame in data["frames"]],
         "export claims a different ordered pose plan")


def audit(ledger, trusted_sha256, directory, *, pose_plan=None, pose_plan_pin=None):
    need(digest(trusted_sha256), "a trusted ledger digest is required")
    data = read(ledger, trusted_sha256, limit=1 << 20)
    need(set(data) == FIELDS and type(data["schema"]) is int and data["schema"] == 1
         and digest(data["scene_sha256"]), "invalid ledger identity")
    width, height, fps, count = (data[key] for key in ("width", "height", "fps", "frame_count"))
    need(integer(width, 1, 7680) and integer(height, 1, 4320)
         and integer(fps, 1, 120) and integer(count, 3, 1440), "invalid image or timeline bounds")
    frames = data["frames"]
    need(type(frames) is list and len(frames) == count, "incomplete frame ledger")
    names = {f"frame-{i:04d}.exr" for i in range(count)}
    need({p.name for p in directory.glob("*.exr")} == names, "missing or unexpected raw frames")
    for i, frame in enumerate(frames):
        need(type(frame) is dict and set(frame) == FRAME and type(frame["index"]) is int
             and frame["index"] == i and digest(frame["pose_sha256"]) and digest(frame["exr_sha256"]),
             "invalid or reordered ledger frame")
    need((pose_plan is None) == (pose_plan_pin is None), "pose plan and digest must be paired")
    if pose_plan is not None:
        match_pose_plan(data, pose_plan, pose_plan_pin)
    total_bytes = 0
    for i, frame in enumerate(frames):
        # The sequence numbering is derived solely from the absolute timeline,
        # not from a path in a manifest. Repeated static content is legitimate.
        path = directory / f"frame-{i:04d}.exr"
        need(not path.is_symlink(), "symbolic links are not raw sequence files")
        report = audit_master(path, (width, height), frame["exr_sha256"], nofollow=True)
        total_bytes += report["bytes"]
    return {"raw_frames_verified": count, "dimensions": [width, height], "fps": fps,
            "scene_sha256": data["scene_sha256"], "raw_bytes": total_bytes,
            "independent_pose_plan_matched": pose_plan is not None,
            "temporal_quality_verified": False, "native_pose_execution_verified": False}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("ledger", type=Path)
    parser.add_argument("trusted_sha256")
    parser.add_argument("directory", type=Path)
    parser.add_argument("--pose-plan", type=Path)
    parser.add_argument("--pose-plan-pin")
    args = parser.parse_args()
    try:
        result = audit(args.ledger, args.trusted_sha256, args.directory,
                       pose_plan=args.pose_plan, pose_plan_pin=args.pose_plan_pin)
    except (ValueError, OSError):
        parser.exit(2, "Raw animation receipt refused; check the pinned ledger and exact EXR sequence.\n")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
