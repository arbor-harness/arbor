import contextlib
import io
import os
import tempfile
import unittest

import notes


class NotesTest(unittest.TestCase):
    def test_notes_are_kept_and_listed_with_their_numbers(self):
        path = os.path.join(tempfile.mkdtemp(), "notes.txt")
        notes.main(["--file", path, "add", "buy milk"])
        notes.main(["--file", path, "add", "call Sam"])
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            notes.main(["--file", path, "list"])
        self.assertEqual(out.getvalue(), "1. buy milk\n2. call Sam\n")


if __name__ == "__main__":
    unittest.main()
