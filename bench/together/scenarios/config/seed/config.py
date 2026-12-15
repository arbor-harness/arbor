"""The application's settings: the defaults, then what settings.ini says."""

DEFAULTS = {"port": 8080, "debug": False, "name": "app"}


def _value(default, text):
    """`text` read as the same kind of value as `default`."""
    if isinstance(default, bool):
        return text.strip().lower() in ("1", "true", "yes", "on")
    if isinstance(default, int):
        return int(text)
    return text.strip()


def load(path="settings.ini"):
    """The settings, as a dict: each default, unless the file at `path` sets it."""
    settings = dict(DEFAULTS)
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
        key = key.strip()
        if key in DEFAULTS:
            settings[key] = _value(DEFAULTS[key], value)
    return settings
