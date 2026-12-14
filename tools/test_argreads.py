from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest


class ArgReadsTests(unittest.TestCase):
    def scan(self, instructions, register="a1"):
        with tempfile.TemporaryDirectory() as directory:
            elf = Path(directory) / "test.elf"
            audit = Path(directory) / "audit.txt"
            image = bytearray(84)
            image[:4] = b"\x7fELF"
            struct.pack_into("<I", image, 28, 52)
            struct.pack_into("<H", image, 44, 1)
            struct.pack_into("<8I", image, 52, 1, 84, 0x1000, 0x1000,
                             4 * len(instructions), 4 * len(instructions), 5, 4)
            image.extend(struct.pack("<" + "I" * len(instructions), *instructions))
            elf.write_bytes(image)
            audit.write_text(f"0x00001000 {register}\n")
            result = subprocess.run(
                [sys.executable, str(Path(__file__).with_name("argreads.py")),
                 str(elf), str(audit)],
                check=True, capture_output=True, text=True,
            )
            return result.stdout.split()[-1]

    def test_coprocessor_branches_follow_the_taken_path(self):
        for op in (0x11, 0x12):
            for condition in range(4):
                with self.subTest(op=op, condition=condition):
                    branch = (op << 26) | (8 << 21) | (condition << 16) | 2
                    self.assertEqual(self.scan([
                        branch, 0, 0x24050000, 0x00A01021, 0x03E00008, 0,
                    ]), "READ")

    def test_likely_delay_slot_kills_only_the_taken_path(self):
        branches = [
            (0x14 << 26) | (4 << 21) | 2,
            (1 << 26) | (4 << 21) | (2 << 16) | 2,
            (0x11 << 26) | (8 << 21) | (3 << 16) | 2,
            (0x12 << 26) | (8 << 21) | (3 << 16) | 2,
        ]
        for branch in branches:
            with self.subTest(branch=branch):
                self.assertEqual(self.scan([
                    branch, 0x24050000, 0x24050000, 0x00A01021, 0x03E00008, 0,
                ]), "no")
                self.assertEqual(self.scan([
                    branch, 0x24050000, 0x00A01021, 0x03E00008, 0,
                ]), "READ")

    def test_unknown_taken_path_is_not_discarded(self):
        self.assertEqual(self.scan([
            (4 << 26) | (4 << 21) | 2,
            0, 0x24050000, 0x0320F809, 0,
        ]), "?")

    def test_r5900_multiply_kills_its_destination(self):
        multiply = (2 << 21) | (3 << 16) | (6 << 11) | 0x18
        self.assertEqual(self.scan([
            multiply, 0x00C01021, 0x03E00008, 0,
        ], "a2"), "no")

    def test_late_integer_arguments_are_scanned(self):
        for name, register in (("t2", 10), ("t3", 11)):
            with self.subTest(register=name):
                self.assertEqual(self.scan([
                    (register << 21) | (2 << 11) | 0x21, 0x03E00008, 0,
                ], name), "READ")

    def test_dropped_first_argument_is_scanned(self):
        self.assertEqual(self.scan([
            0x00801021, 0x03E00008, 0,
        ], "a0"), "READ")
        self.assertEqual(self.scan([
            0x24040000, 0x00801021, 0x03E00008, 0,
        ], "a0"), "no")

    def test_direct_call_continuation_keeps_a_preserved_argument_live(self):
        self.assertEqual(self.scan([
            0x0C000405, 0, 0x00A01021, 0x03E00008, 0,
            0x03E00008, 0,
        ]), "READ")

    def test_callee_kill_is_proved_on_every_return_path(self):
        self.assertEqual(self.scan([
            0x0C000405, 0, 0x00A01021, 0x03E00008, 0,
            0x24050000, 0x03E00008, 0,
        ]), "no")
        self.assertEqual(self.scan([
            0x0C000405, 0, 0x00A01021, 0x03E00008, 0,
            (4 << 26) | (4 << 21) | 3, 0,
            0x24050000, 0x03E00008, 0, 0x03E00008, 0,
        ]), "READ")

    def test_unknown_callee_remains_unknown_after_a_caller_kill(self):
        self.assertEqual(self.scan([
            0x0C000405, 0, 0x24050000, 0x03E00008, 0,
            0x0320F809, 0, 0x03E00008, 0,
        ]), "?")


if __name__ == "__main__":
    unittest.main()
