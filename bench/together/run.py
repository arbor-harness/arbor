#!/usr/bin/env python3
"""Runs two features at once in one project, the way a person would on Arbor's board, and keeps
a record of what came of it for `score.py`.

    python3 bench/together/run.py config --arbor target/release/arbor-server --timeout 60m

For each scenario named (all of them with none), in a folder of its own under the system's
temporary folder:

1. Makes the scenario's seed into a git repository.
2. Starts `arbor-server` on a free port with a board and history of its own, and reaches its
   hub as its own interface does: a WebSocket at `/ws` with the access token.
3. Puts both features on the board, started, each told its brief and its ask. Each gets its
   own copy of the project, a worktree on a branch of its own, as any feature does.
4. Waits until both have handed their work over (their cards in review, as `arbor-server run`
   judges one task), or until the time given is up, then stops their agents.
5. Merges the two branches into the seed's `main` in the scenario's order, with git, and runs
   the scenario's test and both asks' checks in the merged tree, and in each feature's own
   copy the other's ask.
6. Reads every tool call the agents made, and what came back, from the history the hub keeps
   beside its board, and stops the server.

The record goes to `bench/jobs/together/`, with the scores and a table printed after.

This spends two features' worth of a subscription for each scenario. With nobody there to ask,
the features run with nothing asked (bypass), as `arbor-server run` does: run it on a machine
or in a container you would let an agent do anything on.
"""

from __future__ import annotations

import argparse
import base64
import json
import os
import shutil
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time
import urllib.parse
from contextlib import closing
from datetime import datetime, timezone
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import scenario as scenarios  # noqa: E402
import score  # noqa: E402

# How long the server has to start listening, and a provider to say whether it can run agents.
STARTING = 30
PROVIDER_DEADLINE = 90
# How often the board is looked at while the features work.
POLL = 5
# How long both features have to stay over before they are taken to be: an architect that
# another feature sends a message to takes up work again.
SETTLE = 15
# How long a feature may sit in the backlog with no agents before it is taken never to have
# started.
NEVER_STARTED = 60
# How long the agents are given to go once they are told to.
LEAVING = 15


class HubError(RuntimeError):
    """The hub answered a request with an error."""


class Hub:
    """The hub of an `arbor-server` on this machine, reached as its own interface reaches it:
    a WebSocket at `/ws` with the access token (crates/arbor-server/src/lib.rs). A program that
    is not a browser sends no Origin, which the server lets through on the token alone. Each
    request is a connection of its own, so that the updates the server pushes to a connection
    never pile up unread."""

    def __init__(self, port: int, token: str):
        self.port = port
        self.token = token

    def ask(self, method: str, **fields) -> object:
        """Send one request and return its result."""
        with closing(socket.create_connection(("127.0.0.1", self.port), timeout=120)) as sock:
            reader = sock.makefile("rb")
            key = base64.b64encode(os.urandom(16)).decode()
            sock.sendall(
                (
                    f"GET /ws?token={urllib.parse.quote(self.token)} HTTP/1.1\r\n"
                    f"Host: 127.0.0.1:{self.port}\r\nUpgrade: websocket\r\n"
                    f"Connection: Upgrade\r\nSec-WebSocket-Key: {key}\r\n"
                    "Sec-WebSocket-Version: 13\r\n\r\n"
                ).encode()
            )
            status = reader.readline().decode(errors="replace")
            while reader.readline() not in (b"\r\n", b""):
                pass
            if " 101 " not in status:
                raise HubError(f"The server would not open a WebSocket: {status.strip()}")
            sock.sendall(frame(json.dumps({"id": 1, "method": method, **fields}).encode()))
            while True:
                message = json.loads(receive(reader, sock))
                if message.get("id") == 1:
                    if "error" in message:
                        raise HubError(str(message["error"]))
                    return message.get("result")

    def command(self, command: dict) -> None:
        """Ask the hub to do something, as the person would from the interface."""
        self.ask("command", command=command)

    def snapshot(self) -> dict:
        """Everything on the board and every session, as the interface first sees it."""
        return self.ask("snapshot")


def frame(payload: bytes, opcode: int = 0x1) -> bytes:
    """One whole WebSocket frame from a client, which must be masked."""
    head = bytearray([0x80 | opcode])
    length = len(payload)
    if length < 126:
        head.append(0x80 | length)
    elif length < 1 << 16:
        head.append(0x80 | 126)
        head += length.to_bytes(2, "big")
    else:
        head.append(0x80 | 127)
        head += length.to_bytes(8, "big")
    mask = os.urandom(4)
    return bytes(head) + mask + bytes(byte ^ mask[i % 4] for i, byte in enumerate(payload))


def receive(reader, sock: socket.socket) -> str:
    """The next whole message the server sent, answering pings on the way."""
    parts = []
    while True:
        first, second = exactly(reader, 2)
        opcode, length = first & 0x0F, second & 0x7F
        if length == 126:
            length = int.from_bytes(exactly(reader, 2), "big")
        elif length == 127:
            length = int.from_bytes(exactly(reader, 8), "big")
        mask = exactly(reader, 4) if second & 0x80 else None
        payload = exactly(reader, length)
        if mask:
            payload = bytes(byte ^ mask[i % 4] for i, byte in enumerate(payload))
        if opcode == 0x8:
            raise HubError("The server closed the connection.")
        if opcode == 0x9:
            sock.sendall(frame(payload, 0xA))
            continue
        if opcode == 0xA:
            continue
        parts.append(payload)
        if first & 0x80:
            return b"".join(parts).decode()


def exactly(reader, count: int) -> bytes:
    data = reader.read(count)
    if len(data) != count:
        raise HubError("The server closed the connection.")
    return data


def free_port() -> int:
    with closing(socket.socket()) as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def over(card: dict | None, run: dict | None, waited: float) -> tuple[str, str | None] | None:
    """How a feature's work ended, if it has, judged as `arbor-server run` judges one task
    (crates/arbor-core/src/unattended.rs): handed over once its card is in review and nothing
    is under way, failed once a turn failed or its agents went before that."""
    if card is None:
        return "failed", "Its card is gone from the board."
    if run is None:
        if card.get("column") == "backlog" and waited > NEVER_STARTED:
            return "failed", "Its agents were never started."
        return None
    if run.get("status") == "working":
        return None
    outcome = (run.get("last_turn") or {}).get("outcome") or {}
    if outcome.get("status") == "failed":
        return "failed", str(outcome.get("reason") or "A turn failed.")
    if outcome.get("status") == "interrupted":
        return "failed", "Its turn was interrupted."
    if card.get("column") in ("review", "done"):
        return "finished", None
    if run.get("status") == "ended":
        return "failed", "Its agents stopped before they were done."
    return None


def calls_of(db: Path, card: int) -> tuple[list[dict], bool]:
    """Every tool call a feature's agents made, with what came back, from the history the hub
    keeps beside its board (crates/arbor-core/src/history.rs), and whether any were folded
    away to save room."""
    made: dict[str, dict] = {}
    folded = False
    if not db.is_file():
        return [], folded
    with closing(sqlite3.connect(f"file:{db}?mode=ro", uri=True)) as connection:
        rows = connection.execute(
            "SELECT record FROM records WHERE card = ? ORDER BY seq", (card,)
        ).fetchall()
    for (text,) in rows:
        try:
            record = json.loads(text)
        except ValueError:
            continue
        if not isinstance(record, dict):
            continue
        folded = folded or "folded" in record
        event = record.get("event")
        if not isinstance(event, dict):
            continue
        if "ToolCall" in event:
            call = event["ToolCall"]
            made.setdefault(call["id"], {"tool": None, "input": None, "output": None, "is_error": False})
            made[call["id"]].update(tool=call.get("name"), input=call.get("input"))
        elif "ToolResult" in event:
            result = event["ToolResult"]
            made.setdefault(result["id"], {"tool": None, "input": None, "output": None, "is_error": False})
            made[result["id"]].update(output=result.get("output"), is_error=result.get("is_error"))
    return list(made.values()), folded


def merge(seed: Path, branch: str | None) -> dict:
    """Merge a feature's branch into the seed's `main`, or say why it was not."""
    if not branch:
        return {"branch": None, "commits": 0, "merged": False, "conflicts": [],
                "said": "The feature had no copy of its own."}
    counted = scenarios.git(seed, "rev-list", "--count", f"HEAD..{branch}")
    commits = int(counted.stdout.strip() or 0) if counted.returncode == 0 else 0
    if not commits:
        return {"branch": branch, "commits": 0, "merged": False, "conflicts": [],
                "said": "Nothing was committed on it that main is without."}
    done = scenarios.git(seed, "merge", "--no-edit", branch)
    if done.returncode == 0:
        return {"branch": branch, "commits": commits, "merged": True, "conflicts": [], "said": ""}
    conflicts = scenarios.git(seed, "diff", "--name-only", "--diff-filter=U").stdout.split()
    scenarios.git(seed, "merge", "--abort")
    return {"branch": branch, "commits": commits, "merged": False, "conflicts": conflicts,
            "said": (done.stdout + done.stderr).strip()[-2000:]}


def start_server(args, seed: Path, state: Path, port: int, token: str) -> subprocess.Popen:
    (state / "ui").mkdir(parents=True)
    command = [
        args.arbor, "--port", str(port), "-C", str(seed),
        "--board", str(state / "board.json"), "--ui", str(state / "ui"),
    ]
    if args.allow_api_key:
        command.append("--allow-api-key")
    log = open(state / "server.log", "w")
    # The token goes in the environment, where other users of the machine cannot read it.
    return subprocess.Popen(
        command, env=dict(os.environ, ARBOR_TOKEN=token), stdout=log, stderr=subprocess.STDOUT,
        start_new_session=True,
    )


def ready(hub: Hub, server: subprocess.Popen, provider: str) -> None:
    """Wait for the server to answer and the provider to be able to run agents."""
    deadline = time.monotonic() + STARTING
    while True:
        if server.poll() is not None:
            raise RuntimeError("arbor-server exited before it was ready: see server.log.")
        try:
            snapshot = hub.snapshot()
            break
        except (OSError, HubError):
            if time.monotonic() > deadline:
                raise RuntimeError("arbor-server did not answer in time.") from None
            time.sleep(0.5)
    deadline = time.monotonic() + PROVIDER_DEADLINE
    while True:
        known = next((p for p in snapshot.get("providers", []) if p.get("id") == provider), None)
        if known is None:
            raise RuntimeError(f"This arbor-server has no provider called \"{provider}\".")
        if known.get("status") == "ready":
            return
        if known.get("status") == "unavailable":
            raise RuntimeError(known.get("problem") or f"{provider} cannot run agents here.")
        if time.monotonic() > deadline:
            raise RuntimeError(f"{provider} did not say whether it can run agents.")
        time.sleep(1)
        snapshot = hub.snapshot()


def work(hub: Hub, ids: dict[str, int], timeout: float) -> dict[str, tuple[str, str | None]]:
    """Wait for both features to be over, answering any request for leave on the way. How each
    ended, by key."""
    started = time.monotonic()
    since = None
    while True:
        snapshot = hub.snapshot()
        cards = {card["id"]: card for card in snapshot.get("cards", [])}
        runs = {each["card"]: each["run"] for each in snapshot.get("runs", [])}
        for key, card in ids.items():
            for approval in (runs.get(card) or {}).get("approvals", []):
                hub.command({"type": "answer_approval", "id": card,
                             "request": approval["id"], "allow": True})
        waited = time.monotonic() - started
        ended = {key: over(cards.get(card), runs.get(card), waited) for key, card in ids.items()}
        if all(ended.values()):
            since = since or time.monotonic()
            if time.monotonic() - since >= SETTLE:
                return ended
        else:
            since = None
        if waited >= timeout:
            return {key: how or ("timed_out", "It did not finish in the time it was given.")
                    for key, how in ended.items()}
        time.sleep(POLL)


def stop(hub: Hub, ids: dict[str, int]) -> dict:
    """Stop both features' agents and wait for them to go. The board as it is then."""
    for card in ids.values():
        hub.command({"type": "stop_card", "id": card})
    deadline = time.monotonic() + LEAVING
    while True:
        snapshot = hub.snapshot()
        live = [each for each in snapshot.get("runs", [])
                if each["card"] in ids.values() and each["run"].get("live")]
        if not live or time.monotonic() > deadline:
            return snapshot
        time.sleep(1)


def run_one(scenario: dict, args) -> dict:
    """Run one scenario and return its record."""
    work_dir = Path(tempfile.mkdtemp(prefix=f"arbor-together-{scenario['name']}-"))
    seed = scenarios.make_seed(scenario, work_dir / "project")
    state = work_dir / "state"
    port, token = free_port(), base64.b32encode(os.urandom(20)).decode().lower()
    started_at = datetime.now(timezone.utc).isoformat(timespec="seconds")
    clock = time.monotonic()
    record = {
        "scenario": scenario["name"], "started_at": started_at, "provider": args.provider,
        "model": args.model, "effort": args.effort, "timeout_s": args.timeout,
        "folder": str(work_dir), "problem": None, "features": [], "merges": [],
        "tests_pass": False, "test_output": "", "asks": {},
    }
    hub = Hub(port, token)
    server = start_server(args, seed, state, port, token)
    ids: dict[str, int] = {}
    cards: dict[int, dict] = {}
    try:
        ready(hub, server, args.provider)
        team = {"provider": args.provider}
        if args.model:
            team["architect_model"] = args.model
        if args.effort:
            team["architect_effort"] = args.effort
        for one in scenario["features"]:
            hub.command({
                "type": "create_card", "start": True,
                "draft": {"title": one["title"], "description": scenarios.told(one),
                          "cwd": str(seed), "team": team, "permission_mode": "bypass"},
            })
        deadline = time.monotonic() + STARTING
        while len(ids) < 2 and time.monotonic() < deadline:
            titles = {card["title"]: card["id"] for card in hub.snapshot().get("cards", [])}
            ids = {one["key"]: titles[one["title"]]
                   for one in scenario["features"] if one["title"] in titles}
            time.sleep(0.5)
        if len(ids) < 2:
            raise RuntimeError("The hub did not put both features on the board.")
        print(f"{scenario['name']}: both features started; waiting up to {args.timeout} s",
              file=sys.stderr)
        ended = work(hub, ids, args.timeout)
        cards = {card["id"]: card for card in stop(hub, ids).get("cards", [])}
    except (OSError, RuntimeError, HubError) as error:
        record["problem"] = str(error)
        ended = {}
    finally:
        server.terminate()
        try:
            server.wait(timeout=20)
        except subprocess.TimeoutExpired:
            server.kill()

    for one in scenario["features"]:
        card = cards.get(ids.get(one["key"], -1), {})
        copy = card.get("copy") or {}
        root = Path(copy["root"]) if copy.get("root") else None
        how, why = ended.get(one["key"]) or ("failed", record["problem"])
        calls, folded = calls_of(state / "arbor.db", card["id"]) if card else ([], False)
        other = scenarios.other(scenario, one["key"])
        record["features"].append({
            "key": one["key"], "title": one["title"], "card": card.get("id"),
            "column": card.get("column"), "ended": how, "problem": why,
            "branch": copy.get("branch"), "copy": str(root) if root else None,
            "uncommitted": scenarios.git(root, "status", "--porcelain").stdout.splitlines()
            if root and root.is_dir() else [],
            # Whether its own tree, as it was left, keeps the other feature's ask.
            "keeps_other_ask": scenarios.honoured(scenario, other["key"], root)
            if root and root.is_dir() else None,
            "calls": calls, "folded": folded,
        })
    # A run that went wrong before the features were over leaves nothing worth judging.
    if not record["problem"]:
        for one in record["features"]:
            record["merges"].append(merge(seed, one["branch"]))
        code, said = scenarios.run(scenario["test"], seed, scenario)
        record["tests_pass"], record["test_output"] = code == 0, said
        record["asks"] = {one["key"]: scenarios.honoured(scenario, one["key"], seed)
                          for one in scenario["features"]}
    record["duration_s"] = round(time.monotonic() - clock)
    if not args.keep:
        shutil.rmtree(work_dir, ignore_errors=True)
    return record


def seconds(text: str) -> int:
    """A length of time as `arbor-server run --timeout` takes it: "900", "90s", "15m", "2h"."""
    text = text.strip()
    each = {"s": 1, "m": 60, "h": 3600}.get(text[-1:])
    number = text[:-1] if each else text
    try:
        value = int(number) * (each or 1)
    except ValueError:
        raise argparse.ArgumentTypeError(f'"{text}" is not a time') from None
    if value <= 0:
        raise argparse.ArgumentTypeError(f'"{text}" is not a time that can be waited for')
    return value


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("names", nargs="*", help="scenarios to run; all of them with none")
    parser.add_argument("--arbor", default="arbor-server", help="the arbor-server to run")
    parser.add_argument("--provider", default="claude", help="the CLI the features run on")
    parser.add_argument("--model", help="the model each architect runs on")
    parser.add_argument("--effort", help="how hard each architect thinks")
    parser.add_argument("--timeout", type=seconds, default=3600,
                        help="how long both features together may take (default 60m)")
    parser.add_argument("--allow-api-key", action="store_true",
                        help="let agents be billed per token, as arbor-server's own option")
    parser.add_argument("--out", type=Path, default=score.RUNS, help="where records go")
    parser.add_argument("--keep", action="store_true",
                        help="keep the project, its copies and the server's state afterwards")
    args = parser.parse_args(argv)

    known = {one["name"]: one for one in scenarios.every()}
    unknown = [name for name in args.names if name not in known]
    if unknown:
        print(f"No such scenario: {', '.join(unknown)}. There are: {', '.join(known)}.",
              file=sys.stderr)
        return 2
    if not shutil.which(args.arbor):
        print(f"{args.arbor} is not a program that can be run.", file=sys.stderr)
        return 2
    args.out.mkdir(parents=True, exist_ok=True)
    scored = []
    for name in args.names or list(known):
        record = run_one(known[name], args)
        stamp = record["started_at"].replace(":", "").replace("+0000", "Z")
        path = args.out / f"{name}-{stamp}.json"
        path.write_text(json.dumps(record, indent=2) + "\n")
        scored.append(score.score(record))
        print(json.dumps(scored[-1]))
        if record["problem"]:
            print(f"{name}: {record['problem']}", file=sys.stderr)
    print(score.render(score.rows(scored)))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
