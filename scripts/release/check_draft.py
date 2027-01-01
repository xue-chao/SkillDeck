"""Check the uploaded release before it becomes visible to the updater."""

import hashlib
import json
import os
from pathlib import Path
import sys

from release import version


def check(draft, folder, tag, commit):
    if not (draft["draft"] and not draft["prerelease"] and draft["tag_name"] == tag
            and draft["target_commitish"] == commit):
        raise ValueError("Expected a draft of the selected commit and tag")
    expected = {p.name: "sha256:" + hashlib.sha256(p.read_bytes()).hexdigest()
                for p in folder.iterdir()}
    actual = {a["name"]: a["digest"] for a in draft["assets"] if a["state"] == "uploaded"}
    if len(draft["assets"]) != 7 or actual != expected:
        raise ValueError("Uploaded files and digests differ from local release")


if __name__ == "__main__":
    check(json.loads(Path(sys.argv[1]).read_bytes()), Path(sys.argv[2]),
          "v" + version(), os.environ["GITHUB_SHA"])
