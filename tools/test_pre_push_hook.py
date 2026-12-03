from __future__ import annotations

import os
import shlex
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
HOOK_SOURCE = ROOT / ".githooks" / "pre-push"

STUB_SITE = """\
import sys
from pathlib import Path
Path("site-checked.txt").write_text("site\\n", encoding="utf-8")
if Path("fail-site").exists():
    sys.exit(2)
"""

STUB_CARD = """\
import sys
from pathlib import Path
Path("card-checked.txt").write_text("card\\n", encoding="utf-8")
if Path("fail-card").exists():
    sys.exit(3)
"""


def _git(
    repo: Path,
    *args: str,
    stdin_text: str | None = None,
    env: dict[str, str] | None = None,
) -> subprocess.CompletedProcess[str]:
    merged_env = os.environ.copy()
    for key in ("GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"):
        merged_env.pop(key, None)
    if env:
        merged_env.update(env)
    return subprocess.run(
        ["git", "-C", str(repo), *args],
        input=stdin_text,
        text=True,
        capture_output=True,
        env=merged_env,
        check=False,
    )


def _setup_repo(tmp: Path) -> tuple[Path, Path]:
    remote = tmp / "remote.git"
    subprocess.run(["git", "init", "--bare", str(remote)], check=True, capture_output=True, text=True)

    repo = tmp / "repo"
    repo.mkdir()
    _git(repo, "init", "-b", "main")
    _git(repo, "config", "user.name", "Test")
    _git(repo, "config", "user.email", "test@example.com")
    _git(repo, "remote", "add", "origin", str(remote))

    (repo / "tools").mkdir(parents=True)
    (repo / "docs" / "site" / "assets").mkdir(parents=True)
    (repo / ".githooks").mkdir()

    hook = repo / ".githooks" / "pre-push"
    shutil.copy2(HOOK_SOURCE, hook)
    hook.chmod(hook.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)

    (repo / "tools" / "build_marketing_site.py").write_text(STUB_SITE, encoding="utf-8")
    (repo / "tools" / "render_competitor_card.py").write_text(STUB_CARD, encoding="utf-8")
    (repo / "docs" / "site" / "assets" / "competitor-card.svg").write_text("<svg/>", encoding="utf-8")
    (repo / "docs" / "site" / "assets" / "benchmark-data.json").write_text("{}\n", encoding="utf-8")
    (repo / "README.md").write_text("hi\n", encoding="utf-8")

    # Provide a .venv python wrapper that satisfies pick_python and runs the stub checks.
    venv_bin = repo / ".venv" / "bin"
    venv_bin.mkdir(parents=True)
    py_shim = venv_bin / "python"
    py_shim.write_text(
        f'#!/bin/sh\nif [ "${{1:-}}" = "-c" ]; then\n  exit 0\nfi\nexec {shlex.quote(sys.executable)} "$@"\n',
        encoding="utf-8",
    )
    py_shim.chmod(0o755)

    _git(repo, "add", ".")
    _git(repo, "commit", "-m", "init")
    _git(repo, "push", "-u", "origin", "main")
    _git(repo, "config", "core.hooksPath", ".githooks")
    return repo, remote


class PrePushHookTests(unittest.TestCase):
    def test_card_asset_edit_triggers_card_check(self) -> None:
        with tempfile.TemporaryDirectory() as raw:
            repo, _ = _setup_repo(Path(raw))
            card_svg = repo / "docs" / "site" / "assets" / "competitor-card.svg"
            card_svg.write_text("<svg>tampered</svg>", encoding="utf-8")
            (repo / "fail-card").write_text("1", encoding="utf-8")
            _git(repo, "add", "docs/site/assets/competitor-card.svg", "fail-card")
            _git(repo, "commit", "-m", "edit card svg")

            push = _git(repo, "push", "origin", "main")
            assert push.returncode != 0
            assert (repo / "site-checked.txt").exists()
            assert (repo / "card-checked.txt").exists()

    def test_benchmark_data_json_edit_triggers_card_check(self) -> None:
        with tempfile.TemporaryDirectory() as raw:
            repo, _ = _setup_repo(Path(raw))
            (repo / "docs" / "site" / "assets" / "benchmark-data.json").write_text('{"x": 1}\n', encoding="utf-8")
            (repo / "fail-card").write_text("1", encoding="utf-8")
            _git(repo, "add", "docs/site/assets/benchmark-data.json", "fail-card")
            _git(repo, "commit", "-m", "edit benchmark data")

            push = _git(repo, "push", "origin", "main")
            assert push.returncode != 0
            assert (repo / "card-checked.txt").exists()

    def test_pushing_non_head_branch_checks_pushed_commit(self) -> None:
        with tempfile.TemporaryDirectory() as raw:
            repo, _ = _setup_repo(Path(raw))
            _git(repo, "checkout", "-b", "other-branch")
            (repo / "README.md").write_text("updated\n", encoding="utf-8")
            (repo / "fail-site").write_text("1", encoding="utf-8")
            _git(repo, "add", "README.md", "fail-site")
            _git(repo, "commit", "-m", "broken site on other branch")
            _git(repo, "checkout", "main")

            # Working tree is clean on main, yet pushing other-branch must still run and fail on other-branch.
            push_fail = _git(repo, "push", "origin", "other-branch")
            assert push_fail.returncode != 0
            assert not (repo / "site-checked.txt").exists()

            # Fixing other-branch makes the push succeed cleanly.
            _git(repo, "checkout", "other-branch")
            _git(repo, "rm", "fail-site")
            _git(repo, "commit", "-m", "fix site on other branch")
            _git(repo, "checkout", "main")

            push_ok = _git(repo, "push", "origin", "other-branch")
            assert push_ok.returncode == 0, push_ok.stderr

    def test_ref_deletion_and_skip_env_are_ignored(self) -> None:
        with tempfile.TemporaryDirectory() as raw:
            repo, _ = _setup_repo(Path(raw))
            head_oid = _git(repo, "rev-parse", "HEAD").stdout.strip()
            zero_oid = "0" * len(head_oid)
            hook = repo / ".githooks" / "pre-push"
            del_run = subprocess.run(
                [str(hook), "origin", str(repo)],
                cwd=repo,
                input=f"(delete) {zero_oid} refs/heads/old {head_oid}\n",
                text=True,
                capture_output=True,
                check=False,
            )
            assert del_run.returncode == 0

            (repo / "README.md").write_text("skip\n", encoding="utf-8")
            (repo / "fail-site").write_text("1", encoding="utf-8")
            _git(repo, "add", "README.md", "fail-site")
            _git(repo, "commit", "-m", "would fail")
            skip_push = _git(repo, "push", "origin", "main", env={"TURBO_PICARD_SKIP_HOOKS": "1"})
            assert skip_push.returncode == 0


if __name__ == "__main__":
    unittest.main()
