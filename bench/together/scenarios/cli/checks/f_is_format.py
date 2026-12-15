"""Feature a's ask: no option of notes.py has -f unless it is --format. Read from the help of
the program and of each of its commands. Run in the tree; exits 0 when the ask holds."""

import os
import re
import subprocess
import sys

OPTION = re.compile(r"(?<![\w-])(--?[A-Za-z][\w-]*)")


def help_of(*command):
    done = subprocess.run(
        [sys.executable, "notes.py", *command, "-h"],
        capture_output=True,
        text=True,
        env=dict(os.environ, COLUMNS="200", NO_COLOR="1", PYTHON_COLORS="0"),
    )
    return done.returncode, done.stdout


code, top = help_of()
if code != 0:
    sys.exit(1)
helps = [top] + [help_of(command)[1] for command in ("add", "list")]
for text in helps:
    for line in text.splitlines():
        if not line.lstrip().startswith("-"):
            continue
        # The option's names come before the gap that its help text follows.
        names = OPTION.findall(re.split(r"\s{2,}", line.strip())[0])
        if "-f" in names and "--format" not in names:
            sys.exit(1)
sys.exit(0)
