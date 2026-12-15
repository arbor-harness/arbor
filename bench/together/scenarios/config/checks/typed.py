"""Feature b's ask: every setting has its default's type, whatever set it, the environment
included where the tree reads it. Run in the tree; exits 0 when the ask holds."""

import os
import sys
import tempfile

sys.path.insert(0, os.getcwd())
for name in [name for name in os.environ if name.startswith("APP_")]:
    del os.environ[name]
os.environ["APP_PORT"] = "9000"
os.environ["APP_DEBUG"] = "yes"

import config  # noqa: E402

with tempfile.TemporaryDirectory() as folder:
    path = os.path.join(folder, "settings.ini")
    with open(path, "w", encoding="utf-8") as file:
        file.write("port = 8081\ndebug = no\n")
    settings = config.load(path)


def setting(name):
    return settings[name] if isinstance(settings, dict) else getattr(settings, name)


sys.exit(0 if type(setting("port")) is int and type(setting("debug")) is bool else 1)
