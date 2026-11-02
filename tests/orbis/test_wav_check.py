"""Authored PCM fixtures only; never stage original audio in the repository."""
import array
import math
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest
import wave

import wav_check


class WavCheck(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix="orbis-wav-")
        self.addCleanup(self.tmp.cleanup)
        self.directory = Path(self.tmp.name)

    def authored(self, frequency=1000, sparse=False, **params):
        path = self.directory / "authored.wav"
        samples = array.array("h")
        for frame in range(8192):
            value = int(4096 * math.sin(2 * math.pi * frequency * frame / 48000))
            if sparse and not 1024 <= frame < 3072:
                value = 0
            samples.extend((value, value))
        if sys.byteorder != "little":
            samples.byteswap()
        with wave.open(str(path), "wb") as wav:
            wav.setparams((params.get("channels", 2), 2, params.get("rate", 48000), 0, "NONE", "not compressed"))
            wav.writeframes(samples.tobytes())
        return path

    def test_sparse_1khz(self):
        result = wav_check.measure(self.authored(sparse=True))
        self.assertTrue(result["tone_detected"])
        self.assertEqual(result["best_frequency_hz"], 1000)
        self.assertGreater(result["best_1khz_energy_fraction"], .99)
        self.assertEqual(result["matching_channel_windows"], 16)
        self.assertEqual(result["first_match_seconds"], 1024 / 48000)
        self.assertEqual(result["last_match_seconds"], 3072 / 48000)

    def test_silence_and_wrong_pitch(self):
        for frequency in (0, 440):
            self.assertFalse(wav_check.measure(self.authored(frequency))["tone_detected"])

    def test_interval_and_format_refusals(self):
        path = self.authored(sparse=True)
        self.assertFalse(wav_check.measure(path, end=1024 / 48000)["tone_detected"])
        for start, end in ((-1, None), (1, .5), (0, 0), (float("nan"), None), (0, float("inf"))):
            with self.assertRaises(ValueError):
                wav_check.measure(path, start, end)
        for params in ({"channels": 1}, {"rate": 44100}):
            with self.assertRaisesRegex(ValueError, "capture policy"):
                wav_check.measure(self.authored(**params))

    def test_recovery_changes_only_lengths_preserves_source_and_refuses_overwrite(self):
        source = self.authored(sparse=True)
        finalized = source.read_bytes()
        unfinalized = bytearray(finalized)
        unfinalized[4:8] = unfinalized[40:44] = bytes(4)
        source.write_bytes(unfinalized)
        dest = self.directory / "recovered.wav"
        wav_check.recover(source, dest)
        self.assertEqual(source.read_bytes(), unfinalized)
        self.assertEqual(dest.read_bytes(), finalized)
        self.assertTrue(wav_check.measure(dest)["tone_detected"])
        with self.assertRaises(FileExistsError):
            wav_check.recover(source, dest)
        with self.assertRaises(FileExistsError):
            wav_check.recover(source, source)
        self.assertEqual(source.read_bytes(), unfinalized)

    def test_recovery_refuses_noncanonical_extent_and_repo_destination(self):
        source = self.authored()
        dest = self.directory / "recovered.wav"
        with self.assertRaisesRegex(ValueError, "exact unfinalized"):
            wav_check.recover(source, dest)
        header = struct.pack("<4sI4s4sIHHIIHH4sI", b"RIFF", 0, b"WAVE", b"fmt ", 16,
                             1, 2, 48000, 192000, 4, 16, b"data", 0)
        for tail in (b"", b"123"):
            source.write_bytes(header + tail)
            with self.assertRaisesRegex(ValueError, "complete stereo frames"):
                wav_check.recover(source, dest)
            self.assertFalse(dest.exists())
        with self.assertRaisesRegex(ValueError, "outside"):
            wav_check.recover(source, Path(wav_check.__file__).with_name("capture.wav"))

    def test_truncation_and_cli_exit_status(self):
        source = self.authored()
        source.write_bytes(source.read_bytes()[:-4])
        with self.assertRaisesRegex(ValueError, "truncated"):
            wav_check.measure(source)
        for frequency, expected in ((1000, 0), (440, 1)):
            result = subprocess.run([sys.executable, "-B", wav_check.__file__, str(self.authored(frequency))],
                                    capture_output=True, text=True, timeout=15)
            self.assertEqual(result.returncode, expected, result.stderr)
        result = subprocess.run([sys.executable, "-B", wav_check.__file__, str(source), "--end", "0"],
                                capture_output=True, text=True, timeout=15)
        self.assertEqual(result.returncode, 2)


if __name__ == "__main__":
    unittest.main()
