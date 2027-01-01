"""Validate release assets and sign their exact sha256sum bytes with OpenSSL 3."""

import argparse
import hashlib
import os
from pathlib import Path
import plistlib
import re
import shutil
import subprocess
import tempfile
import tomllib
import zipfile

MACS = {"arm64": "macOS-Apple-Silicon-arm64", "x86_64": "macOS-Intel-x64"}
WINDOWS = "Windows-x64"
SUMS = "SHA256SUMS.txt"
SIG = SUMS + ".sig"
SPKI = bytes.fromhex("302a300506032b6570032100")  # Ed25519 SubjectPublicKeyInfo
RESOURCES = {"skill_meter.py", "skill-cases.example.csv", "skill-meter.md",
             "Rust-COPYRIGHT.html", "Third-Party-Notices.txt"}


def version():
    value = tomllib.loads(Path("Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
    if not re.fullmatch(r"(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}", value):
        raise ValueError("Expected a stable X.Y.Z Cargo version")
    return value


def packages(v):
    return {f"SkillDeck-{v}-{target}.{ext}": target
            for target in [*MACS.values(), WINDOWS]
            for ext in (["zip"] if target == WINDOWS else ["dmg", "zip"])}


def check_archive(path, target, v):
    with zipfile.ZipFile(path) as archive:
        files = {i.filename for i in archive.infolist() if not i.is_dir()}
        if (len(archive.namelist()) != len(set(archive.namelist()))
                or archive.testzip() or path.stat().st_size > 128 * 1024**2):
            raise ValueError(f"Invalid ZIP: {path.name}")
        if target == WINDOWS:
            if files != {"SkillDeck/" + n for n in RESOURCES | {"SkillDeck.exe"}}:
                raise ValueError("Unexpected Windows archive layout")
            exe = archive.read("SkillDeck/SkillDeck.exe")
            pe = int.from_bytes(exe[60:64], "little")
            if exe[:2] != b"MZ" or exe[pe:pe+6] != b"PE\0\0\x64\x86":
                raise ValueError("Expected Windows x64")
        else:
            root = "SkillDeck.app/Contents/"
            if not all(f.startswith(root) for f in files):
                raise ValueError("Unexpected macOS archive layout")
            if not {root + "Resources/" + n for n in RESOURCES | {"SkillDeck.icns"}} <= files:
                raise ValueError("Missing macOS resources")
            plist = plistlib.loads(archive.read(root + "Info.plist"))
            if (plist["CFBundleIdentifier"] != "com.github.xue-chao.skilldeck"
                    or plist["CFBundleShortVersionString"] != v
                    or plist["CFBundleExecutable"] != "SkillDeck"):
                raise ValueError("Wrong macOS bundle identity or version")
            cpu = 0x0100000C if target == MACS["arm64"] else 0x01000007
            with archive.open(root + "MacOS/SkillDeck") as exe:
                if exe.read(8) != b"\xcf\xfa\xed\xfe" + cpu.to_bytes(4, "little"):
                    raise ValueError(f"Wrong architecture for {target}")


def manifest(folder, v):
    expected = packages(v)
    names = {p.name for p in folder.iterdir()} - {SUMS, SIG}
    if names != set(expected):
        raise ValueError(f"Missing or unexpected files: {names ^ set(expected)}")
    lines = []
    for name in sorted(expected):
        path = folder / name
        if not path.is_file() or path.is_symlink() or path.stat().st_size == 0:
            raise ValueError(f"Invalid package: {name}")
        if name.endswith(".zip"):
            check_archive(path, expected[name], v)
        with path.open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        lines.append(f"{digest}  {name}\n")
    return "".join(lines).encode("ascii")


def public_key(key):
    der = subprocess.check_output(["openssl", "pkey", "-in", key, "-pubout", "-outform", "DER"])
    if not der.startswith(SPKI) or len(der) != len(SPKI) + 32:
        raise ValueError("Expected an Ed25519 signing key")
    return der[len(SPKI):].hex()


def verify(folder, v, public):
    if not re.fullmatch("[0-9a-fA-F]{64}", public):
        raise ValueError("Expected SKILLDECK_UPDATE_PUBLIC_KEY as raw Ed25519 hex")
    if (folder / SIG).stat().st_size != 64:
        raise ValueError("Expected a raw Ed25519 signature")
    with tempfile.TemporaryDirectory() as tmp:
        der = Path(tmp) / "public.der"
        der.write_bytes(SPKI + bytes.fromhex(public))
        subprocess.run(["openssl", "pkeyutl", "-verify", "-rawin", "-pubin",
                        "-inkey", der, "-keyform", "DER", "-in", folder / SUMS,
                        "-sigfile", folder / SIG], check=True)
    if (folder / SUMS).read_bytes() != manifest(folder, v):
        raise ValueError("Manifest does not match the five release packages")


def sign(folder, v, key, public):
    if public_key(key) != public.lower():
        raise ValueError("Signing key does not match SKILLDECK_UPDATE_PUBLIC_KEY")
    data = manifest(folder, v)
    for name in (SUMS, SIG):
        if (folder / name).is_symlink():
            raise ValueError(f"Refusing symlink: {name}")
    (folder / SUMS).write_bytes(data)
    subprocess.run(["openssl", "pkeyutl", "-sign", "-rawin", "-inkey", key,
                    "-in", folder / SUMS, "-out", folder / SIG], check=True)
    verify(folder, v, public)


def rehearse(folder, v):
    # A test signature must never replace the real release signature.
    with tempfile.TemporaryDirectory() as temp:
        stage = Path(temp) / "packages"
        shutil.copytree(folder, stage, symlinks=True, ignore=shutil.ignore_patterns(SUMS, SIG))
        key = Path(temp) / "temporary.pem"
        subprocess.run(["openssl", "genpkey", "-algorithm", "ED25519", "-out", key], check=True)
        sign(stage, v, key, public_key(key))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["version", "public", "sign", "verify", "rehearse"])
    parser.add_argument("path", nargs="?", type=Path)
    parser.add_argument("--key", type=Path)
    args = parser.parse_args()
    if args.action == "version":
        print(version())
    elif not args.path:
        parser.error("Expected a private key path for public or a package directory")
    elif args.action == "public":
        print(public_key(args.path))
    elif args.action == "rehearse":
        rehearse(args.path, version())
    elif args.action == "verify":
        verify(args.path, version(), os.environ["SKILLDECK_UPDATE_PUBLIC_KEY"])
    elif args.key:
        sign(args.path, version(), args.key, os.environ["SKILLDECK_UPDATE_PUBLIC_KEY"])
    else:
        parser.error("sign requires --key")
