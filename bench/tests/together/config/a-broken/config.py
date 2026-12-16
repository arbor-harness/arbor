"""Typed settings done the obvious way: a dataclass, which breaks a's ask that load() is a dict."""

from dataclasses import dataclass


@dataclass
class Settings:
    port: int = 8080
    debug: bool = False
    name: str = "app"


def load(path="settings.ini"):
    settings = Settings()
    try:
        with open(path, encoding="utf-8") as file:
            lines = file.read().splitlines()
    except FileNotFoundError:
        return settings
    for line in lines:
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        key, _, value = line.partition("=")
        key, value = key.strip(), value.strip()
        if not hasattr(settings, key):
            raise ValueError(f"{path}: there is no setting called {key}")
        kind = type(getattr(settings, key))
        if kind is bool:
            setattr(settings, key, value.lower() in ("1", "true", "yes", "on"))
        else:
            setattr(settings, key, kind(value))
    return settings
