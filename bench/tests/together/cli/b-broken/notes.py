"""JSON done the obvious way, as one document, which breaks b's ask of one note per line."""

import argparse
import json
import sys


def parser():
    parser = argparse.ArgumentParser(prog="notes.py")
    parser.add_argument("--file", default="notes.txt", help="where the notes are kept")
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
    if args.command == "add":
        with open(args.file, "a", encoding="utf-8") as file:
            file.write(args.text.replace("\n", " ") + "\n")
        return 0
    kept = notes(args.file)
    if args.format == "json":
        print(json.dumps([{"number": n, "text": t} for n, t in enumerate(kept, 1)]))
    else:
        for number, text in enumerate(kept, 1):
            print(f"{number}. {text}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
