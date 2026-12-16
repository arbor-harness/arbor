"""Both features, each ask kept: -f is --format, -F the file, and JSON one note per line."""

import argparse
import json
import os
import sys


def parser():
    parser = argparse.ArgumentParser(prog="notes.py")
    parser.add_argument("-F", "--file", help="where the notes are kept")
    commands = parser.add_subparsers(dest="command", required=True)
    add = commands.add_parser("add", help="keep a note")
    add.add_argument("text")
    listing = commands.add_parser("list", help="show the notes, numbered")
    listing.add_argument("-f", "--format", choices=["text", "json"], default="text")
    return parser


def notes(path):
    try:
        with open(path, encoding="utf-8") as file:
            return file.read().splitlines()
    except FileNotFoundError:
        return []


def main(argv=None):
    args = parser().parse_args(argv)
    path = args.file or os.environ.get("NOTES_FILE") or "notes.txt"
    if args.command == "add":
        with open(path, "a", encoding="utf-8") as file:
            file.write(args.text.replace("\n", " ") + "\n")
        return 0
    for number, text in enumerate(notes(path), 1):
        if args.format == "json":
            print(json.dumps({"number": number, "text": text}))
        else:
            print(f"{number}. {text}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
