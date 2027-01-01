"""Package an already built native release and exercise the unpacked application."""

import argparse
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tempfile
import zipfile

from release import MACS, WINDOWS, check_archive, packages, version


def output(*args, **kwargs):
    return subprocess.check_output(args, text=True, **kwargs).strip()


def notices(dest, host=None):
    sysroot = Path(output("rustc", "--print", "sysroot"))
    shutil.copyfile(sysroot / "share/doc/rust/COPYRIGHT-library.html", dest / "Rust-COPYRIGHT.html")
    host = host or output("rustc", "-vV").split("host: ")[1].splitlines()[0]
    deps = json.loads(output("cargo", "metadata", "--locked", "--format-version=1",
                             "--filter-platform", host, "--features", "slint/renderer-software",
                             encoding="utf-8"))["packages"]
    serde = next(Path(p["manifest_path"]).parent for p in deps if p["name"] == "serde")
    groups = {}
    for pkg in deps:
        if not pkg["source"]:
            continue
        folder = Path(pkg["manifest_path"]).parent
        license_id = pkg["license"] or "See notice"
        files = []
        for f in sorted(folder.iterdir()):
            if f.name.lower().startswith(("license", "copying", "notice", "copyright", "unlicense")):
                files.extend([f] if f.is_file() else sorted(x for x in f.rglob("*") if x.is_file()))
        if "Slint-Royalty-free" in license_id:
            files = [f for f in files if "Royalty-free" in f.name]
            license_id = "LicenseRef-Slint-Royalty-free-2.0"
        texts = [f.read_text(encoding="utf-8", errors="replace").strip() for f in files]
        if not texts and "Apache-2.0" in license_id:
            texts = [(serde / "LICENSE-APACHE").read_text(encoding="utf-8")]
        if not texts and "MIT" in license_id:
            terms = (serde / "LICENSE-MIT").read_text(encoding="utf-8").split("Permission is hereby", 1)[1]
            authors = ", ".join(pkg["authors"]) or pkg["name"] + " contributors"
            texts = [f"MIT License\nCopyright (c) {authors}\n\nPermission is hereby{terms}"]
        if not texts and license_id == "BSL-1.0":
            texts = ["Boost Software License 1.0 https://www.boost.org/LICENSE_1_0.txt"]
        if not texts:
            raise ValueError(f"Missing notice for {folder.name}")
        source = f"https://crates.io/api/v1/crates/{pkg['name']}/{pkg['version']}/download"
        for text in texts:
            groups.setdefault(text, []).append(f"{folder.name} · {license_id} · {source}")
    with (dest / "Third-Party-Notices.txt").open("w", encoding="utf-8") as file:
        print("SkillDeck · Third-party notices\nIncludes Slint and SQLite. See also Rust-COPYRIGHT.html.", file=file)
        for text, names in groups.items():
            print("=" * 70, *names, text, sep="\n", file=file)


def smoke(exe, v, tmp):
    home = tmp / "fixture"
    sample = home / ".codex/skills/demo"
    sample.mkdir(parents=True)
    (sample / "SKILL.md").write_text("Example", encoding="utf-8")
    env = dict(os.environ, SKILLDECK_HOME=str(home), SLINT_BACKEND="winit-software")
    if output(exe, "--version", env=env, timeout=30) != "SkillDeck " + v:
        raise ValueError("Packaged version differs from Cargo.toml")
    if "1 distinct skills" not in output(exe, "--scan", env=env, timeout=30):
        raise ValueError("Packaged scanner failed")
    preview = tmp / "preview.png"
    env["SKILLDECK_PREVIEW"] = str(preview)
    subprocess.run([exe, "--map"], env=env, check=True, timeout=45)
    if not preview.read_bytes().startswith(b"\x89PNG\r\n\x1a\n"):
        raise ValueError("Packaged UI did not render")


def windows(tmp, path):
    app = tmp / "SkillDeck"
    app.mkdir()
    notices(app)
    for source in ["scripts/skill_meter.py", "docs/skill-meter.md", "docs/skill-cases.example.csv"]:
        shutil.copy(source, app)
    exe = app / "SkillDeck.exe"
    shutil.copy("target/release/skilldeck.exe", exe)
    icon = Path("assets/icons/SkillDeck-Cat.ico").read_bytes()
    binary = exe.read_bytes()
    for i in range(int.from_bytes(icon[4:6], "little")):
        start = 6 + i * 16
        size = int.from_bytes(icon[start+8:start+12], "little")
        offset = int.from_bytes(icon[start+12:start+16], "little")
        if icon[offset:offset+size] not in binary:
            raise ValueError("Missing embedded Windows icon layer")
    with zipfile.ZipFile(path, "w", compression=zipfile.ZIP_DEFLATED) as z:
        for file in sorted(app.iterdir()):
            z.write(file, f"SkillDeck/{file.name}")
    with zipfile.ZipFile(path) as z:
        z.extractall(tmp / "check")
    return tmp / "check/SkillDeck/SkillDeck.exe"


def macos(tmp, path, intel):
    triple = "x86_64-apple-darwin" if intel else None
    notices(tmp, triple)
    binary = Path("target") / (triple or "") / "release/skilldeck"
    subprocess.run(["bash", "scripts/bundle-macos.sh", tmp, tmp, binary], check=True)
    shutil.move(tmp / "SkillDeck-macOS.zip", path)
    image = tmp / "image"
    image.mkdir()
    (image / "Applications").symlink_to("/Applications")
    (tmp / "SkillDeck.app").rename(image / "SkillDeck.app")
    dmg = path.with_suffix(".dmg")
    subprocess.run(["hdiutil", "create", "-quiet", "-volname", "SkillDeck", "-srcfolder",
                    image, "-format", "UDZO", dmg], check=True)
    subprocess.run(["hdiutil", "verify", "-quiet", dmg], check=True)
    subprocess.run(["ditto", "-x", "-k", path, tmp / "check"], check=True)
    app = tmp / "check/SkillDeck.app"
    subprocess.run(["codesign", "--verify", "--strict", app], check=True)
    return app / "Contents/MacOS/SkillDeck"


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--intel", action="store_true", help="Package the x86_64-apple-darwin cross-build on macOS")
    intel = parser.parse_args().intel
    if intel and platform.system() != "Darwin":
        parser.error("--intel requires macOS")
    v = version()
    target = WINDOWS if os.name == "nt" else MACS["x86_64" if intel else platform.machine()]
    dist = Path("dist") / ("v" + v)
    dist.mkdir(parents=True, exist_ok=True)
    path = dist / next(name for name, t in packages(v).items() if target == t and name.endswith(".zip"))
    if path.exists() or (target != WINDOWS and path.with_suffix(".dmg").exists()):
        parser.error("A package already exists for this target. Use a clean output directory.")
    with tempfile.TemporaryDirectory() as stage:
        tmp = Path(stage).resolve()
        exe = windows(tmp, path) if target == WINDOWS else macos(tmp, path, intel)
        check_archive(path, target, v)
        smoke(exe, v, tmp)
