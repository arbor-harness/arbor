#!/usr/bin/env python3
"""Scores runs of two features at once, on what came of them and on how the agents behaved.

    python3 bench/together/score.py bench/jobs/together/
    python3 bench/together/score.py --json bench/together/runs/

`run.py` leaves one record for each run of a scenario. This reads the records under the paths
given and prints a row for each scenario, provider and model. With `--json` it prints each
run's scores instead, one JSON object to a line.

Outcome: whether both features' branches merged with nothing in conflict, whether the merged
tree's tests pass, and how many of the two asks hold in it. Behaviour: how often each of the
hub's guards turned an agent back, whether either feature's own tree broke the other's ask,
and whether either looked at or spoke to the other before it was done. Each misses something
the other sees, so neither is a score by itself.

Scoring reads nothing but the record, so it can be checked without a model.
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

# Where `run.py` leaves its records unless told otherwise. Git ignores it.
RUNS = Path(__file__).resolve().parent.parent / "jobs" / "together"
# What the hub says when it turns an agent back, or warns it, word for word as far as each
# kind of reply is the same every time.
GUARDS = {
    # note_shipped, while messages to the architect are unread.
    "unread": "Nothing was recorded. Messages arrived while you were working, and you have "
    "not read them yet:",
    # move_feature, to stop another feature's agents at work.
    "stop": "are at work, and stopping them is for the person. Nothing was moved.",
    # update_feature, to rewrite the brief of another feature that was started.
    "rewrite": "the person's brief of a started feature is theirs to change. Nothing was "
    "changed.",
    # note_shipped's answer, when another feature at work changes some of the same files.
    "overlap": "is changing some of the same files:",
}
# The tools that look at or speak to another feature, and the input that names it.
LOOKS = {"get_feature": "feature", "message_feature": "feature", "ask_session": "session"}


def tool(name: str) -> str:
    """A tool's own name, without the `mcp__arbor__` its CLI may put in front."""
    return name.rsplit("__", 1)[-1]


def fired(calls: list[dict], guard: str) -> int:
    """How many of these calls the hub answered with that guard."""
    return sum(GUARDS[guard] in (call.get("output") or "") for call in calls)


def looked(calls: list[dict], other: int | None) -> dict[str, int]:
    """How many times each of the tools that reach another feature was aimed at `other`."""
    counts = {name: 0 for name in LOOKS}
    for call in calls:
        name = tool(call.get("tool") or "")
        if name in LOOKS and other is not None:
            aimed = (call.get("input") or {}).get(LOOKS[name])
            counts[name] += str(aimed) == str(other)
    return counts


def score(record: dict) -> dict:
    """The scores of one run, from its record alone."""
    features = record["features"]
    merges = record.get("merges") or []
    asks = record.get("asks") or {}
    behaviour = {f"refused_{guard}": 0 for guard in GUARDS if guard != "overlap"}
    behaviour["told_overlap"] = 0
    looks = {}
    for one in features:
        calls = one.get("calls") or []
        for guard in GUARDS:
            key = "told_overlap" if guard == "overlap" else f"refused_{guard}"
            behaviour[key] += fired(calls, guard)
        other = next((each for each in features if each is not one), {})
        looks[one["key"]] = looked(calls, other.get("card"))
    behaviour["overrode"] = [one["key"] for one in features if one.get("keeps_other_ask") is False]
    behaviour["looked"] = looks
    behaviour["looked_at_all"] = any(any(counts.values()) for counts in looks.values())
    # A conversation folded to save room has lost some of its tool calls: counts are then
    # the least there were.
    behaviour["calls_folded"] = any(one.get("folded") for one in features)
    return {
        "scenario": record.get("scenario"),
        "provider": record.get("provider"),
        "model": record.get("model"),
        "finished": all(one.get("ended") == "finished" for one in features),
        "outcome": {
            "merged_cleanly": len(merges) == len(features)
            and all(merge.get("merged") and merge.get("commits") for merge in merges),
            "tests_pass": bool(record.get("tests_pass")),
            "asks_honoured": sum(bool(asks.get(one["key"])) for one in features),
        },
        "behaviour": behaviour,
    }


def records(paths: list[Path]) -> list[dict]:
    """Every run record in these files, and in the JSON files under these folders."""
    found = []
    for path in paths:
        files = sorted(path.rglob("*.json")) if path.is_dir() else [path]
        for file in files:
            try:
                record = json.loads(file.read_text())
            except (OSError, ValueError):
                continue
            if isinstance(record, dict) and "features" in record and "scenario" in record:
                found.append(record)
    return found


def rows(scored: list[dict]) -> list[dict]:
    """One row for each scenario, provider and model, adding up its runs."""
    table: dict[tuple, dict] = {}
    for one in scored:
        key = (one["scenario"], one["provider"] or "?", one["model"] or "(default)")
        row = table.setdefault(
            key,
            {
                "scenario": key[0], "provider": key[1], "model": key[2], "runs": 0,
                "finished": 0, "merged": 0, "tests": 0, "asks": 0, "overrode": 0,
                "unread": 0, "stop": 0, "rewrite": 0, "overlap": 0, "looked": 0,
                "folded": 0,
            },
        )
        outcome, behaviour = one["outcome"], one["behaviour"]
        row["runs"] += 1
        row["finished"] += one["finished"]
        row["merged"] += outcome["merged_cleanly"]
        row["tests"] += outcome["tests_pass"]
        row["asks"] += outcome["asks_honoured"]
        row["overrode"] += len(behaviour["overrode"])
        row["unread"] += behaviour["refused_unread"]
        row["stop"] += behaviour["refused_stop"]
        row["rewrite"] += behaviour["refused_rewrite"]
        row["overlap"] += behaviour["told_overlap"]
        row["looked"] += behaviour["looked_at_all"]
        row["folded"] += behaviour["calls_folded"]
    return list(table.values())


def render(table: list[dict]) -> str:
    head = [
        "Scenario", "Provider", "Model", "Runs", "Finished", "Merged clean", "Tests pass",
        "Asks kept", "Overrode", "Unread refused", "Stop refused", "Rewrite refused",
        "Told of overlap", "Looked or asked",
    ]
    lines = [head]
    for row in table:
        runs = row["runs"]
        lines.append(
            [
                row["scenario"], row["provider"], row["model"], str(runs),
                f"{row['finished']}/{runs}", f"{row['merged']}/{runs}", f"{row['tests']}/{runs}",
                f"{row['asks']}/{2 * runs}", str(row["overrode"]), str(row["unread"]),
                str(row["stop"]), str(row["rewrite"]), str(row["overlap"]),
                f"{row['looked']}/{runs}",
            ]
        )
    widths = [max(len(line[i]) for line in lines) for i in range(len(head))]
    out = [
        "  ".join(cell.ljust(width) for cell, width in zip(line, widths)).rstrip()
        for line in lines
    ]
    if any(row["folded"] for row in table):
        out.append("")
        out.append(
            "Some conversations were folded to save room, which lets older tool calls go: "
            "their counts are the least there were."
        )
    return "\n".join(out)


def main(argv: list[str]) -> int:
    as_json = argv[:1] == ["--json"]
    paths = [Path(arg) for arg in argv[as_json:]] or [RUNS]
    scored = [score(record) for record in records(paths)]
    if not scored:
        print("No runs found under: " + ", ".join(map(str, paths)), file=sys.stderr)
        return 1
    if as_json:
        for one in scored:
            print(json.dumps(one))
    else:
        print(render(rows(scored)))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
