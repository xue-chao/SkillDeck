import hashlib
import plistlib
import subprocess
import tempfile
import unittest
import zipfile
from pathlib import Path

from check_draft import check
from release import MACS, WINDOWS, RESOURCES, SIG, SUMS, packages, public_key, rehearse, sign, verify


class ReleaseTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.key = Path(tmp.name) / "disposable.pem"
        subprocess.run(["openssl", "genpkey", "-algorithm", "ED25519", "-out", self.key], check=True)
        self.public = public_key(self.key)
        self.dist = self.key.parent / "dist"
        self.dist.mkdir()
        self.v = "0.10.2"
        for name, target in packages(self.v).items():
            path = self.dist / name
            if name.endswith(".dmg"):
                path.write_bytes(b"sample")
            elif target == WINDOWS:
                with zipfile.ZipFile(path, "w") as z:
                    for n in RESOURCES:
                        z.writestr("SkillDeck/" + n, n)
                    z.writestr("SkillDeck/SkillDeck.exe", b"MZ" + bytes(58) + b"@\0\0\0PE\0\0\x64\x86")
            else:
                with zipfile.ZipFile(path, "w") as z:
                    root = "SkillDeck.app/Contents/"
                    plist = {"CFBundleIdentifier": "com.github.xue-chao.skilldeck",
                             "CFBundleShortVersionString": self.v, "CFBundleExecutable": "SkillDeck"}
                    z.writestr(root + "Info.plist", plistlib.dumps(plist))
                    for n in RESOURCES | {"SkillDeck.icns"}:
                        z.writestr(root + "Resources/" + n, n)
                    cpu = 12 if target == MACS["arm64"] else 7
                    z.writestr(root + "MacOS/SkillDeck", b"\xcf\xfa\xed\xfe" + bytes([cpu, 0, 0, 1]))

    def test_round_trip(self):
        sign(self.dist, self.v, self.key, self.public)
        self.assertEqual(len((self.dist / SIG).read_bytes()), 64)
        lines = (self.dist / SUMS).read_bytes().splitlines()
        self.assertEqual(len(lines), 5)
        self.assertIn(b"  SkillDeck-0.10.2-Windows-x64.zip", b"\n".join(lines))

    def test_rehearse_preserves_existing_signature(self):
        sign(self.dist, self.v, self.key, self.public)
        original = (self.dist / SIG).read_bytes()
        rehearse(self.dist, self.v)
        self.assertEqual((self.dist / SIG).read_bytes(), original)
        verify(self.dist, self.v, self.public)

    def test_bad_key_and_modified_signature(self):
        with self.assertRaises(ValueError):
            sign(self.dist, self.v, self.key, "ff" * 32)
        sign(self.dist, self.v, self.key, self.public)
        (self.dist / SIG).write_bytes(bytes(64))
        with self.assertRaises(subprocess.CalledProcessError):
            verify(self.dist, self.v, self.public)

    def test_missing_or_other_version(self):
        missing = next(self.dist.glob("*.dmg"))
        content = missing.read_bytes()
        missing.unlink()
        with self.assertRaises(ValueError):
            sign(self.dist, self.v, self.key, self.public)
        missing.with_name(missing.name.replace(self.v, "0.9.0")).write_bytes(content)
        with self.assertRaises(ValueError):
            sign(self.dist, self.v, self.key, self.public)

    def test_draft_requires_each_digest_and_the_selected_commit(self):
        sign(self.dist, self.v, self.key, self.public)
        assets = [{"name": f.name, "state": "uploaded",
                   "digest": "sha256:" + hashlib.sha256(f.read_bytes()).hexdigest()}
                  for f in self.dist.iterdir()]
        draft = dict(tag_name="v" + self.v, target_commitish="commit", draft=True,
                     prerelease=False, assets=assets)
        check(draft, self.dist, "v" + self.v, "commit")
        with self.assertRaises(ValueError):
            check(draft, self.dist, "v" + self.v, "wrong commit")
        assets[0]["digest"] = "sha256:" + "f" * 64
        with self.assertRaises(ValueError):
            check(draft, self.dist, "v" + self.v, "commit")

    def test_wrong_architecture(self):
        arm, intel = sorted(self.dist.glob("*macOS*.zip"))
        intel.write_bytes(arm.read_bytes())
        with self.assertRaisesRegex(ValueError, "architecture"):
            sign(self.dist, self.v, self.key, self.public)

    def test_modified_zip_and_duplicate_signed_line(self):
        sign(self.dist, self.v, self.key, self.public)
        path = next(self.dist.glob("*Windows*.zip"))
        original = path.read_bytes()
        path.write_bytes(original + b"x")
        with self.assertRaisesRegex(ValueError, "Manifest"):
            verify(self.dist, self.v, self.public)
        path.write_bytes(original)
        sums = self.dist / SUMS
        sums.write_bytes(sums.read_bytes() + sums.read_bytes().splitlines(keepends=True)[0])
        with self.assertRaises(subprocess.CalledProcessError):
            verify(self.dist, self.v, self.public)
        subprocess.run(["openssl", "pkeyutl", "-sign", "-rawin", "-inkey", self.key,
                        "-in", sums, "-out", self.dist / SIG], check=True)
        with self.assertRaisesRegex(ValueError, "Manifest"):
            verify(self.dist, self.v, self.public)


if __name__ == "__main__":
    unittest.main()
