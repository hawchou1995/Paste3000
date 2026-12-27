"""Offline framework dumps only. Never connect to a device here."""
import unittest
import run


HOME = 'com.android.launcher3/.Launcher'
APP = run.APP + '/app.paste3000.companion.MainActivity'


def resumed(component):
    return '  topResumedActivity=ActivityRecord{ba3ac u0 ' + component + ' t5}'


def focus(component):
    return '  mCurrentFocus=Window{456e7 u0 ' + component + '}'


class Visibility(unittest.TestCase):
    def test_history_entry_is_not_a_foreground_activity(self):
        dump = resumed(HOME) + '\n  Hist #0: ActivityRecord{d833e u0 ' + APP + ' t12}'
        self.assertTrue(run.focused_activity(dump, focus(HOME), False))

    def test_both_signals_are_required(self):
        for records, window in [('', ''), (resumed(APP), focus(HOME)), (resumed(HOME), focus(APP)),
                                (resumed(APP), 'mCurrentFocus=null'), (resumed(HOME), 'mCurrentFocus=null')]:
            for foreground in (True, False):
                self.assertFalse(run.focused_activity(records, window, foreground))

    def test_foreground_and_second_display(self):
        self.assertTrue(run.focused_activity(resumed(APP), focus(APP), True))
        self.assertFalse(run.focused_activity(resumed(HOME) + '\n' + resumed(APP), focus(HOME), False))
        self.assertFalse(run.focused_activity(resumed(APP), focus(APP), False))


if __name__ == '__main__':
    unittest.main()
