#!/usr/bin/env python3
"""Puts the harnesses of one or more Harbor runs side by side: pass rate, tokens and cost.

    python3 bench/compare.py jobs/

Every trial Harbor ran leaves a `result.json` in its folder. This reads all of them under
the folders given and prints one row for each agent and model: how many trials it ran, how
many passed their task's tests, what it read and wrote, what that cost at list prices, and
what one solved task cost. A trial that failed to run counts as not passed, and its spend
still counts, as it does on a bill. It needs nothing but Python.
"""

from __future__ import annotations

import json
import statistics
import sys
from datetime import datetime
from pathlib import Path


def trials(folders: list[Path]):
    """Every trial's result under `folders`. A job's own summary is not one."""
    for folder in folders:
        for path in sorted(folder.rglob("result.json")):
            try:
                result = json.loads(path.read_text(encoding="utf-8"))
            except (OSError, ValueError):
                continue
            if isinstance(result, dict) and "agent_info" in result and "task_name" in result:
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
        "Agent", "Model", "Tasks", "Trials", "Passed", "Pass rate", "Errors",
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
    if any(row["unpriced"] for row in table):
        out.append("")
        out.append("* Some trials reported no cost, so the real figure is higher.")
    return "\n".join(out)


def main(argv: list[str]) -> int:
    folders = [Path(arg) for arg in argv] or [Path("jobs")]
    table = rows(trials(folders))
    if not table:
        print("No trials found under: " + ", ".join(map(str, folders)), file=sys.stderr)
        return 1
    print(render(table))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
