import unittest

from native_runs import check_progress


def samples(*values):
    return [line for frame, updates in values for line in (
        f'[  1.0s] frame {frame} cycles 295M jobs 4 prims 0',
        f'          game updates {updates}',
    )]


class ProgressTests(unittest.TestCase):
    def test_frozen_game_is_not_a_successful_no_halt_run(self):
        lines = samples((60, 12), (120, 72), (180, 72), (420, 72))
        lines.append('halted: None')
        self.assertIn('stalled at 72', check_progress(lines))

    def test_boot_delay_and_counter_wrap_allow_real_progress(self):
        self.assertIsNone(check_progress(samples(
            (60, 0), (600, 0), (660, 10), (720, 0xffffffff),
            (780, 0), (840, 60),
        )))

    def test_missing_or_never_started_updates_fail(self):
        self.assertIsNotNone(check_progress(['halted: None']))
        self.assertIsNotNone(check_progress(samples((60, 0), (600, 0))))

    def test_a_later_update_does_not_hide_an_earlier_stall(self):
        self.assertIsNotNone(check_progress(samples(
            (60, 10), (360, 10), (420, 11),
        )))


if __name__ == '__main__':
    unittest.main()
