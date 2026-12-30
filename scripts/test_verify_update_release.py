"""临时目录里的模拟发行包，不使用真实密钥和网络。"""
import hashlib
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
from zipfile import ZipFile

from scripts import update_signer, verify_update_release as check


class ReleaseTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.folder = Path(temp.name)
        self.key = update_signer.Ed25519PrivateKey.generate()
        self.archive = self.folder / "javdb-desktop-v1.1.2-win64.zip"
        with ZipFile(self.archive, "w") as z:
            z.writestr("javdb-desktop.exe", b"sample-exe")
        self.setup = self.folder / "javdb-desktop-v1.1.2-setup.exe"
        self.setup.write_bytes(b"sample-installer")
        self.manifest = self.folder / "manifest.json"
        self.sign(f"{check.RELEASES}/download/v1.1.2/{self.archive.name}")

    def sign(self, url):
        self.meta = update_signer.signed_manifest({
            "version": "1.1.2", "url": url,
            "sha256": hashlib.sha256(self.archive.read_bytes()).hexdigest(),
        }, self.key)
        update_signer.write_manifest(self.manifest, self.meta)
        sums = "".join(f"{hashlib.sha256(p.read_bytes()).hexdigest()}  {p.name}\n"
                       for p in [self.archive, self.setup, self.manifest])
        for name in ["SHA256SUMS.txt", "SHA256SUMS-v1.1.2.txt"]:
            (self.folder / name).write_text(sums, encoding="utf-8")

    def verify(self):
        return check.verify_local(self.folder, self.key.public_key())

    def test_rejects_repacked_zip_and_other_mismatches(self):
        self.assertEqual(self.verify()[0], "1.1.2")
        for name in [self.archive, self.setup, self.folder / "SHA256SUMS-v1.1.2.txt"]:
            original = name.read_bytes()
            name.write_bytes(original + b"changed")
            with self.assertRaises(ValueError):
                self.verify()
            name.write_bytes(original)
        self.manifest.write_text(json.dumps(dict(self.meta, notes="changed")), encoding="utf-8")
        with self.assertRaises(check.InvalidSignature):
            self.verify()

    def test_rejects_signed_wrong_channel(self):
        self.sign(f"{check.LEGACY}/{self.archive.name}")
        with self.assertRaises(ValueError):
            self.verify()

    def test_rejects_stale_public_copy(self):
        _, expected, _ = self.verify()
        with patch.object(check, "public_hash", return_value="0" * 64):
            with self.assertRaises(ValueError):
                check.verify_channel(check.LEGACY, expected)

    def test_versioned_zip_must_match_even_when_latest_is_correct(self):
        _, hashes, signed = self.verify()

        def fetch(url):
            return "0" * 64 if url == signed else hashes[url.rsplit("/", 1)[1]]

        with patch.object(check, "public_hash", side_effect=fetch):
            with self.assertRaisesRegex(ValueError, "download/v1.1.2"):
                check.verify_online("both", hashes, signed)


if __name__ == "__main__":
    unittest.main()
