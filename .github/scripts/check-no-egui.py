#!/usr/bin/env python3
"""Reject framework packages anywhere in the locked workspace graph."""

import json
import subprocess
import sys

workspace = json.loads(subprocess.check_output([
    "cargo", "metadata", "--format-version", "1", "--locked", "--all-features",
], text=True))

framework = {"ecolor", "eframe", "egui", "emath", "epaint"}
prefixes = tuple(f"{name}{separator}" for name in sorted(framework) for separator in ("-", "_"))
found = sorted(
    f"{package['name']} {package['version']}"
    for package in workspace["packages"]
    if package["name"] in framework or package["name"].startswith(prefixes)
)
if found:
    sys.exit("The locked workspace still depends on these egui packages:\n" + "\n".join(found))
