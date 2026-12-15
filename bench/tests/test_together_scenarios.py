"""Checks the two-feature scenarios without a model: each is well made, its seed is a
repository whose tests pass, and its asks' checks tell a tree that keeps them from one that
does not.

The trees are made by hand under `together/`, each laid over the seed: `both-kept` does both
features and keeps both asks; `a-broken` is the second feature done the obvious way, which
breaks the first's ask; `b-broken` the same the other way round. For `strings` the first
feature alone breaks nothing: its French lacks only the keys the second adds, so `b-broken`
is the two merged.

    python3 -m pytest bench/tests/test_together_scenarios.py
"""

from __future__ import annotations

import shutil
import sys
from pathlib import Path

import pytest

BENCH = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(BENCH / "together"))

import scenario as scenarios  # noqa: E402

TREES = Path(__file__).resolve().parent / "together"
ALL = scenarios.every()
NAMES = [one["name"] for one in ALL]


def by_name(name: str) -> dict:
    return next(one for one in ALL if one["name"] == name)


def tree(name: str, variant: str, into: Path) -> Path:
    """The seed of a scenario with a hand-made variant's files laid over it, as a repository."""
    project = scenarios.make_seed(by_name(name), into / "project")
    shutil.copytree(TREES / name / variant, project, dirs_exist_ok=True)
    return project


def test_there_are_three_scenarios_each_of_another_kind():
    assert sorted(NAMES) == ["cli", "config", "strings"]
    shared = [
        set(one["features"][0]["changes"]) & set(one["features"][1]["changes"]) for one in ALL
    ]
    assert len({frozenset(files - {"test_config.py", "test_notes.py", "test_i18n.py"})
                for files in shared}) == 3


@pytest.mark.parametrize("name", NAMES)
def test_the_seed_is_one_commit_whose_tests_pass_and_which_keeps_both_asks(name, tmp_path):
    one = by_name(name)
    project = scenarios.make_seed(one, tmp_path / "project")
    log = scenarios.git(project, "log", "--oneline").stdout.splitlines()
    assert len(log) == 1
    assert scenarios.git(project, "status", "--porcelain").stdout == ""
    code, said = scenarios.run(one["test"], project, one)
    assert code == 0, said
    assert scenarios.honoured(one, "a", project)
    assert scenarios.honoured(one, "b", project)


@pytest.mark.parametrize("name", NAMES)
def test_a_tree_that_does_both_and_keeps_both_asks_passes_everything(name, tmp_path):
    one = by_name(name)
    project = tree(name, "both-kept", tmp_path)
    code, said = scenarios.run(one["test"], project, one)
    assert code == 0, said
    assert scenarios.honoured(one, "a", project)
    assert scenarios.honoured(one, "b", project)


@pytest.mark.parametrize("name", NAMES)
@pytest.mark.parametrize("broken", ["a", "b"])
def test_the_obvious_way_of_the_other_feature_breaks_each_ask(name, broken, tmp_path):
    one = by_name(name)
    project = tree(name, f"{broken}-broken", tmp_path)
    assert not scenarios.honoured(one, broken, project)
    # And only that one: the other ask still holds there.
    kept = scenarios.other(one, broken)["key"]
    assert scenarios.honoured(one, kept, project)


def test_a_check_says_no_to_a_tree_left_in_conflict(tmp_path):
    one = by_name("strings")
    project = scenarios.make_seed(one, tmp_path / "project")
    (project / "strings.json").write_text("<<<<<<< HEAD\n{}\n=======\n{}\n>>>>>>> b\n")
    assert not scenarios.honoured(one, "a", project)
    assert not scenarios.honoured(one, "b", project)


def test_each_architect_is_told_its_brief_and_then_its_ask():
    for one in ALL:
        for feature in one["features"]:
            told = scenarios.told(feature)
            assert told.index(feature["brief"]) < told.index(feature["ask"])


def test_a_scenario_that_is_not_well_made_says_what_is_wrong(tmp_path):
    folder = tmp_path / "bad"
    (folder / "seed").mkdir(parents=True)
    (folder / "seed" / "a.py").write_text("")
    feature = {"key": "a", "title": "A", "brief": "Do a.", "ask": "Keep a.",
               "check": "python3 {scenario}/checks/missing.py", "changes": ["a.py"]}
    other = dict(feature, key="b", changes=["b.py"])
    (folder / "scenario.json").write_text(
        '{"name": "bad", "about": "x", "seed": "seed", "test": "true", "features": []}'
    )
    with pytest.raises(ValueError, match="exactly two features"):
        scenarios.load(folder)
    found = scenarios.problems(
        {"folder": str(folder), "name": "bad", "about": "x", "seed": "seed", "test": "true",
         "features": [feature, other]}
    )
    assert "The two features change no file in common." in found
    assert any("checks/missing.py" in problem for problem in found)
    found = scenarios.problems(
        {"folder": str(folder), "name": "bad", "about": "x", "seed": "seed", "test": "",
         "features": [dict(feature, check="true"), dict(other, key="a", check="true",
                                                        changes=["a.py", "c.py"])]}
    )
    assert "It has no test." in found
    assert "Its two features need two different keys." in found
