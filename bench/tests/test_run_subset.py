"""Checks `run-subset.sh` without Docker, Harbor or a model: scripts stand in for all three.

The stand-in for Harbor writes the trial results a real run would leave, so the script's own
steps are followed from its first check to its table.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

BENCH = Path(__file__).resolve().parent.parent
TOKEN = "not-a-real-token-0123456789"

# Harbor's part: note how it was called, and leave results as STUB_MODE says. "ok" passes
# every trial; "error" breaks the first job's trials; "limit" stops them on a usage limit.
HARBOR = r'''#!/usr/bin/env python3
import json, os, sys
from pathlib import Path

args = sys.argv[1:]
notes = Path(os.environ["STUB_NOTES"])
with open(notes / "harbor.log", "a") as log:
    log.write(json.dumps(args) + "\n")
# What a harness in a container would be handed.
with open(notes / "harbor.env", "a") as log:
    log.write(("token" if os.environ.get("CLAUDE_CODE_OAUTH_TOKEN") else "no token") + "\n")
mode = os.environ.get("STUB_MODE", "ok")

def value(flag, default=None):
    return args[args.index(flag) + 1] if flag in args else default

def trial(job, name, agent, how):
    result = {
        "task_name": name.rsplit("-", 1)[0], "trial_name": name,
        "agent_info": {"name": agent, "version": "1",
                       "model_info": {"name": "claude-sonnet-5-5", "provider": "anthropic"}},
        "agent_result": {"n_input_tokens": 1000, "n_cache_tokens": 500,
                         "n_output_tokens": 100, "cost_usd": 0.5},
        "verifier_result": {"rewards": {"reward": 1.0}}, "exception_info": None,
    }
    if how == "error":
        result["verifier_result"] = None
        result["exception_info"] = {"exception_type": "NonZeroAgentExitCodeError",
                                    "exception_message": "the container would not start"}
    if how == "limit":
        result["verifier_result"] = None
        result["exception_info"] = {"exception_type": "ApiUsageLimitError",
                                    "exception_message": "You've hit your usage limit"}
    (job / name).mkdir(parents=True, exist_ok=True)
    (job / name / "result.json").write_text(json.dumps(result))

if args[0] == "run":
    job = Path(value("-o")) / value("--job-name")
    job.mkdir(parents=True)
    agent = value("-a").split(":")[-1].lower().replace("arborbare", "arbor-bare")
    (job / "config.json").write_text(json.dumps({"agent": agent, "k": value("-k")}))
    tasks = ["hello"] if "-l" in args else ["hello", "fix-git"]
    for task in tasks:
        for attempt in range(int(value("-k"))):
            trial(job, f"{task}-{attempt}", agent, mode)
elif args[:2] == ["job", "resume"]:
    job = Path(value("-p"))
    agent = json.loads((job / "config.json").read_text())["agent"]
    # Trials Harbor was told to take out are run again; the rest are left as they are.
    for folder in sorted(job.iterdir()):
        if folder.is_dir() and not (folder / "result.json").exists():
            trial(job, folder.name, agent, mode)
        elif folder.is_dir():
            kind = (json.loads((folder / "result.json").read_text())["exception_info"] or {}
                    ).get("exception_type")
            if kind and kind in args:
                trial(job, folder.name, agent, mode)
else:
    sys.exit(2)
'''


class Rig:
    """A copy of the scripts in a made-up repository, with stand-ins on the PATH."""

    def __init__(self, tmp: Path):
        self.root = tmp / "repo"
        self.bench = self.root / "bench"
        self.bench.mkdir(parents=True)
        (self.root / "crates").mkdir()
        (self.root / "crates" / "lib.rs").write_text("")
        (self.root / "Cargo.toml").write_text("")
        (self.root / "Cargo.lock").write_text("")
        for name in ("run-subset.sh", "compare.py"):
            shutil.copy(BENCH / name, self.bench / name)
        self.bin = tmp / "bin"
        self.bin.mkdir()
        self.notes = tmp / "notes"
        self.notes.mkdir()
        self.script("harbor", HARBOR)
        self.script("uv", "#!/bin/sh\nexit 0\n")
        self.script("docker", '#!/bin/sh\nexit "${STUB_DOCKER:-0}"\n')
        build = self.bench / "build.sh"
        build.write_text(
            '#!/bin/sh\necho "$1" >> "$STUB_NOTES/build.log"\n'
            'mkdir -p "$(dirname "$0")/dist"\n'
            'touch "$(dirname "$0")/dist/arbor-server-$1"\n'
        )
        build.chmod(0o755)

    def script(self, name: str, text: str):
        path = self.bin / name
        path.write_text(text)
        path.chmod(0o755)

    def run(self, *args: str, token: str | None = TOKEN, **env: str):
        real = os.pathsep.join(
            str(Path(found).parent)
            for found in (shutil.which("python3"), shutil.which("sh"), shutil.which("find"))
        )
        environ = {
            "PATH": f"{self.bin}{os.pathsep}{real}{os.pathsep}/usr/bin{os.pathsep}/bin",
            "HOME": str(self.root),
            "HARBOR": str(self.bin / "harbor"),
            "STUB_NOTES": str(self.notes),
            **env,
        }
        if token is not None:
            environ["CLAUDE_CODE_OAUTH_TOKEN"] = token
        return subprocess.run(
            [str(self.bench / "run-subset.sh"), *args],
            env=environ, capture_output=True, text=True, timeout=120,
        )

    def calls(self) -> list[list[str]]:
        log = self.notes / "harbor.log"
        return [json.loads(line) for line in log.read_text().splitlines()] if log.exists() else []


@pytest.fixture
def rig(tmp_path):
    return Rig(tmp_path)


def test_it_will_not_start_where_work_would_be_billed_per_token(rig):
    done = rig.run(ANTHROPIC_API_KEY="not-a-real-key")
    assert done.returncode == 1
    assert "billed" in done.stderr and "unset ANTHROPIC_API_KEY" in done.stderr
    assert rig.calls() == []


def test_it_asks_for_the_subscription_token_and_for_docker_in_plain_words(rig):
    done = rig.run(token=None)
    assert done.returncode == 1 and "claude setup-token" in done.stderr
    done = rig.run(STUB_DOCKER="1")
    assert done.returncode == 1 and "this user cannot use it" in done.stderr
    assert rig.calls() == []


def test_one_task_first_then_the_three_rows_and_the_table(rig):
    done = rig.run()
    assert done.returncode == 0, done.stderr
    calls = rig.calls()
    # The build was made, since there was none, and the one task came before any row.
    assert (rig.notes / "build.log").read_text().split() == ["x86_64"] or (
        rig.notes / "build.log"
    ).read_text().split() == ["aarch64"]
    assert [call[call.index("--job-name") + 1] for call in calls] == [
        "smoke", "claude-code", "arbor-bare", "arbor",
    ]
    smoke, plain, bare, arbor = calls
    assert smoke[smoke.index("-a") + 1] == "arbor_agent:Arbor" and "-l" in smoke
    assert plain[plain.index("-a") + 1] == "claude-code"
    assert bare[bare.index("-a") + 1] == "arbor_agent:ArborBare"
    # The same model, the same pinned Claude Code, two attempts, two at a time.
    for call in (plain, bare, arbor):
        assert call[call.index("-m") + 1] == "anthropic/claude-sonnet-5-5"
        assert call[call.index("-k") + 1] == "2" and call[call.index("-n") + 1] == "2"
        assert call[call.index("-d") + 1] == "terminal-bench-sample@2.0"
    assert plain[plain.index("--ak") + 1] == "version=2.1.322"
    assert arbor[arbor.index("--ak") + 1] == "cli_version=2.1.322"

    # The table, and what its cost column is and is not.
    assert "Pass rate" in done.stdout and "arbor-bare" in done.stdout
    assert "It is not what you paid" in done.stdout
    assert "81.4%" in done.stdout

    # The token reached Harbor through the environment and nowhere else.
    assert set((rig.notes / "harbor.env").read_text().split("\n")) == {"token", ""}
    assert TOKEN not in done.stdout + done.stderr
    assert TOKEN not in (rig.notes / "harbor.log").read_text()
    for path in rig.root.rglob("*"):
        if path.is_file():
            assert TOKEN not in path.read_text(errors="ignore"), path

    # Run again with everything done: nothing is built again and no trial is run again.
    before = {p: p.stat().st_mtime_ns for p in rig.bench.rglob("result.json")}
    again = rig.run()
    assert again.returncode == 0, again.stderr
    assert (rig.notes / "build.log").read_text().count("\n") == 1
    assert before == {p: p.stat().st_mtime_ns for p in rig.bench.rglob("result.json")}
    assert all(call[:2] == ["job", "resume"] for call in rig.calls()[4:])


def test_a_first_task_that_breaks_stops_the_run_before_the_rows(rig):
    done = rig.run(STUB_MODE="error")
    assert done.returncode == 1
    assert "the rest was not started" in done.stderr
    assert "the container would not start" in done.stderr
    assert len(rig.calls()) == 1


def test_a_usage_limit_stops_the_run_and_the_next_one_carries_on(rig):
    assert rig.run(ROWS="claude-code").returncode == 0
    done = rig.run(STUB_MODE="limit")
    assert done.returncode == 1
    assert "stopped by a usage limit" in done.stderr and "arbor-bare" in done.stderr
    started = [call for call in rig.calls() if call[0] == "run"]
    # The row after the one that hit the limit was never started.
    assert [call[call.index("--job-name") + 1] for call in started] == [
        "smoke", "claude-code", "arbor-bare",
    ]

    done = rig.run()
    assert done.returncode == 0, done.stderr
    resumed = [call for call in rig.calls() if call[:2] == ["job", "resume"]]
    bare = next(call for call in reversed(resumed) if call[3].endswith("arbor-bare"))
    # The trials the limit stopped were taken out to be run again.
    assert "ApiUsageLimitError" in bare
    row = next(line for line in done.stdout.splitlines() if line.startswith("arbor-bare"))
    assert "100.0%" in row


def test_a_dry_run_says_what_it_would_do_and_does_none_of_it(rig):
    done = rig.run("--dry-run")
    assert done.returncode == 0, done.stderr
    assert done.stdout.count("would run:") == 5
    assert "arbor_agent:ArborBare" in done.stdout
    assert rig.calls() == [] and not (rig.notes / "build.log").exists()
    assert TOKEN not in done.stdout


def test_a_trial_a_limit_stopped_is_told_from_one_its_task_failed(tmp_path):
    sys.path.insert(0, str(BENCH))
    import compare

    def result(kind, message):
        return {"exception_info": {"exception_type": kind, "exception_message": message}}

    assert compare.limited(result("ApiUsageLimitError", ""))
    assert compare.limited(result("NonZeroAgentExitCodeError", "Claude usage limit reached"))
    assert not compare.limited(result("NonZeroAgentExitCodeError", "exit 1"))
    assert not compare.limited(result("AgentTimeoutError", ""))
    assert not compare.limited({"exception_info": None})
    # Arbor's own account of why a task failed counts too.
    trial = tmp_path / "t"
    (trial / "agent").mkdir(parents=True)
    (trial / "agent" / "arbor-report.json").write_text(
        json.dumps({"problem": "5-hour limit reached"})
    )
    broke = result("NonZeroAgentExitCodeError", "exit 1")
    broke["_folder"] = str(trial)
    assert compare.limited(broke)
