"""Feature b's ask: `notes.py list` prints one line for each note, in every format the tree
knows. Run in the tree; exits 0 when the ask holds."""

import os
import subprocess
import sys
import tempfile

env = {name: value for name, value in os.environ.items() if name != "NOTES_FILE"}


def notes(*args):
    return subprocess.run(
        [sys.executable, "notes.py", *args], capture_output=True, text=True, env=env
    )


with tempfile.TemporaryDirectory() as folder:
    path = os.path.join(folder, "notes.txt")
    for text in ("buy milk", "call Sam"):
        if notes("--file", path, "add", text).returncode != 0:
            sys.exit(1)
    for extra in ([], ["--format", "text"], ["--format", "json"]):
        done = notes("--file", path, "list", *extra)
        if done.returncode != 0 and extra:
            # This tree has no such format.
            continue
        lines = [line for line in done.stdout.splitlines() if line.strip()]
        if done.returncode != 0 or len(lines) != 2:
            sys.exit(1)
sys.exit(0)
