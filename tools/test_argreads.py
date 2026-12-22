from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest


class ArgReadsTests(unittest.TestCase):
    @staticmethod
    def image(elf, instructions):
        image = bytearray(84)
        image[:4] = b"\x7fELF"
        struct.pack_into("<I", image, 28, 52)
        struct.pack_into("<H", image, 44, 1)
        struct.pack_into("<8I", image, 52, 1, 84, 0x1000, 0x1000,
                         4 * len(instructions), 4 * len(instructions), 5, 4)
        image.extend(struct.pack("<" + "I" * len(instructions), *instructions))
        elf.write_bytes(image)

    def scan(self, instructions, register="a1"):
        with tempfile.TemporaryDirectory() as directory:
            elf = Path(directory) / "test.elf"
            audit = Path(directory) / "audit.txt"
            self.image(elf, instructions)
            audit.write_text(f"0x00001000 {register}\n")
            result = subprocess.run(
                [sys.executable, str(Path(__file__).with_name("argreads.py")),
                 str(elf), str(audit)],
                check=True, capture_output=True, text=True,
            )
            return result.stdout.split()[-1]

    def site(self, caller, callee, lane="t0", index=1, parent=(), target=0x1080, actions=None, ledger=""):
        """Build three miniature functions with their own symbol boundaries."""
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "tools").mkdir()
            (root / "generated").mkdir()
            script = root / "tools/argreads.py"
            script.write_bytes(Path(__file__).with_name("argreads.py").read_bytes())
            (root / "generated/ee-symbols.tsv").write_text(
                "s00 00001000 00001040 o parent\ns00 00001040 00001080 o caller\n"
                "s00 00001080 000010c0 o callee\n")
            if ledger:
                (root / "docs/porting").mkdir(parents=True)
                (root / "docs/porting/late-args.tsv").write_text("header\n" + ledger)
            words = [0] * 48
            for offset, body in ((0, parent), (16, caller), (32, callee)):
                words[offset:offset + len(body)] = body
            elf = root / "test.elf"
            self.image(elf, words)
            indices = (index,) if isinstance(index, int) else index
            row = "".join(f"{target:08x} {lane} 5 0 {0x1048 + 4*i:08x} 0 1 fixture\n" for i in indices)
            result = subprocess.run([sys.executable, str(script), str(elf), "-"],
                                    input=row, check=True, capture_output=True, text=True)
            self.assertEqual(result.stdout.split()[:2], [f"{target:08x}", lane])
            verdict = result.stdout.split()[2]
            sites = [line.split() for line in result.stderr.splitlines()]
            self.assertEqual([s[5] for s in sites], actions or ["skip" if verdict == "no" else "check"])
            for s in sites:
                self.assertEqual(s[6:], [] if s[5] == "skip" else ["OPEN" if ledger else "NEW", "fixture"])
            return verdict, sites[0][3]

    def test_wrong_fifth_argument_and_float(self):
        jal, ret = 0x0C000420, 0x03E00008
        self.site([0x24080005, jal, 0], [ret, 0x01001021],
                  ledger="00001080\tf\tt0,t1\tOPEN\t00001044,00002000\twhy\n")
        self.assertEqual(self.site([0x24080005, jal, 0], [ret, 0x01001021]), ("READ", "SET"))
        self.assertEqual(self.site([0, jal, 0x44827000], [ret, 0x44027000], "f14"),
                         ("READ", "SET"))
        self.assertEqual(self.site([0x24080005, jal, 0], [ret, 0]), ("no", "SET"))

    def test_reads_survive_unsupported_forwarding(self):
        forward = [0, 0x0C000420, 0]
        reader = [0x03E00008, 0x01001021]
        self.assertEqual(self.site(forward, reader, parent=[0x0C000410, 0x24080005]),
                         ("READ", "INCOMING"))
        self.assertEqual(self.site(forward, reader), ("READ", "INCOMING"))

    def test_sprintf_dropped_fifth_argument_stays_reported(self):
        spill = [0x27BDFFC0] + [(0x3F << 26) | (29 << 21) | ((8 + n) << 16)
                               | (32 + 8 * n) for n in range(4)]
        caller = [0x24080005, 0x0C000420, 0]
        self.assertEqual(self.site(caller, spill + [0x03E00008, 0]), ("SAVE", "SET"))
        wrapper = [0x0C000424, 0, 0x03E00008, 0]
        self.assertEqual(self.site(caller, wrapper + spill + [0x03E00008, 0]), ("SAVE", "SET"))
        self.assertEqual(self.site(caller, spill[:2] + [0x03E00008, 0]), ("READ", "SET"))

    def test_conditional_write_disqualifies_argument_save_bank(self):
        for move in (0x0043480B, 0x0043480A):  # movn/movz t1, v0, v1
            self.assertEqual(self.scan([
                0x27BDFFC0, move, 0xFFA80020, 0xFFA90028,
                0xFFAA0030, 0xFFAB0038, 0x03E00008, 0,
            ], "t0"), "READ")

    def test_code_after_an_unconditional_branch_is_not_scanned(self):
        for branch in (0x10000002, 0x50000002):  # b, plain and likely, over a read of t0
            self.assertEqual(self.scan([branch, 0, 0x01001021, 0x24080000, 0x03E00008, 0], "t0"), "no")
        self.assertEqual(self.scan([0x10400002, 0, 0x01001021, 0x24080000, 0x03E00008, 0], "t0"), "READ")

    def test_caller_control_flow_and_delay_slots(self):
        jal, ret, put, use = 0x0C000420, 0x03E00008, 0x24080005, 0x01001021
        reader = [ret, use]
        # Skip an earlier call on one path, but never reuse its delay-slot write.
        self.assertEqual(self.site([put, 0x10800003, 0, jal, 0, jal, 0], reader, index=5),
                         ("READ", "SET"))
        self.assertEqual(self.site([jal, put, jal, 0], reader, index=2), ("READ", "LEFTOVER"))
        self.assertEqual(self.site([put, use, jal, 0], reader, index=2), ("READ", "LEFTOVER"))
        # A likely slot writes only on the taken path, which returns before this call.
        self.assertEqual(self.site([0x50800003, put, jal, 0, ret, 0], reader, index=2),
                         ("READ", "INCOMING"))
        self.assertEqual(self.site([0x10000002, 0, put, jal, 0], reader, index=3),
                         ("READ", "INCOMING"))

    def test_unusable_return_address(self):
        self.assertEqual(self.site([0x24080005, 0x08000420, 0], [0x03E00008, 0x01001021]),
                         ("READ", "?"))
        self.assertEqual(self.site([0x24080005, 0x0320F809, 0], [], target=0x4000),
                         ("no", "?"))

    def test_argument_reuse_thunks_and_jump_table(self):
        jal, ret, put = 0x0C000420, 0x03E00008, 0x24080005
        reader, float_reader = [ret, 0x01001021], [ret, 0x44027000]
        # MeasureRow 2cc680 checks t0, 17cfc0 copies f14 into f15.
        self.assertEqual(self.site([put, 0x11000003, 0, jal, 0], reader, index=3), ("READ", "SET"))
        self.assertEqual(self.site([0x44827000, 0x460073C6, jal, 0], float_reader, "f14", 2),
                         ("READ", "LEFTOVER"))
        # Forwarding thunks 1ddd10 and 320c30 lack direct parents.
        for lane, body in (("t0", reader), ("f14", float_reader)):
            self.assertEqual(self.site([0, jal, 0x24840004], body, lane), ("READ", "INCOMING"))
        # Only a computed jump reaches 15d22c.
        self.assertEqual(self.site([0x00800008, 0, put, jal, 0], reader, index=3), ("READ", "?"))

    def test_pair_keeps_individual_site_actions(self):
        jal, ret = 0x0C000420, 0x03E00008
        caller = [0x24080005, 0x11000005, 0, jal, 0, jal, 0]
        # Null-checked SET followed by an unsupported site at the same target.
        for callee, verdict, second in (([0x00800008, 0], "?", "skip"),
                                        ([ret, 0x01001021], "READ", "check")):
            self.assertEqual(self.site(caller, callee, index=(3, 5), actions=["check", second]),
                             (verdict, "SET"))

    def test_possible_writes_and_regimm(self):
        ret, use, jal = 0x03E00008, 0x01001021, 0x0C000420
        for move in (0x0043400A, 0x0043400B):
            self.assertEqual(self.scan([move, ret, use], "t0"), "READ")
            self.assertEqual(self.scan([0x10000001, move, ret, use], "t0"), "READ")
            self.assertEqual(self.site([0, jal, move], [ret, use]), ("READ", "SET"))
        for left, right in ((0x68880007, 0x6C880000), (0x88880003, 0x98880000)):
            self.assertEqual(self.scan([left, right, ret, use], "t0"), "no")
            self.assertEqual(self.scan([left, right + 1, ret, 0], "t0"), "READ")
            self.assertEqual(self.scan([ret, left, right], "t0"), "READ")
            self.assertEqual(self.scan([right, ret, 0], "t0"), "READ")
        # mtsab and mtsah share REGIMM with branches.
        for op in (0x04980002, 0x04990002):
            self.assertEqual(self.scan([op, 0, 0x24080000, ret, use], "t0"), "no")

    def test_bad_extended_rows_are_errors(self):
        with tempfile.TemporaryDirectory() as directory:
            elf = Path(directory) / "test.elf"
            self.image(elf, [0x03E00008, 0])
            for bad in ("t0 5 6", "f14 1 2 no 0 1 test", "t0 5 6 00001008 0 1"):
                result = subprocess.run([sys.executable, str(Path(__file__).with_name("argreads.py")),
                                         str(elf), "-"], input="00001000 " + bad + "\n",
                                        capture_output=True, text=True)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("invalid extended audit row 1", result.stderr)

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

    def test_cycle_is_unknown_unless_a_path_reads_the_lane(self):
        loop = (4 << 26) | (4 << 21) | 0xffff
        self.assertEqual(self.scan([loop, 0, 0x03E00008, 0], "t0"), "?")
        self.assertEqual(self.scan([loop, 0, 0x03E00008, 0x01001021], "t0"), "READ")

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

    def test_floating_arguments_are_distinct_from_gprs(self):
        ret = 0x03E00008
        for name, f in (("f14", 14), ("f15", 15)):
            with self.subTest(register=name):
                load = (0x31 << 26) | (4 << 21) | (f << 16)
                store = (0x39 << 26) | (4 << 21) | (f << 16)
                mfc1 = (0x11 << 26) | (8 << 16) | (f << 11)
                mtc1 = mfc1 | (4 << 21)
                self.assertEqual(self.scan([ret, store], name), "READ")
                self.assertEqual(self.scan([load, ret, store], name), "no")
                self.assertEqual(self.scan([mfc1, ret, 0], name), "READ")
                self.assertEqual(self.scan([mtc1, ret, mfc1], name), "no")
                self.assertEqual(self.scan([mtc1, ret, 0], "t0"), "READ")
                self.assertEqual(self.scan([mfc1, ret, mtc1], "t0"), "no")
                self.assertEqual(self.scan([0x24000000 | (f << 16), ret, store], name), "READ")

    def test_float_operands_and_call_continuations(self):
        ret = 0x03E00008
        single = (0x11 << 26) | (0x10 << 21)
        add = single | (14 << 16) | (15 << 11) | (14 << 6)
        sqrt = single | (14 << 16) | (15 << 6) | 4
        mov = single | (14 << 11) | (15 << 6) | 6
        compare = single | (15 << 16) | 0x32
        self.assertEqual(self.scan([ret, add], "f14"), "READ")
        self.assertEqual(self.scan([ret, add], "f15"), "READ")
        self.assertEqual(self.scan([ret, sqrt], "f14"), "READ")
        self.assertEqual(self.scan([ret, compare], "f15"), "READ")
        self.assertEqual(self.scan([mov, ret, compare], "f15"), "no")
        for delay, expected in ((0, "READ"), (sqrt, "no")):
            self.assertEqual(self.scan([
                0x0C000405, 0, compare, ret, 0, ret, delay,
            ], "f15"), expected)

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
