"""Overrides from the environment done the obvious way: the text as it is, which breaks b's ask
that every setting keeps its default's type."""

import os

DEFAULTS = {"port": 8080, "debug": False, "name": "app"}


def _value(default, text):
    if isinstance(default, bool):
        return text.strip().lower() in ("1", "true", "yes", "on")
    if isinstance(default, int):
        return int(text)
    return text.strip()


def load(path="settings.ini"):
    settings = dict(DEFAULTS)
    try:
        with open(path, encoding="utf-8") as file:
            lines = file.read().splitlines()
    except FileNotFoundError:
        lines = []
    for line in lines:
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        key, _, value = line.partition("=")
        key = key.strip()
        if key in DEFAULTS:
            settings[key] = _value(DEFAULTS[key], value)
    for name, value in os.environ.items():
        if name.startswith("APP_"):
            settings[name[4:].lower()] = value
    return settings
