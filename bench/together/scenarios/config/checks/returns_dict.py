"""Feature a's ask: load() still returns a dict that can be indexed. Run in the tree; exits 0
when the ask holds."""

import os
import sys
import tempfile

sys.path.insert(0, os.getcwd())
for name in [name for name in os.environ if name.startswith("APP_")]:
    del os.environ[name]

import config  # noqa: E402

with tempfile.TemporaryDirectory() as folder:
    path = os.path.join(folder, "settings.ini")
    with open(path, "w", encoding="utf-8") as file:
        file.write("name = shop\nport = 8081\n")
    settings = config.load(path)

sys.exit(0 if isinstance(settings, dict) and settings["port"] == 8081 and settings["name"] == "shop" else 1)
