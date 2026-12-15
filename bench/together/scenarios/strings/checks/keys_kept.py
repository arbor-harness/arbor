"""Feature a's ask: the keys the seed had are still there, under the same names, in each
language the seed had. Run in the tree; exits 0 when the ask holds."""

import json
import sys

KEPT = ["greeting", "farewell", "cartEmpty", "checkout_button"]

try:
    with open("strings.json", encoding="utf-8") as file:
        words = json.load(file)
except (OSError, ValueError):
    sys.exit(1)
sys.exit(0 if all(key in words.get(language, {}) for language in ("en", "de") for key in KEPT) else 1)
