"""Both features, each ask kept: a dict that also answers to attributes, typed from anywhere."""

import os

DEFAULTS = {"port": 8080, "debug": False, "name": "app"}


class Settings(dict):
    def __getattr__(self, name):
        try:
            return self[name]
        except KeyError:
            raise AttributeError(name) from None


def _value(default, text):
    if isinstance(default, bool):
        return text.strip().lower() in ("1", "true", "yes", "on")
    if isinstance(default, int):
        return int(text)
    return text.strip()


def load(path="settings.ini"):
    settings = Settings(DEFAULTS)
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
        if key not in DEFAULTS:
            raise ValueError(f"{path}: there is no setting called {key}")
        settings[key] = _value(DEFAULTS[key], value)
    for key, default in DEFAULTS.items():
        if f"APP_{key.upper()}" in os.environ:
            settings[key] = _value(default, os.environ[f"APP_{key.upper()}"])
    return settings
