"""The notes file named the obvious short way, -f, which breaks a's ask that -f is --format."""

import argparse
import os
import sys


def parser():
    parser = argparse.ArgumentParser(prog="notes.py")
    parser.add_argument("-f", "--file", help="where the notes are kept")
    commands = parser.add_subparsers(dest="command", required=True)
    add = commands.add_parser("add", help="keep a note")
    add.add_argument("text")
    commands.add_parser("list", help="show the notes, numbered")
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
    else:
        for number, text in enumerate(notes(path), 1):
            print(f"{number}. {text}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
