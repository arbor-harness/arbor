"""Checks the Harbor agent without a model, a key or Docker.

The first tests look at what the agent would run. The last one runs it: Harbor's own set-up
and run steps against a stand-in container made with bubblewrap, with the real static
`arbor-server` inside it and a script in Claude Code's place, on no network at all.

    uv run --no-project --python 3.12 --with harbor==0.28.0 --with pytest pytest bench/tests
"""

from __future__ import annotations

import asyncio
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path
from types import SimpleNamespace

import pytest

BENCH = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(BENCH))

from harbor.models.agent.context import AgentContext  # noqa: E402

import arbor_agent  # noqa: E402
from arbor_agent import Arbor, ArborBare  # noqa: E402

MODEL = "anthropic/claude-test-1"

# A script in Claude Code's place: it says its version and who is signed in, and does a task
# by writing a file where it was started. No model is asked anything.
CLAUDE = r"""#!/bin/sh
case "$1" in
  --version) echo "9.9.9 (Claude Code)"; exit 0 ;;
  auth) echo '{"loggedIn":false}'; exit 0 ;;
esac
case " $* " in
  *" --permission-mode "*)
    printf '%s\n' "$@" > /logs/agent/stub-args
    echo "key=${ANTHROPIC_API_KEY:-none} sandbox=${IS_SANDBOX:-0} home=$CLAUDE_CONFIG_DIR" > /logs/agent/stub-env
    ;;
esac
while IFS= read -r line; do
  case "$line" in
    *'"subtype":"initialize"'*)
      id=$(printf '%s' "$line" | sed 's/.*"request_id":"\([^"]*\)".*/\1/')
      echo '{"type":"control_response","response":{"subtype":"success","request_id":"'"$id"'","response":{"models":[{"value":"default","resolvedModel":"claude-test-1","displayName":"Default","description":"Test"}]}}}'
      ;;
    *'"type":"user"'*)
      printf '%s\n' "$line" > /logs/agent/stub-prompt
      echo '{"type":"system","subtype":"init","session_id":"s1","model":"claude-test-1","cwd":"/app","apiKeySource":"ANTHROPIC_API_KEY"}'
      echo done > answer.txt
      echo '{"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"Wrote answer.txt."}]}}'
      echo '{"type":"result","subtype":"success","is_error":false,"duration_ms":5,"total_cost_usd":0.25,"usage":{"input_tokens":30,"output_tokens":20}}'
      ;;
  esac
done
"""


def agent(tmp_path: Path, kind=Arbor, **options) -> Arbor:
    logs = tmp_path / "logs" / "agent"
    logs.mkdir(parents=True, exist_ok=True)
    return kind(logs, model_name=MODEL, **options)


def test_the_command_runs_one_task_and_keeps_its_report_with_the_logs(tmp_path):
    command = agent(tmp_path, effort="high", timeout="14m").command("/tmp/t.txt", True)
    assert "/installed-agent/arbor-server run --task @/tmp/t.txt -C ." in command
    assert "--report /logs/agent/arbor-report.json" in command
    assert "--state /logs/agent/arbor-state" in command
    # The model goes to Claude Code by the name it knows, without its maker.
    assert "--model claude-test-1" in command
    assert "--effort high" in command
    assert "--timeout 14m" in command
    assert "--allow-api-key" in command
    assert "--bare" not in command and "--team" not in command
    assert "| tee /logs/agent/arbor.txt" in command
    assert command.rstrip().endswith("rm -f /tmp/t.txt")


def test_a_key_is_let_through_only_when_one_bills_per_token(tmp_path, monkeypatch):
    for name in ("ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "CLAUDE_CODE_OAUTH_TOKEN"):
        monkeypatch.delenv(name, raising=False)
    monkeypatch.setenv("CLAUDE_CODE_OAUTH_TOKEN", "subscription-token")
    on_subscription = agent(tmp_path)
    env, per_token = on_subscription.run_env()
    assert not per_token
    assert env["CLAUDE_CODE_OAUTH_TOKEN"] == "subscription-token"
    assert "--allow-api-key" not in on_subscription.command("/tmp/t.txt", per_token)

    monkeypatch.setenv("ANTHROPIC_API_KEY", "not-a-real-key")
    env, per_token = agent(tmp_path).run_env()
    assert per_token
    assert env["ANTHROPIC_API_KEY"] == "not-a-real-key"
    # As Harbor's own Claude Code agent has it: a sandbox, with its sessions kept in the logs.
    assert env["IS_SANDBOX"] == "1"
    assert env["CLAUDE_CONFIG_DIR"] == "/logs/agent/sessions"


def test_the_bare_agent_and_a_team_are_two_different_rows(tmp_path):
    bare = agent(tmp_path, kind=ArborBare)
    assert bare.name() == "arbor-bare" and Arbor.name() == "arbor"
    assert "--bare" in bare.command("/tmp/t.txt", False)

    team = BENCH / "teams" / "build-and-review.json"
    with_team = agent(tmp_path, team=str(team))
    assert "--team /installed-agent/arbor-team.json" in with_team.command("/tmp/t.txt", False)
    # Options given on Harbor's command line arrive as text.
    assert "--bare" in agent(tmp_path, bare="true").command("/tmp/t.txt", False)
    assert "--bare" not in agent(tmp_path, bare="false").command("/tmp/t.txt", False)
    with pytest.raises(ValueError):
        agent(tmp_path, bare="true", team=str(team))
    with pytest.raises(FileNotFoundError):
        agent(tmp_path, team=str(tmp_path / "missing.json"))


def test_the_example_team_is_one_arbor_can_read():
    team = json.loads((BENCH / "teams" / "build-and-review.json").read_text())["team"]
    assert team["provider"] == "claude"
    for worker in team["workers"]:
        assert {"name", "description", "instructions", "model"} <= worker.keys()


def test_the_build_for_the_containers_processor_is_the_one_put_in():
    assert arbor_agent.default_binary("x86_64").name == "arbor-server-x86_64"
    assert arbor_agent.default_binary("amd64").name == "arbor-server-x86_64"
    assert arbor_agent.default_binary("arm64").name == "arbor-server-aarch64"


def test_harbor_is_told_what_the_task_used_from_arbors_report(tmp_path):
    arbor = agent(tmp_path)
    report = {
        "result": "finished",
        "problem": None,
        "duration_ms": 61000,
        "model": "claude-test-1",
        "paid_by": "api_key",
        "team": "own",
        "workers": [],
        "agents": 2,
        "total": {
            "requests": 9, "input": 100, "cache_write": 2000, "cache_read": 30000,
            "output": 400, "unsplit": 0, "cost_usd": 0.5,
        },
        "by_model": [
            {"model": "claude-test-1", "requests": 6, "input": 80, "cache_write": 1500,
             "cache_read": 25000, "output": 300, "unsplit": 0, "cost_usd": 0.45},
            {"model": "claude-small-1", "requests": 3, "input": 20, "cache_write": 500,
             "cache_read": 5000, "output": 100, "unsplit": 0, "cost_usd": 0.05},
        ],
        "by_agent": [],
    }
    (arbor.logs_dir / "arbor-report.json").write_text(json.dumps(report))
    context = AgentContext()
    arbor.populate_context_post_run(context)
    # Harbor counts everything read as input, the cache included, and what came back from
    # the cache again on its own.
    assert context.n_input_tokens == 32100
    assert context.n_cache_tokens == 30000
    assert context.n_output_tokens == 400
    assert context.cost_usd == 0.5
    assert context.model_usage["claude-small-1"].cost_usd == 0.05
    assert context.model_usage["claude-test-1"].n_input_tokens == 26580
    assert context.metadata["arbor"]["agents"] == 2
    assert context.metadata["cost_source"] == "arbor"


def test_a_task_that_left_no_report_leaves_harbor_with_nothing_made_up(tmp_path):
    context = AgentContext()
    agent(tmp_path).populate_context_post_run(context)
    assert context.cost_usd is None and context.n_input_tokens is None


class Sandbox:
    """A stand-in for a task's container: a root of its own, no network, and Harbor's
    folders where Harbor has them. It takes the calls an agent makes of an environment."""

    default_user = None

    def __init__(self, root: Path):
        self.root = root
        for name in ("app", "installed-agent", "logs/agent", "tmp", "home/.local/bin"):
            (root / name).mkdir(parents=True, exist_ok=True)
        self.commands: list[str] = []

    def _inside(self, path: str) -> Path:
        path = path.replace("/root/", "/home/", 1)
        return self.root / path.lstrip("/")

    async def upload_file(self, source_path, target_path: str):
        target = self._inside(target_path)
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source_path, target)

    async def exec(self, command, cwd=None, env=None, timeout_sec=None, user=None):
        self.commands.append(command)
        bwrap = [
            "bwrap", "--unshare-all", "--die-with-parent", "--uid", "0", "--gid", "0",
            "--ro-bind", "/usr", "/usr", "--symlink", "usr/bin", "/bin",
            "--symlink", "usr/lib", "/lib", "--symlink", "usr/lib64", "/lib64",
            "--proc", "/proc", "--dev", "/dev",
            "--bind", str(self.root / "tmp"), "/tmp",
            "--bind", str(self.root / "app"), "/app",
            "--bind", str(self.root / "installed-agent"), "/installed-agent",
            "--bind", str(self.root / "logs"), "/logs",
            "--bind", str(self.root / "home"), "/root",
            "--clearenv", "--setenv", "HOME", "/root",
            "--setenv", "PATH", "/usr/bin:/bin",
        ]
        for name, value in (env or {}).items():
            bwrap += ["--setenv", name, value]
        bwrap += ["--chdir", cwd or "/app", "bash", "-c", command]
        done = await asyncio.to_thread(
            subprocess.run, bwrap, capture_output=True, text=True, timeout=timeout_sec or 120
        )
        return SimpleNamespace(
            stdout=done.stdout, stderr=done.stderr, return_code=done.returncode
        )


def built_binary() -> Path | None:
    chosen = os.environ.get("ARBOR_BENCH_BINARY")
    binary = Path(chosen) if chosen else arbor_agent.default_binary()
    return binary if binary.is_file() else None


def can_sandbox() -> bool:
    if not shutil.which("bwrap"):
        return False
    probe = subprocess.run(
        ["bwrap", "--unshare-all", "--ro-bind", "/usr", "/usr", "--symlink", "usr/bin",
         "/bin", "--symlink", "usr/lib", "/lib", "--symlink", "usr/lib64", "/lib64",
         "true"],
        capture_output=True,
    )
    return probe.returncode == 0


@pytest.mark.skipif(built_binary() is None, reason="no arbor-server built: run bench/build.sh")
@pytest.mark.skipif(not can_sandbox(), reason="bubblewrap cannot make a sandbox here")
@pytest.mark.parametrize("kind", [Arbor, ArborBare])
def test_harbors_own_steps_do_a_task_in_a_container_with_nothing_but_the_cli(
    tmp_path, monkeypatch, kind
):
    monkeypatch.delenv("CLAUDE_CODE_OAUTH_TOKEN", raising=False)
    monkeypatch.delenv("ANTHROPIC_AUTH_TOKEN", raising=False)
    monkeypatch.setenv("ANTHROPIC_API_KEY", "not-a-real-key")
    box = Sandbox(tmp_path / "box")
    claude = box.root / "home" / ".local" / "bin" / "claude"
    claude.write_text(CLAUDE)
    claude.chmod(0o755)
    # A project, as most tasks' folders are: the work has to land in it, not in a copy.
    subprocess.run(["git", "init", "-q", str(box.root / "app")], check=True)

    arbor = kind(
        box.root / "logs" / "agent", model_name=MODEL, binary=str(built_binary())
    )

    async def trial() -> AgentContext:
        # What Harbor does with an agent: set it up, run it on the task, then ask what it used.
        await arbor.setup(box)
        context = AgentContext()
        await arbor.run("Write answer.txt with the word done.", box, context)
        arbor.populate_context_post_run(context)
        return context

    context = asyncio.run(trial())
    logs = box.root / "logs" / "agent"

    # Set-up found the CLI already there, so nothing was fetched, and put Arbor in.
    assert not any("bootstrap.sh" in command for command in box.commands)
    assert (box.root / "installed-agent" / "arbor-server").is_file()
    assert arbor.version() and arbor.version()[0].isdigit()

    # The work is in the task's folder itself.
    assert (box.root / "app" / "answer.txt").read_text() == "done\n"
    prompt = json.loads((logs / "stub-prompt").read_text())
    assert prompt["message"]["content"][0]["text"] == "Write answer.txt with the word done."
    # The key reached the CLI, which Arbor allows only when told to.
    assert (logs / "stub-env").read_text().split() == [
        "key=not-a-real-key", "sandbox=1", "home=/logs/agent/sessions",
    ]
    args = (logs / "stub-args").read_text()
    assert "bypassPermissions" in args
    assert "--model\nclaude-test-1\n" in args
    assert ("--append-system-prompt" in args) == (kind is Arbor)

    report = json.loads((logs / "arbor-report.json").read_text())
    assert report["result"] == "finished"
    assert report["team"] == ("own" if kind is Arbor else "bare")
    assert report["paid_by"] == "api_key"
    assert "architect: Wrote answer.txt." in (logs / "arbor.txt").read_text()
    assert context.cost_usd == 0.25
    assert context.n_output_tokens == 20
    assert context.metadata["arbor"]["result"] == "finished"
    # The task's file is gone from the container once it has been read.
    assert not list((box.root / "tmp").glob("arbor-task-*"))
