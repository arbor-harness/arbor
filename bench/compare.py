#!/usr/bin/env python3
"""Puts the harnesses of one or more Harbor runs side by side: pass rate, tokens and cost.

    python3 bench/compare.py jobs/

Every trial Harbor ran leaves a `result.json` in its folder. This reads all of them under
the folders given and prints one row for each agent and model: how many trials it ran, how
many passed their task's tests, what it read and wrote, what that cost at list prices, and
what one solved task cost. A trial that failed to run counts as not passed, and its spend
still counts, as it does on a bill. It needs nothing but Python.

Two more forms are for `run-subset.sh`, which asks them of one job's folder:

    python3 bench/compare.py --retry DIR     the kinds of error worth running again
    python3 bench/compare.py --limited DIR   how many trials a usage limit stopped
"""

from __future__ import annotations

import json
import re
import statistics
import sys
from datetime import datetime
from pathlib import Path


# How a provider says that an account's allowance is used up or that it is asked too fast.
LIMIT_TYPES = {"ApiUsageLimitError", "ApiRateLimitError"}
LIMIT_WORDS = re.compile(
    r"usage limit|limit reached|rate.?limit|too many requests|quota exceeded|"
    r"credit balance is too low",
    re.IGNORECASE,
)
# A task that ran out of its time was given its chance: running it again is another attempt,
# not a repair.
RAN_OUT = {"AgentTimeoutError", "VerifierTimeoutError"}


def error_of(result: dict) -> str | None:
    """The kind of error that kept Harbor from finishing a trial, if one did."""
    error = result.get("exception_info")
    return (error.get("exception_type") or "Error") if error else None


def limited(result: dict) -> bool:
    """Whether a trial was stopped by a usage or rate limit and not by its task."""
    error = result.get("exception_info")
    if not error:
        return False
    if error.get("exception_type") in LIMIT_TYPES:
        return True
    said = [str(error.get("exception_message") or "")]
    # Arbor says why a task failed in its own report, which is in the trial's folder.
    folder = result.get("_folder")
    if folder:
        try:
            report = json.loads((Path(folder) / "agent" / "arbor-report.json").read_text())
            said.append(str(report.get("problem") or ""))
        except (OSError, ValueError):
            pass
    return any(LIMIT_WORDS.search(text) for text in said)


def trials(folders: list[Path]):
    """Every trial's result under `folders`. A job's own summary is not one."""
    for folder in folders:
        for path in sorted(folder.rglob("result.json")):
            try:
                result = json.loads(path.read_text(encoding="utf-8"))
            except (OSError, ValueError):
                continue
            if isinstance(result, dict) and "agent_info" in result and "task_name" in result:
                result["_folder"] = str(path.parent)
                yield result


def passed(result: dict) -> bool:
    """Whether the task's tests passed: a reward of 1, as Harbor's verifiers write it."""
    rewards = (result.get("verifier_result") or {}).get("rewards") or {}
    reward = rewards.get("reward", max(rewards.values(), default=0))
    return float(reward) >= 1.0


def seconds(timing: dict | None) -> float | None:
    """How long the agent worked, from when Harbor started it to when it stopped."""
    try:
        start = datetime.fromisoformat(timing["started_at"])
        end = datetime.fromisoformat(timing["finished_at"])
    except (KeyError, TypeError, ValueError):
        return None
    return (end - start).total_seconds()


def rows(results) -> list[dict]:
    """One row for each agent and model, in the order they are first met."""
    table: dict[tuple[str, str], dict] = {}
    for result in results:
        agent = result["agent_info"]
        model = (agent.get("model_info") or {}).get("name") or "?"
        row = table.setdefault(
            (agent.get("name") or "?", model),
            {
                "agent": agent.get("name") or "?",
                "model": model,
                "trials": 0,
                "passed": 0,
                "errors": 0,
                "limited": 0,
                "tasks": set(),
                "input": 0,
                "cached": 0,
                "output": 0,
                "cost": 0.0,
                "unpriced": 0,
                "times": [],
            },
        )
        used = result.get("agent_result") or {}
        row["trials"] += 1
        row["passed"] += passed(result)
        row["errors"] += result.get("exception_info") is not None
        row["limited"] += limited(result)
        row["tasks"].add(result["task_name"])
        row["input"] += used.get("n_input_tokens") or 0
        row["cached"] += used.get("n_cache_tokens") or 0
        row["output"] += used.get("n_output_tokens") or 0
        if used.get("cost_usd") is None:
            row["unpriced"] += 1
        else:
            row["cost"] += used["cost_usd"]
        if (took := seconds(result.get("agent_execution"))) is not None:
            row["times"].append(took)
    return list(table.values())


def millions(tokens: int) -> str:
    return f"{tokens / 1e6:.2f}M"


def render(table: list[dict]) -> str:
    head = [
        "Agent", "Model", "Tasks", "Trials", "Passed", "Pass rate", "Errors", "Hit a limit",
        "Read", "From cache", "Written", "Cost", "Per trial", "Per solved task",
        "Median time",
    ]
    lines = [head]
    for row in table:
        cost = row["cost"]
        # A trial with no cost reported would make the total look smaller than it was.
        mark = "*" if row["unpriced"] else ""
        lines.append(
            [
                row["agent"],
                row["model"],
                str(len(row["tasks"])),
                str(row["trials"]),
                str(row["passed"]),
                f"{100 * row['passed'] / row['trials']:.1f}%",
                str(row["errors"]),
                str(row["limited"]),
                millions(row["input"]),
                millions(row["cached"]),
                millions(row["output"]),
                f"${cost:.2f}{mark}",
                f"${cost / row['trials']:.2f}{mark}",
                f"${cost / row['passed']:.2f}{mark}" if row["passed"] else "none solved",
                f"{statistics.median(row['times']):.0f} s" if row["times"] else "?",
            ]
        )
    widths = [max(len(line[i]) for line in lines) for i in range(len(head))]
    out = [
        "  ".join(cell.ljust(width) for cell, width in zip(line, widths)).rstrip()
        for line in lines
    ]
    if any(row["limited"] for row in table):
        out.append("")
        out.append(
            "Trials that hit a usage or rate limit say nothing of the harness. Run them "
            "again once the limit has reset."
        )
    if any(row["unpriced"] for row in table):
        out.append("")
        out.append("* Some trials reported no cost, so the real figure is higher.")
    return "\n".join(out)


def main(argv: list[str]) -> int:
    if argv[:1] == ["--retry"]:
        kinds = {error_of(result) for result in trials([Path(arg) for arg in argv[1:]])}
        print("\n".join(sorted(kinds - RAN_OUT - {None})))
        return 0
    if argv[:1] == ["--limited"]:
        print(sum(limited(result) for result in trials([Path(arg) for arg in argv[1:]])))
        return 0
    folders = [Path(arg) for arg in argv] or [Path("jobs")]
    table = rows(trials(folders))
    if not table:
        print("No trials found under: " + ", ".join(map(str, folders)), file=sys.stderr)
        return 1
    print(render(table))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
