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
assert manifest["schemaVersion"] == 1
assert manifest["apiVersion"] in (1, 2)
if manifest["apiVersion"] == 2:
    assert manifest["permissions"] == ["web.session.request", "mail.tags.project"]
    assert manifest["contributes"]["kind"] == "webTagProvider"
release_tag = os.environ.get("GITHUB_REF_NAME")
if os.environ.get("GITHUB_REF_TYPE") == "tag" and release_tag != f"v{version}":
    raise SystemExit(f"{release_tag} does not match plugin version {version}")

bundle = root / "anser-plugin.zip"
with zipfile.ZipFile(bundle, "w") as package:
    assets = {"plugin.json": root / "plugin.json", "LICENSE": root / "LICENSE"}
    if manifest["apiVersion"] == 2:
        assets["module.wasm"] = (
            root / "target/wasm32-unknown-unknown/release/anser_plugin_netease_tags.wasm"
        )
    for name, path in assets.items():
        item = zipfile.ZipInfo(name)
        item.create_system = 3
        item.external_attr = 0o100644 << 16
        package.writestr(item, path.read_bytes())
print(bundle)
