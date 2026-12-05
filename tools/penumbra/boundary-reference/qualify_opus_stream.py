"""Private 8K raw master verification on sealed, identity-bound bytes.

This is an isolated Linux qualification helper. It does not render,
invoke OIDN or publish/manipulate source artifacts. It consumes only a
completed current-generation frame ledger and verifies the entire staged
master against the previous region gate before yielding a read-only
descriptor that a later derivative producer can consume.
"""
from contextlib import contextmanager
import fcntl
import hashlib
import os
from pathlib import Path
import stat

from qualify_opus_regions import (
    FRAME, TILE, SAMPLES, Refused, child, need, read_json, expected_job, digest,
    diagnostics, tiles,
)

# Native RGBA32F is ~506 MiB before EXR row headers. Bound scratch length
# rather than accepting arbitrary input and threatening RAM on a small PC.
MAX_EXR_BYTES = 16 * FRAME[0] * FRAME[1] + (32 << 20)
SEALS = fcntl.F_SEAL_WRITE | fcntl.F_SEAL_GROW | fcntl.F_SEAL_SHRINK | fcntl.F_SEAL_SEAL


def fp(value):
    return value.st_dev, value.st_ino, value.st_size, value.st_mtime_ns, value.st_ctime_ns


@contextmanager
def seal_master(path, expected):
    """Stream exact EXR bytes into an anonymous kernel-sealed file.

    Keep both handles local. No path in the supplied private directory is
    passed to the derivative producer after identity has been verified.
    """
    fd = output = None
    try:
        try:
            fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC)
            output = os.memfd_create("penumbra-qualified-linear", os.MFD_CLOEXEC | os.MFD_ALLOW_SEALING)
        except (OSError, AttributeError) as e:
            raise Refused("cannot obtain read-only private master snapshot") from e
        first = os.fstat(fd)
        need(stat.S_ISREG(first.st_mode) and 0 < first.st_size <= MAX_EXR_BYTES,
             "raw master shape or scratch budget refused")
        sha = hashlib.sha256()
        total = 0
        while chunk := os.read(fd, 1 << 20):
            total += len(chunk)
            need(total <= first.st_size, "raw master changed during staging")
            sha.update(chunk)
            pending = memoryview(chunk)
            while pending:
                n = os.write(output, pending)
                need(n > 0, "could not stage complete raw master")
                pending = pending[n:]
        # fstat plus path identity catches interrupted/replaced masters even
        # when the opened old inode itself happened to have complete bytes.
        need(total == first.st_size and fp(os.fstat(fd)) == fp(first) and
             fp(os.stat(path, follow_symlinks=False)) == fp(first),
             "raw master replaced, interrupted or modified during staging")
        need(sha.hexdigest() == digest(expected), "raw master changed against completion ledger")
        try:
            fcntl.fcntl(output, fcntl.F_ADD_SEALS, SEALS)
        except OSError as e:
            raise Refused("raw master snapshot could not be sealed") from e
        need(fcntl.fcntl(output, fcntl.F_GET_SEALS) & SEALS == SEALS,
             "raw master snapshot is not immutable")
        os.lseek(output, 0, os.SEEK_SET)
        yield output, first, sha.hexdigest()
    finally:
        if fd is not None:
            os.close(fd)
        if output is not None:
            os.close(output)


def check_run_ledger(ledger, generation, pin, job):
    need(type(generation) is int and generation > 0 and
         type(ledger.get("generation")) is int and ledger["generation"] == generation and
         ledger.get("schema") == "penumbra-opus-v-stream-v1" and
         ledger.get("manifest_sha256") == pin and expected_job(ledger.get("job")) == job,
         "stale or foreign full-frame generation")
    need(ledger.get("phase") == "Completed" and ledger.get("interrupted") is False
         and ledger.get("replaced") is False, "full-frame stream interrupted, replaced or incomplete")
    diagnostics(ledger.get("diagnostics"))
    # Whole raster order is part of the proof. A mere completion counter is
    # not enough: missing/duplicated/out-of-order tiles must refuse.
    grid = [[x,y] for y in range(0,FRAME[1],TILE[1]) for x in range(0,FRAME[0],TILE[0])]
    passes = ledger.get("tiles")
    need(type(passes) is list and len(passes) == len(grid), "full-frame stream tile ledger incomplete")
    for origin, entry in zip(grid,passes,strict=True):
        need(type(entry) is dict and entry.get("origin") == origin and
             type(entry.get("sample_ordinals_completed")) is int and entry["sample_ordinals_completed"] == SAMPLES
             and entry.get("state") == "Complete",
             "whole-frame ledger lost, duplicated or reordered native work")
    return len(grid)


@contextmanager
def sealed_qualified_master(manifest, regions, stream_receipt, current_generation):
    """Yield the *same sealed* bytes that were independently checked.

    The caller must pass the descriptor with subprocess(pass_fds=(fd,))
    and use /proc/self/fd/FD, not resolve/reopen the authored path. Once
    the context ends, the descriptor is gone. This only authorizes staging
    for later denoiser evaluation, never acceptance or delivery of output.
    """
    need(not manifest.is_symlink(), "manifest must be in the private receipt root")
    pin, job, records = tiles(manifest, regions)
    root = manifest.resolve().parent
    ledger_path = child(root, stream_receipt)
    ledger_identity = fp(ledger_path.stat())
    ledger, ledger_sha = read_json(ledger_path)
    need(fp(ledger_path.stat()) == ledger_identity, "stream receipt changed during capture")
    check_run_ledger(ledger, current_generation, pin, job)
    raw = child(root, ledger.get("raw_exr"))
    exr_sha = digest(ledger.get("raw_exr_sha256"))
    need(ledger.get("snapshot_exr_sha256") == exr_sha,
         "stream ledger not bound to the exact closed EXR")
    with seal_master(raw, exr_sha) as (descriptor, raw_identity, sha):
        # Feed the decoder the sealed descriptor path rather than reopening
        # the mutable original path. It gets byte-for-byte identical data.
        try:
            verify_master_bytes(Path(f"/proc/self/fd/{descriptor}"), records)
        except Refused:
            raise
        except (RuntimeError, ValueError, OSError, ImportError) as e:
            raise Refused("sealed raw master could not be decoded completely") from e
        need(fp(os.stat(raw, follow_symlinks=False)) == fp(raw_identity),
             "authored raw master was replaced during qualification")
        # A stopped or restarted render may replace only the job ledger
        # while leaving its raw artifact readable. Refuse that case as well.
        _, current_ledger_sha = read_json(child(root, stream_receipt))
        _, current_manifest_sha = read_json(manifest)
        need(current_ledger_sha == ledger_sha and fp(ledger_path.stat()) == ledger_identity
             and current_manifest_sha == pin, "stream receipt or manifest changed during qualification")
        yield descriptor, {
            "qualified_regions":len(records), "raw_master_verified":True,
            "denoise_candidate_eligible":True, "export_permitted":False,
            "user_delivery_permitted":False, "raw_master_generation":current_generation,
            "master_sha256":sha,
        }
        need(fp(os.stat(raw, follow_symlinks=False)) == fp(raw_identity),
             "authored raw master was replaced while staging derivative")
        _, current_ledger_sha = read_json(child(root, stream_receipt))
        _, current_manifest_sha = read_json(manifest)
        need(current_ledger_sha == ledger_sha and fp(ledger_path.stat()) == ledger_identity
             and current_manifest_sha == pin, "stream receipt or manifest changed while staging derivative")


def verify_master_bytes(master, records):
    """Decode and check a sealed descriptor with the existing no-reopen verifier.

    Kept separate from disk/source validation to permit exact stream tests.
    """
    import OpenEXR
    import numpy as np
    with OpenEXR.File(str(master), separate_channels=True) as image:
        need(len(image.parts) == 1, "master must be a single EXR part")
        header, channels = image.header(), image.channels()
        expected = [[0,0],[FRAME[0]-1,FRAME[1]-1]]
        need(all(np.array_equal(header.get(k),expected) for k in ("dataWindow","displayWindow")),
             "sealed master is not native full frame")
        need(set(channels) == set("RGBA") and all(
            c.pixels.dtype == np.float32 and c.pixels.shape == (FRAME[1],FRAME[0])
            and getattr(c,"xSampling",1) == getattr(c,"ySampling",1) == 1
            for c in channels.values()), "sealed master is not full-res float32 RGBA")
        for y in range(0,FRAME[1],128):
            s = slice(y,y+128)
            alpha = channels["A"].pixels[s]
            need(np.isfinite(alpha).all() and (alpha>=0).all() and (alpha<=1).all(), "sealed master alpha invalid")
            for c in "RGB":
                p=channels[c].pixels[s]
                need(np.isfinite(p).all() and (p>=0).all() and not np.any(p[alpha==0]),
                     "sealed master linear RGB invalid")
        for (x,y,w,h), raw in records.items():
            ref=np.frombuffer(raw,dtype="<u4").reshape(h,w,4)
            for i,c in enumerate("RGBA"):
                need(np.array_equal(ref[:,:,i],channels[c].pixels[y:y+h,x:x+w].view(np.uint32)),
                     "sealed master disagrees with a qualified native tile")
