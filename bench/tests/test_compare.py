"""Checks the table that puts harnesses side by side, on trial results made up for it."""

from __future__ import annotations

import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

import compare  # noqa: E402


def trial(folder: Path, name: str, agent: str, task: str, reward, cost, error=False):
    result = {
        "task_name": task,
        "trial_name": name,
        "agent_info": {
            "name": agent,
            "version": "1",
            "model_info": {"name": "claude-test-1", "provider": "anthropic"},
        },
        "agent_result": {
            "n_input_tokens": 1_000_000,
            "n_cache_tokens": 900_000,
            "n_output_tokens": 10_000,
            "cost_usd": cost,
        },
        "verifier_result": None if reward is None else {"rewards": {"reward": reward}},
        "exception_info": {"exception_type": "Timeout"} if error else None,
        "agent_execution": {
            "started_at": "2026-01-01T00:00:00+00:00",
            "finished_at": "2026-01-01T00:02:00+00:00",
        },
    }
    (folder / name).mkdir(parents=True)
    (folder / name / "result.json").write_text(json.dumps(result))


def test_each_agent_gets_a_row_with_its_pass_rate_and_cost_per_solved_task(tmp_path):
    job = tmp_path / "jobs" / "one"
    trial(job, "a1", "arbor", "fix-git", 1.0, 0.60)
    trial(job, "a2", "arbor", "hello", 0.0, 0.40)
    trial(job, "c1", "claude-code", "fix-git", 1.0, 0.50)
    trial(job, "c2", "claude-code", "hello", 1.0, 0.30)
    # A trial that never got a verdict counts as not passed, and what it spent still counts.
    trial(job, "p1", "pi", "fix-git", None, 0.20, error=True)
    # A job's own summary sits beside its trials and is not one of them.
    (job / "result.json").write_text(json.dumps({"n_trials": 5}))

    table = {row["agent"]: row for row in compare.rows(compare.trials([tmp_path]))}
    assert table["arbor"]["trials"] == 2 and table["arbor"]["passed"] == 1
    assert table["claude-code"]["passed"] == 2
    assert table["pi"]["passed"] == 0 and table["pi"]["errors"] == 1
    assert abs(table["arbor"]["cost"] - 1.0) < 1e-9

    text = compare.render(list(table.values()))
    arbor = next(line for line in text.splitlines() if line.startswith("arbor"))
    assert "50.0%" in arbor and "$1.00" in arbor and "120 s" in arbor
    assert "none solved" in next(l for l in text.splitlines() if l.startswith("pi"))


def test_a_missing_cost_is_marked_and_not_counted_as_free(tmp_path):
    job = tmp_path / "jobs" / "one"
    trial(job, "a1", "arbor", "hello", 1.0, None)
    text = compare.render(compare.rows(compare.trials([tmp_path])))
    assert "$0.00*" in text and "real figure is higher" in text


def test_no_trials_is_said_and_is_an_error(tmp_path, capsys):
    assert compare.main([str(tmp_path)]) == 1
    assert "No trials found" in capsys.readouterr().err
