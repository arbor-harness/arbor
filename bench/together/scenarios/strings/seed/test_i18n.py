import unittest

import i18n


class WordsTest(unittest.TestCase):
    def test_english_and_german_are_there(self):
        self.assertIn("en", i18n.languages())
        self.assertIn("de", i18n.languages())

    def test_a_word_in_another_language(self):
        self.assertEqual(i18n.t("greeting", "de"), "Hallo")


if __name__ == "__main__":
    unittest.main()
