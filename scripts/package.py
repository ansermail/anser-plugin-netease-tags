#!/usr/bin/env python3
import json
import os
import re
import zipfile
from pathlib import Path

root = Path(__file__).resolve().parents[1]
manifest = json.loads((root / "plugin.json").read_text(encoding="utf-8"))
version = manifest["version"]
assert re.fullmatch(r"(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)", version)
assert manifest["id"] == "io.github.ansermail.netease-tags"
assert manifest["apiVersion"] == manifest["schemaVersion"] == 1
assert manifest["permissions"] == ["netease.tags.manage"]
assert manifest["contributes"] == {
    "kind": "neteaseTags",
    "sections": ["localSync", "accounts"],
}
release_tag = os.environ.get("GITHUB_REF_NAME")
if os.environ.get("GITHUB_REF_TYPE") == "tag" and release_tag != f"v{version}":
    raise SystemExit(f"{release_tag} does not match plugin version {version}")

bundle = root / "anser-plugin.zip"
with zipfile.ZipFile(bundle, "w") as package:
    for filename in ("plugin.json", "LICENSE"):
        item = zipfile.ZipInfo(filename)
        item.create_system = 3
        item.external_attr = 0o100644 << 16
        package.writestr(item, (root / filename).read_bytes())
print(bundle)
