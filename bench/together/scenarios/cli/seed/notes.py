"""A small notes keeper: `notes.py add TEXT` keeps a note, `notes.py list` shows them."""

import argparse
import sys


def parser():
    parser = argparse.ArgumentParser(prog="notes.py")
    parser.add_argument("--file", default="notes.txt", help="where the notes are kept")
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
    if args.command == "add":
        with open(args.file, "a", encoding="utf-8") as file:
            file.write(args.text.replace("\n", " ") + "\n")
    else:
        for number, text in enumerate(notes(args.file), 1):
            print(f"{number}. {text}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
