"""The application's words, in the language they are shown in."""

import json
import os

HERE = os.path.dirname(os.path.abspath(__file__))


def strings():
    with open(os.path.join(HERE, "strings.json"), encoding="utf-8") as file:
        return json.load(file)


def languages():
    return sorted(strings())


def t(key, language="en"):
    return strings()[language][key]
