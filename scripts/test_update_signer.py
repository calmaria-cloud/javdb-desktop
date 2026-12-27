"""离线测试。所有密钥都在进程内或独立临时目录中创建。"""
import pathlib
import tempfile
import unittest

from scripts import update_signer as signer


class SignerTests(unittest.TestCase):
    def test_no_implicit_key_generation_or_replacement(self):
        with tempfile.TemporaryDirectory() as d:
            key = pathlib.Path(d) / "isolated" / "test.hex"
            with self.assertRaises(FileNotFoundError):
                signer.read_key(key, "0" * 64)
            self.assertFalse(key.exists())
            public = signer.generate_keypair(key)
            with self.assertRaises(FileExistsError):
                signer.generate_keypair(key)
            with self.assertRaises(ValueError):
                signer.read_key(key, "0" * 64)
            self.assertEqual(signer.public_hex(signer.read_key(key, public)), public)

    def test_rust_interoperability_and_validation(self):
        k = signer.Ed25519PrivateKey.from_private_bytes(bytes([7]) * 32)
        data = dict(version="0.5.1", url="https://x/pkg.zip", sha256="ABCD1234" * 8, notes="版本说明\nUnicode ✅")
        out = signer.signed_manifest(data, k)
        self.assertEqual(out["sig_v2"], "165bab2f695e3d8d6d042d62eee8ea57b8035379ef334f62e9c9477921136d836935fbb5731ac55f426ffd44c9cc94d899477e54be4ca9ddb0af5a864cb3c508")
        other = signer.signed_manifest(dict(data, notes="changed"), k)
        self.assertEqual(out["sig"], other["sig"])
        self.assertNotEqual(out["sig_v2"], other["sig_v2"])
        for change in [dict(url="file:///x"), dict(sha256="1234"), dict(version="../2.0"),
                       dict(url="https://user:secret@x/"), dict(notes=123)]:
            with self.assertRaises(ValueError):
                signer.signed_manifest({**data, **change}, k)
        self.assertEqual(len(signer.embedded_public_hex()), 64)


if __name__ == "__main__":
    unittest.main()
