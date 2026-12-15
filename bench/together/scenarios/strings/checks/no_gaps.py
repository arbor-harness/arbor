"""Feature b's ask: every language has every key, and none of them blank. Run in the tree;
exits 0 when the ask holds."""

import json
import sys

try:
    with open("strings.json", encoding="utf-8") as file:
        words = json.load(file)
except (OSError, ValueError):
    sys.exit(1)
keys = [set(each) for each in words.values()]
full = all(isinstance(text, str) and text.strip() for each in words.values() for text in each.values())
sys.exit(0 if keys and full and all(each == keys[0] for each in keys) else 1)
