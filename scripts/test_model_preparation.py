"""Exercise build-time integrity verification without network access."""
from pathlib import Path
import gzip
import hashlib
import tempfile
import unittest
from prepare_models import verify

class ModelVerificationTests(unittest.TestCase):
    def entry(self, data):
        return {"size": len(data), "sha": hashlib.sha1(f"blob {len(data)}".encode() + bytes([0]) + data).hexdigest()}
    def test_valid_gzip_and_git_hash(self):
        data = gzip.compress(b"local inference test")
        with tempfile.TemporaryDirectory() as directory:
            file = Path(directory) / "model.gz"
            file.write_bytes(data)
            verify(file, self.entry(data))
    def test_tampering_is_rejected(self):
        original = gzip.compress(b"local inference test")
        tampered = bytearray(original)
        tampered[-1] ^= 1
        with tempfile.TemporaryDirectory() as directory:
            file = Path(directory) / "model.gz"
            file.write_bytes(tampered)
            with self.assertRaisesRegex(ValueError, "hash mismatch"):
                verify(file, self.entry(original))
    def test_truncation_is_rejected(self):
        original = gzip.compress(b"local inference test")
        with tempfile.TemporaryDirectory() as directory:
            file = Path(directory) / "model.gz"
            file.write_bytes(original[:-1])
            with self.assertRaisesRegex(ValueError, "Incorrect size"):
                verify(file, self.entry(original))
    def test_invalid_gzip_is_rejected_even_with_matching_hash(self):
        invalid = b"not a gzip stream"
        with tempfile.TemporaryDirectory() as directory:
            file = Path(directory) / "model.gz"
            file.write_bytes(invalid)
            with self.assertRaises(gzip.BadGzipFile):
                verify(file, self.entry(invalid))

if __name__ == "__main__":
    unittest.main()
