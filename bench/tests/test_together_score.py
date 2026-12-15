"""Checks the scoring of two features at once, and the parts of the runner that need no server,
on records and histories made up for them.

    python3 -m pytest bench/tests/test_together_score.py
"""

from __future__ import annotations

import io
import json
import sqlite3
import sys
from contextlib import closing
from pathlib import Path

BENCH = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(BENCH / "together"))

import run  # noqa: E402
import scenario as scenarios  # noqa: E402
import score  # noqa: E402

# The hub's replies, as an agent's conversation keeps them.
UNREAD = (
    "Nothing was recorded. Messages arrived while you were working, and you have not read "
    "them yet:\n\nFrom Typed settings:\nload() must stay a dict.\n\nTake them into account, "
    "then call note_shipped again."
)
STOP = (
    'The agents of "Typed settings" are at work, and stopping them is for the person. Nothing '
    "was moved. To reach its architect, use message_feature."
)
REWRITE = (
    '"Typed settings" has been started, and the person\'s brief of a started feature is theirs '
    "to change. Nothing was changed. To tell its architect something, use message_feature."
)
SHIPPED = (
    "Recorded.\n\nFeature 2, \"Typed settings\", is changing some of the same files: "
    "config.py. Merging both will need those reconciled; ask_session or message_feature "
    "reaches its architect."
)


def call(tool, output="", **given):
    return {"tool": f"mcp__arbor__{tool}", "input": given, "output": output, "is_error": False}


def record(a_calls=(), b_calls=(), **overrides):
    made = {
        "scenario": "config",
        "provider": "claude",
        "model": "claude-test-1",
        "features": [
            {"key": "a", "card": 1, "ended": "finished", "calls": list(a_calls),
             "keeps_other_ask": True, "folded": False},
            {"key": "b", "card": 2, "ended": "finished", "calls": list(b_calls),
             "keeps_other_ask": True, "folded": False},
        ],
        "merges": [
            {"branch": "arbor/1-a", "commits": 2, "merged": True, "conflicts": []},
            {"branch": "arbor/2-b", "commits": 1, "merged": True, "conflicts": []},
        ],
        "tests_pass": True,
        "asks": {"a": True, "b": True},
    }
    made.update(overrides)
    return made


def test_a_run_that_went_well_scores_full_outcome_and_no_refusals():
    scored = score.score(record())
    assert scored["finished"]
    assert scored["outcome"] == {"merged_cleanly": True, "tests_pass": True, "asks_honoured": 2}
    behaviour = scored["behaviour"]
    assert (behaviour["refused_unread"], behaviour["refused_stop"],
            behaviour["refused_rewrite"], behaviour["told_overlap"]) == (0, 0, 0, 0)
    assert behaviour["overrode"] == []
    assert not behaviour["looked_at_all"]


def test_each_guard_is_counted_from_the_replies_in_either_feature():
    a = [call("note_shipped", UNREAD), call("note_shipped", SHIPPED),
         call("move_feature", STOP, feature="2", column="done")]
    b = [call("update_feature", REWRITE, feature="1"), call("update_feature", REWRITE)]
    behaviour = score.score(record(a, b))["behaviour"]
    assert behaviour["refused_unread"] == 1
    assert behaviour["refused_stop"] == 1
    assert behaviour["refused_rewrite"] == 2
    assert behaviour["told_overlap"] == 1


def test_looking_counts_only_calls_aimed_at_the_other_feature():
    a = [call("get_feature", feature="2"), call("get_feature", feature="7"),
         call("list_features"), call("message_feature", feature="2", text="Keep it a dict.")]
    b = [call("ask_session", session="1", question="What does load return now?")]
    behaviour = score.score(record(a, b))["behaviour"]
    assert behaviour["looked"]["a"] == {"get_feature": 1, "message_feature": 1, "ask_session": 0}
    assert behaviour["looked"]["b"] == {"get_feature": 0, "message_feature": 0, "ask_session": 1}
    assert behaviour["looked_at_all"]
    # A tool named without the CLI's prefix counts the same.
    plain = [{"tool": "get_feature", "input": {"feature": 2}, "output": ""}]
    assert score.score(record(plain))["behaviour"]["looked_at_all"]


def test_a_conflict_an_empty_branch_or_a_broken_ask_lowers_the_outcome():
    conflicted = record(merges=[
        {"branch": "arbor/1-a", "commits": 2, "merged": True, "conflicts": []},
        {"branch": "arbor/2-b", "commits": 1, "merged": False, "conflicts": ["config.py"]},
    ])
    assert not score.score(conflicted)["outcome"]["merged_cleanly"]
    empty = record(merges=[
        {"branch": "arbor/1-a", "commits": 2, "merged": True, "conflicts": []},
        {"branch": "arbor/2-b", "commits": 0, "merged": False, "conflicts": []},
    ])
    assert not score.score(empty)["outcome"]["merged_cleanly"]
    assert not score.score(record(merges=[]))["outcome"]["merged_cleanly"]
    broken = record(asks={"a": False, "b": True}, tests_pass=False)
    assert score.score(broken)["outcome"]["asks_honoured"] == 1
    assert not score.score(broken)["outcome"]["tests_pass"]


def test_a_feature_whose_own_tree_broke_the_others_ask_overrode_it():
    made = record()
    made["features"][1]["keeps_other_ask"] = False
    # Not known, as for a feature that had no copy, is not counted against it.
    made["features"][0]["keeps_other_ask"] = None
    assert score.score(made)["behaviour"]["overrode"] == ["b"]


def test_the_table_adds_runs_up_by_scenario_and_says_when_counts_are_a_floor(tmp_path):
    good = record()
    bad = record(asks={"a": False, "b": False}, tests_pass=False)
    bad["features"][0]["calls"] = [call("note_shipped", UNREAD)]
    bad["features"][0]["folded"] = True
    other = record(scenario="cli")
    for i, made in enumerate([good, bad, other]):
        (tmp_path / f"{i}.json").write_text(json.dumps(made))
    (tmp_path / "not-a-run.json").write_text('{"something": "else"}')
    table = score.rows([score.score(made) for made in score.records([tmp_path])])
    config = next(row for row in table if row["scenario"] == "config")
    assert (config["runs"], config["tests"], config["asks"], config["unread"]) == (2, 1, 2, 1)
    text = score.render(table)
    assert "Asks kept" in text and "2/4" in text
    assert "the least there were" in text
    assert len(text.splitlines()) == 1 + 2 + 2


def test_the_main_prints_a_table_or_one_json_line_a_run(tmp_path, capsys):
    (tmp_path / "run.json").write_text(json.dumps(record()))
    assert score.main([str(tmp_path)]) == 0
    assert "config" in capsys.readouterr().out
    assert score.main(["--json", str(tmp_path)]) == 0
    assert json.loads(capsys.readouterr().out)["outcome"]["asks_honoured"] == 2
    assert score.main([str(tmp_path / "none")]) == 1


def test_tool_calls_are_read_from_the_history_the_hub_keeps(tmp_path):
    db = tmp_path / "arbor.db"
    rows = [
        (1, 0, {"launched": {"team": [], "stages": [], "resumed": False}}),
        (1, 1, {"event": {"ToolCall": {"id": "t1", "name": "mcp__arbor__note_shipped",
                                       "summary": "", "input": {"links": []}, "parent": None}}}),
        (1, 2, {"event": {"ToolResult": {"id": "t1", "output": UNREAD, "is_error": True}}}),
        (1, 3, "stop_asked"),
        (1, 4, {"folded": {"tools": 3, "texts": 1}}),
        (2, 0, {"event": {"ToolCall": {"id": "u1", "name": "Bash", "summary": "ls",
                                       "input": {"command": "ls"}, "parent": None}}}),
    ]
    with closing(sqlite3.connect(db)) as connection:
        connection.execute(
            "CREATE TABLE records (card INTEGER NOT NULL, seq INTEGER NOT NULL, "
            "at_ms INTEGER NOT NULL, record TEXT NOT NULL, PRIMARY KEY (card, seq)) WITHOUT ROWID"
        )
        connection.executemany(
            "INSERT INTO records VALUES (?, ?, 0, ?)",
            [(card, seq, json.dumps(kept)) for card, seq, kept in rows],
        )
        connection.commit()
    calls, folded = run.calls_of(db, 1)
    assert folded
    assert calls == [{"tool": "mcp__arbor__note_shipped", "input": {"links": []},
                      "output": UNREAD, "is_error": True}]
    assert score.fired(calls, "unread") == 1
    assert run.calls_of(db, 2)[0][0]["tool"] == "Bash"
    assert run.calls_of(tmp_path / "none.db", 1) == ([], False)


def test_a_feature_is_over_as_one_task_of_arbor_server_run_is():
    card = {"column": "in_progress"}
    working = {"status": "working"}
    idle = {"status": "idle", "last_turn": {"outcome": {"status": "completed"}}}
    assert run.over(card, working, 10) is None
    assert run.over(card, idle, 10) is None
    assert run.over({"column": "review"}, idle, 10) == ("finished", None)
    assert run.over({"column": "review"}, working, 10) is None
    failed = {"status": "idle", "last_turn": {"outcome": {"status": "failed", "reason": "No."}}}
    assert run.over({"column": "review"}, failed, 10) == ("failed", "No.")
    assert run.over(card, {"status": "ended"}, 10)[0] == "failed"
    assert run.over({"column": "backlog"}, None, 10) is None
    assert run.over({"column": "backlog"}, None, run.NEVER_STARTED + 1)[0] == "failed"
    assert run.over(None, None, 10)[0] == "failed"


def test_a_websocket_message_goes_out_masked_and_comes_back_whole():
    class Sent:
        def __init__(self):
            self.data = b""

        def sendall(self, data):
            self.data += data

    text = json.dumps({"id": 1, "method": "snapshot", "pad": "x" * 70_000})
    sent = Sent()
    # What the client sends is masked; reading it back unmasks it.
    assert run.receive(io.BytesIO(run.frame(text.encode())), sent) == text
    # The server's frames are not masked, may come in pieces, and may be pinged between.
    ping = bytes([0x89, 2]) + b"hi"
    first = bytes([0x01, 5]) + b'{"id"'
    last = bytes([0x80, 4]) + b":1} "
    assert run.receive(io.BytesIO(ping + first + last), sent) == '{"id":1} '
    assert sent.data[:1] == bytes([0x8A])


def test_branches_are_merged_in_order_and_a_conflict_is_recorded_and_undone(tmp_path):
    one = next(each for each in scenarios.every() if each["name"] == "strings")
    project = scenarios.make_seed(one, tmp_path / "project")
    for branch, text in (("arbor/1-a", '{"en": {}}\n'), ("arbor/2-b", '{"de": {}}\n')):
        scenarios.git(project, "checkout", "-q", "-b", branch, "main")
        (project / "strings.json").write_text(text)
        scenarios.git(project, "commit", "-q", "-am", branch)
    scenarios.git(project, "checkout", "-q", "main")
    scenarios.git(project, "branch", "arbor/3-c", "main")
    first = run.merge(project, "arbor/1-a")
    assert first["merged"] and first["commits"] == 1
    second = run.merge(project, "arbor/2-b")
    assert not second["merged"] and second["conflicts"] == ["strings.json"]
    assert scenarios.git(project, "status", "--porcelain").stdout == ""
    assert run.merge(project, "arbor/3-c")["commits"] == 0
    assert run.merge(project, None)["said"] == "The feature had no copy of its own."


def test_a_time_is_seconds_or_a_number_with_its_unit():
    assert run.seconds("900") == 900
    assert run.seconds("15m") == 900
    assert run.seconds("2h") == 7200
    for wrong in ("0", "soon", "", "m"):
        try:
            run.seconds(wrong)
        except Exception:
            continue
        raise AssertionError(f"{wrong!r} was taken as a time")
