import os
import tempfile
import unittest

import config


class LoadTest(unittest.TestCase):
    def written(self, text):
        folder = tempfile.mkdtemp()
        path = os.path.join(folder, "settings.ini")
        with open(path, "w", encoding="utf-8") as file:
            file.write(text)
        return path

    def test_the_defaults_without_a_file(self):
        settings = config.load(os.path.join(tempfile.mkdtemp(), "none.ini"))
        self.assertEqual(settings["port"], 8080)
        self.assertIs(settings["debug"], False)

    def test_the_file_sets_values_of_the_defaults_types(self):
        settings = config.load(self.written("port = 9001\ndebug = yes\n# name = x\n"))
        self.assertEqual(settings["port"], 9001)
        self.assertIs(settings["debug"], True)
        self.assertEqual(settings["name"], "app")


if __name__ == "__main__":
    unittest.main()
