"""Arbor as an agent that Harbor can run, so it can be measured beside other harnesses.

Harbor (https://github.com/harbor-framework/harbor) starts a container for each task, puts an
agent in it, hands the agent the task, and then runs the task's tests. It ships agents for
Claude Code, Pi, Codex and many more. This file adds Arbor to them, in two forms:

    Arbor      an architect that brings in what help it sees fit, as a feature made with no
               team does, or a team from a file with `--ak team=FILE`.
    ArborBare  Arbor driving one Claude Code agent left exactly as its CLI has it. This is
               the check that Arbor itself costs nothing: it should score as Harbor's own
               `claude-code` agent does.

    harbor run -a arbor_agent:Arbor -m anthropic/<model> -d <dataset> ...

Only Claude Code is set up as the CLI underneath. See README.md beside this file.
"""

from __future__ import annotations

import json
import os
import platform
import shlex
import uuid
from pathlib import Path
from typing import Any

from harbor.agents.installed.base import BaseInstalledAgent, with_prompt_template
from harbor.agents.installed.claude_code import ClaudeCode
from harbor.environments.base import BaseEnvironment
from harbor.models.agent.context import AgentContext, ModelUsage

HERE = Path(__file__).resolve().parent

# Where things go in the task's container. Harbor makes /installed-agent before an agent is
# set up, and brings everything under the agent's log folder back to the trial's folder.
BINARY = "/installed-agent/arbor-server"
TEAM = "/installed-agent/arbor-team.json"

# What the CLI is handed from the machine Harbor runs on, when it is set there. The first is
# a subscription's token (`claude setup-token`); the rest bill per token.
SUBSCRIPTION = "CLAUDE_CODE_OAUTH_TOKEN"
PER_TOKEN = ("ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN")
PASSED_ON = (
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_DEFAULT_OPUS_MODEL",
    "ANTHROPIC_DEFAULT_SONNET_MODEL",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL",
    "ANTHROPIC_DEFAULT_FABLE_MODEL",
    "CLAUDE_CODE_SUBAGENT_MODEL",
    "CLAUDE_CODE_MAX_OUTPUT_TOKENS",
    "MAX_THINKING_TOKENS",
)


def _truthy(value: Any) -> bool:
    """An option as Harbor hands it over: a real value from a config file, text from `--ak`."""
    if isinstance(value, str):
        return value.strip().lower() in ("1", "true", "yes", "on")
    return bool(value)


def default_binary(machine: str | None = None) -> Path:
    """The `arbor-server` that `build.sh` made for a container on this kind of processor."""
    machine = (machine or platform.machine()).lower()
    arch = {"amd64": "x86_64", "arm64": "aarch64"}.get(machine, machine)
    return HERE / "dist" / f"arbor-server-{arch}"


class Arbor(BaseInstalledAgent):
    """Arbor, with Claude Code underneath, doing one task with nobody there."""

    BARE = False

    def __init__(
        self,
        logs_dir: Path,
        *args: Any,
        binary: str | None = None,
        team: str | None = None,
        bare: Any = None,
        effort: str | None = None,
        timeout: str | int | None = None,
        cli_version: str | None = None,
        **kwargs: Any,
    ):
        """
        Options, each given to Harbor as `--ak name=value`:

        binary       The `arbor-server` to put in the container. Without it, the one
                     `build.sh` made, or the one ARBOR_BENCH_BINARY names.
        team         A team file for the architect: see `teams/` beside this file.
        bare         Leave the one agent as its CLI has it. `ArborBare` sets this.
        effort       How hard the architect thinks, in Claude Code's words.
        timeout      Have Arbor stop the task itself after this long, e.g. `14m`, so that
                     its report is written before Harbor's own time for the task runs out.
        cli_version  The Claude Code release to install. Without it, the latest.
        """
        super().__init__(logs_dir, *args, **kwargs)
        self._bare = self.BARE if bare is None else _truthy(bare)
        self._team = Path(team).expanduser() if team else None
        if self._bare and self._team:
            raise ValueError("A bare agent has no team: give `bare` or `team`, not both.")
        if self._team and not self._team.is_file():
            raise FileNotFoundError(f"Team file not found: {self._team}")
        chosen = binary or os.environ.get("ARBOR_BENCH_BINARY")
        self._binary = Path(chosen).expanduser() if chosen else None
        self._effort = effort
        self._timeout = str(timeout) if timeout else None
        # Claude Code is installed exactly as Harbor's own `claude-code` agent installs it,
        # so the two rows of a comparison differ in Arbor and in nothing else.
        self._claude = ClaudeCode(
            logs_dir,
            model_name=self.model_name,
            version=cli_version,
            extra_env=dict(self._extra_env),
        )

    @staticmethod
    def name() -> str:
        return "arbor"

    def get_version_command(self) -> str | None:
        return f"{BINARY} --version"

    def parse_version(self, stdout: str) -> str:
        # "arbor-server 0.2.5"
        return stdout.strip().split()[-1] if stdout.strip() else ""

    def _local_binary(self, machine: str) -> Path:
        binary = self._binary or default_binary(machine)
        if not binary.is_file():
            raise FileNotFoundError(
                f"No arbor-server at {binary}. Run bench/build.sh, or name one with "
                "--ak binary=PATH or ARBOR_BENCH_BINARY."
            )
        return binary

    async def install(self, environment: BaseEnvironment) -> None:
        await self._claude.install(environment)

    async def configure(self, environment: BaseEnvironment) -> None:
        # Which processor the container has decides which build goes in.
        asked = await environment.exec(command="uname -m", user="root")
        machine = (asked.stdout or "").strip() or platform.machine()
        await environment.upload_file(self._local_binary(machine), BINARY)
        await self.exec_as_root(environment, command=f"chmod 755 {BINARY}")
        if self._team:
            await environment.upload_file(self._team, TEAM)
            await self.exec_as_root(environment, command=f"chmod 644 {TEAM}")

    def model(self) -> str | None:
        """The model as Claude Code names it: Harbor's `anthropic/claude-x` without the maker."""
        if not self.model_name:
            return None
        return self.model_name.split("/", 1)[-1]

    def run_env(self) -> tuple[dict[str, str], bool]:
        """What the CLI needs in its environment, and whether that bills per token."""
        env: dict[str, str] = {}
        for name in (SUBSCRIPTION, *PER_TOKEN, *PASSED_ON):
            value = self._get_env(name)
            if value:
                env[name] = value
        per_token = any(name in env for name in PER_TOKEN)
        # Bypassing permissions as root is refused outside a sandbox, which a task's
        # container is.
        env["IS_SANDBOX"] = "1"
        env["CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC"] = "1"
        # Where Harbor's own Claude Code agent keeps its sessions, so they come back with
        # the trial's logs and are read the same way.
        env["CLAUDE_CONFIG_DIR"] = (self.environment_logs_dir / "sessions").as_posix()
        return env, per_token

    def command(self, task_file: str, per_token: bool) -> str:
        """The one command that does the task."""
        logs = self.environment_logs_dir
        parts = [
            BINARY,
            "run",
            "--task",
            f"@{task_file}",
            "-C",
            ".",
            "--provider",
            "claude",
            "--report",
            (logs / "arbor-report.json").as_posix(),
            "--state",
            (logs / "arbor-state").as_posix(),
        ]
        if model := self.model():
            parts += ["--model", model]
        if self._effort:
            parts += ["--effort", self._effort]
        if self._bare:
            parts.append("--bare")
        if self._team:
            parts += ["--team", TEAM]
        if self._timeout:
            parts += ["--timeout", self._timeout]
        if per_token:
            # Arbor hides a key that bills per token from its agents unless told otherwise.
            parts.append("--allow-api-key")
        run = " ".join(shlex.quote(part) for part in parts)
        log = shlex.quote((logs / "arbor.txt").as_posix())
        # The shell opens the task's file before it removes it, as Harbor's own agents do.
        return (
            'export PATH="$HOME/.local/bin:$PATH"; '
            f"{{ {run} 2>&1; }} | tee {log}; "
            f"rm -f {shlex.quote(task_file)}"
        )

    @with_prompt_template
    async def run(
        self, instruction: str, environment: BaseEnvironment, context: AgentContext
    ) -> None:
        env, per_token = self.run_env()
        await self.exec_as_agent(
            environment,
            command='mkdir -p "$CLAUDE_CONFIG_DIR"',
            env=env,
        )
        # A task can be longer than a command line may be, so it goes in as a file.
        task_file = f"/tmp/arbor-task-{uuid.uuid4().hex}.txt"
        await self._upload_config_text(
            environment,
            content=instruction,
            remote_path=task_file,
            filename="task.txt",
        )
        await self.exec_as_agent(
            environment, command=self.command(task_file, per_token), env=env
        )

    def populate_context_post_run(self, context: AgentContext) -> None:
        """Give Harbor what the task used, from the report Arbor wrote."""
        # Claude Code's own log of the session becomes the trajectory Harbor shows, read
        # exactly as for its own agent. It covers the architect and its sub-agents.
        try:
            self._claude.populate_context_post_run(context)
        except Exception as error:  # A trajectory is worth having, never worth failing for.
            self.logger.debug(f"No trajectory from Claude Code's log: {error}")
        from_log = context.cost_usd

        path = self.logs_dir / "arbor-report.json"
        try:
            report = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, ValueError) as error:
            # A task Harbor stopped for running out of time leaves no report.
            self.logger.debug(f"No report from Arbor at {path}: {error}")
            return

        # Arbor's own count is the one kept: it has every agent, whichever model it ran on.
        def tokens(used: dict[str, Any]) -> tuple[int, int, int]:
            read = sum(
                int(used.get(kind) or 0)
                for kind in ("input", "cache_write", "cache_read", "unsplit")
            )
            return read, int(used.get("cache_read") or 0), int(used.get("output") or 0)

        total = report.get("total") or {}
        context.n_input_tokens, context.n_cache_tokens, context.n_output_tokens = tokens(
            total
        )
        context.cost_usd = total.get("cost_usd")
        usage: dict[str, ModelUsage] = {}
        for line in report.get("by_model") or []:
            read, cached, written = tokens(line)
            usage[line.get("model") or "unknown"] = ModelUsage(
                n_input_tokens=read,
                n_cache_tokens=cached,
                n_output_tokens=written,
                cost_usd=line.get("cost_usd"),
            )
        context.model_usage = usage or None
        context.metadata = {
            **(context.metadata or {}),
            "cost_source": "arbor",
            "claude_log_cost_usd": from_log,
            "arbor": {
                name: report.get(name)
                for name in (
                    "result",
                    "problem",
                    "duration_ms",
                    "model",
                    "paid_by",
                    "team",
                    "workers",
                    "agents",
                    "by_agent",
                )
            },
        }


class ArborBare(Arbor):
    """Arbor driving one Claude Code agent and adding nothing to it."""

    BARE = True

    @staticmethod
    def name() -> str:
        return "arbor-bare"
