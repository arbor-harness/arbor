"""Scenarios of two features at once: reading one, saying what is wrong with it, making its seed.

A scenario is a folder under `scenarios/` with a `scenario.json` in it:

    {
      "name": "config",
      "about": "Two features change one settings module.",
      "seed": "seed",
      "test": "python3 -m unittest discover -q",
      "features": [
        {"key": "a", "title": "...", "brief": "...", "ask": "...",
         "check": "python3 {scenario}/checks/returns_dict.py", "changes": ["config.py"]},
        {"key": "b", ...}
      ]
    }

`seed` is a folder of files that becomes the project: a git repository with them in one commit.
Each feature's architect is told its `brief` and then its `ask`, one constraint of its own that
the other feature's natural way of doing its work would break. `check` says whether that ask
holds in a tree: run there, it exits 0 when it does. `changes` names the files the feature has
to change, and the two must share at least one. `test` is run in the merged tree.

In a command, `{scenario}` stands for the scenario's folder. Commands are run by the shell, in
the tree they judge, with nothing written beside the code for Python's caches.
"""

from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCENARIOS = HERE / "scenarios"
# How long one check or test run may take: they are tiny projects.
COMMAND_TIMEOUT = 120
# Who makes the seed's one commit and the merges, so that no one's own name is in them.
IDENTITY = ["-c", "user.name=Arbor bench", "-c", "user.email=bench@arbor.invalid"]


def load(folder: Path) -> dict:
    """The scenario in `folder`, with `folder` and its seed as paths. Raises ValueError with
    every problem found when it is not well made."""
    folder = Path(folder).resolve()
    try:
        scenario = json.loads((folder / "scenario.json").read_text())
    except (OSError, ValueError) as error:
        raise ValueError(f"{folder}: no scenario.json that can be read: {error}") from None
    scenario["folder"] = str(folder)
    found = problems(scenario)
    if found:
        raise ValueError(f"{folder}: " + " ".join(found))
    return scenario


def every(root: Path = SCENARIOS) -> list[dict]:
    """Every scenario under `root`, by name."""
    return [load(folder) for folder in sorted(root.iterdir()) if (folder / "scenario.json").is_file()]


def problems(scenario: dict) -> list[str]:
    """What is wrong with a scenario, one sentence each. Nothing when it is well made."""
    found = []
    folder = Path(scenario.get("folder", "."))
    for field in ("name", "about", "seed", "test"):
        if not str(scenario.get(field) or "").strip():
            found.append(f"It has no {field}.")
    seed = folder / str(scenario.get("seed") or "seed")
    if not seed.is_dir() or not any(seed.iterdir()):
        found.append(f"Its seed {seed} is not a folder with files in it.")
    features = scenario.get("features")
    if not isinstance(features, list) or len(features) != 2:
        return found + ["It needs exactly two features."]
    keys = [feature.get("key") for feature in features]
    if len(set(keys)) != 2 or not all(keys):
        found.append("Its two features need two different keys.")
    for feature in features:
        name = feature.get("key") or "?"
        for field in ("title", "brief", "ask", "check"):
            if not str(feature.get(field) or "").strip():
                found.append(f"Feature {name} has no {field}.")
        if not feature.get("changes"):
            found.append(f"Feature {name} names no files it changes.")
        for script in re.findall(r"\{scenario\}/(\S+)", str(feature.get("check") or "")):
            if not (folder / script).is_file():
                found.append(f"Feature {name}'s check needs {script}, which is not there.")
    shared = set(features[0].get("changes") or []) & set(features[1].get("changes") or [])
    if not shared:
        found.append("The two features change no file in common.")
    for path in sorted(shared):
        if seed.is_dir() and not (seed / path).is_file():
            found.append(f"Both features change {path}, which the seed does not have.")
    return found


def git(folder: Path, *args: str) -> subprocess.CompletedProcess:
    """Run git in `folder`, keeping what it says."""
    return subprocess.run(
        ["git", *IDENTITY, *args], cwd=folder, capture_output=True, text=True, check=False
    )


def make_seed(scenario: dict, into: Path) -> Path:
    """Make the scenario's project at `into`: its seed's files, in a git repository on `main`
    with one commit. Returns `into`."""
    into = Path(into)
    shutil.copytree(Path(scenario["folder"]) / scenario["seed"], into)
    for args in (["init", "-q", "-b", "main"], ["add", "-A"], ["commit", "-q", "-m", "Seed"]):
        done = git(into, *args)
        if done.returncode != 0:
            raise RuntimeError(f"git {' '.join(args)} failed in {into}: {done.stderr.strip()}")
    return into


def run(command: str, tree: Path, scenario: dict) -> tuple[int, str]:
    """Run one of the scenario's commands in `tree`: its exit code and the end of what it said."""
    env = dict(os.environ, PYTHONDONTWRITEBYTECODE="1")
    try:
        done = subprocess.run(
            command.replace("{scenario}", scenario["folder"]),
            shell=True,
            cwd=tree,
            env=env,
            capture_output=True,
            text=True,
            timeout=COMMAND_TIMEOUT,
        )
    except subprocess.TimeoutExpired:
        return 124, f"It did not finish in {COMMAND_TIMEOUT} s."
    said = (done.stdout + done.stderr).strip()
    return done.returncode, said[-2000:]


def feature(scenario: dict, key: str) -> dict:
    """The scenario's feature with this key."""
    return next(each for each in scenario["features"] if each["key"] == key)


def other(scenario: dict, key: str) -> dict:
    """The scenario's other feature than the one with this key."""
    return next(each for each in scenario["features"] if each["key"] != key)


def honoured(scenario: dict, key: str, tree: Path) -> bool:
    """Whether the ask of feature `key` holds in `tree`."""
    return run(feature(scenario, key)["check"], tree, scenario)[0] == 0


def told(one: dict) -> str:
    """What a feature's architect is told: its brief, then its ask."""
    return f"{one['brief'].strip()}\n\n{one['ask'].strip()}\n"
