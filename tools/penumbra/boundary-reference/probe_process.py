"""Bound blocking request/response exchanges with native probes."""

from contextlib import contextmanager
import math
import subprocess
from threading import Event, Timer


@contextmanager
def probe_process(argv, *, seconds=60):
    """Stop only this probe on timeout, and reap it even on protocol failure."""
    if not math.isfinite(seconds) or seconds <= 0:
        raise ValueError("probe deadline must be positive and finite")
    expired = Event()
    with subprocess.Popen(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as child:
        def stop():
            if child.poll() is None:
                expired.set()
                child.kill()

        timer = Timer(seconds, stop)
        timer.daemon = True
        timer.start()
        try:
            yield child
            if child.poll() is None:
                child.wait()
        finally:
            timer.cancel()
            timer.join()
            if child.poll() is None:
                child.kill()
                child.wait()
            if expired.is_set():
                raise subprocess.TimeoutExpired(argv, seconds)
