import subprocess
import sys
import time
import unittest

from probe_process import probe_process


class ProbeProcessTests(unittest.TestCase):
    def test_round_trip(self):
        argv = [sys.executable, "-c", "import sys; sys.stdout.buffer.write(sys.stdin.buffer.read(3)[::-1])"]
        with probe_process(argv, seconds=3) as process:
            process.stdin.write(b"abc")
            process.stdin.flush()
            self.assertEqual(process.stdout.read(3), b"cba")
            self.assertEqual(process.wait(), 0)

    def test_partial_read_cannot_wait_forever(self):
        argv = [sys.executable, "-c", "import os,time; os.write(1,b'a'); time.sleep(20)"]
        start = time.monotonic()
        with self.assertRaises(subprocess.TimeoutExpired):
            with probe_process(argv, seconds=0.25) as process:
                self.assertEqual(process.stdout.read(2), b"ab")
        self.assertLess(time.monotonic()-start, 3)
        self.assertIsNotNone(process.poll())

    def test_host_exception_does_not_leave_probe_running(self):
        argv = [sys.executable, "-c", "import time; time.sleep(20)"]
        with self.assertRaisesRegex(ValueError, "malformed boundary reply"):
            with probe_process(argv) as process:
                raise ValueError("malformed boundary reply")
        self.assertIsNotNone(process.poll())

    def test_rejects_bad_deadline(self):
        for seconds in (0,-1,float("inf"),float("nan")):
            with self.subTest(seconds=seconds), self.assertRaises(ValueError):
                with probe_process(["not a real program"], seconds=seconds):
                    self.fail("spawned a probe with no deadline")
