#!/usr/bin/env python3

from __future__ import annotations

import json
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
KIT = ROOT / "packaging" / "agents"


def frontmatter(text: str) -> dict[str, str]:
    match = re.match(r"---\n(.*?)\n---\n", text, re.DOTALL)
    if match is None:
        return {}
    fields = {}
    for line in match.group(1).splitlines():
        key, _, value = line.partition(":")
        fields[key.strip()] = value.strip()
    return fields


class AgentKitTests(unittest.TestCase):
    def test_plugin_metadata_names_the_plugin_and_ships_the_mcp_server(self) -> None:
        plugin = json.loads((KIT / "claude-plugin" / ".claude-plugin" / "plugin.json").read_text(encoding="utf-8"))
        assert plugin["name"] == "turbo-picard"
        assert "version" not in plugin
        mcp = json.loads((KIT / "claude-plugin" / ".mcp.json").read_text(encoding="utf-8"))
        assert mcp["mcpServers"]["turbo-picard"] == {"command": "turbo-picard", "args": ["mcp"]}
        marketplace = json.loads((ROOT / ".claude-plugin" / "marketplace.json").read_text(encoding="utf-8"))
        source = marketplace["plugins"][0]["source"]
        assert (ROOT / source / ".claude-plugin" / "plugin.json").is_file()

    def test_cursor_rule_has_valid_frontmatter(self) -> None:
        fields = frontmatter((KIT / "cursor" / "turbo-picard.mdc").read_text(encoding="utf-8"))
        assert "description" in fields
        assert fields.get("alwaysApply") == "false"
        globs = fields.get("globs", "")
        for pattern in ("**/*.nf", "**/*.wdl", "**/Snakefile", "**/*.py", "**/Dockerfile"):
            assert pattern in globs


if __name__ == "__main__":
    unittest.main()
