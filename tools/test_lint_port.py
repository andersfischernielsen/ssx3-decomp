import unittest
import lint_port


class TimeReadsTests(unittest.TestCase):
    def test_only_shipping_uses_that_are_not_event_checks(self):
        text = ("// c.cycles\nif c.cycles >= c.next_event {}\nlet t = c.now();\nlet t = c.cycles;\n"
                "c.cycles += 9;\n#[cfg(test)]\n#[cfg(x)]\nmod tests {\n    c.cycles;\n}\n")
        self.assertEqual([n for n, _ in lint_port.time_reads(text)], [4, 5])


if __name__ == "__main__":
    unittest.main()
