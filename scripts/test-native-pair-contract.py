"""Pure paired result validation. No process launch or Win32 import."""
import json
import unittest
import native_pair as pair


class Contract(unittest.TestCase):
    def sample(self, index=0):
        return {'round':index, 'readyMs':2,'firstFrameMs':3,'ftsMs':[0.5]*10}

    def test_rejects_changed_schema_and_incoherent_timing(self):
        for value in (True, -1, float('inf'), float('nan'), '3', None):
            for key in ('readyMs','firstFrameMs','ftsMs'):
                row=self.sample()
                row[key]=value if key!='ftsMs' else [value]+row[key][1:]
                with self.assertRaises(ValueError):
                    pair.parse_sample('PAIR_SAMPLE '+json.dumps(row),0)
        for change in ({'round':1},{'round':False},{'ftsMs':[1]*9},{'extra':'raw'}, {'readyMs':4}):
            with self.assertRaises(ValueError):
                pair.parse_sample('PAIR_SAMPLE '+json.dumps(self.sample()|change),0)
        self.assertEqual(pair.parse_sample('PAIR_SAMPLE '+json.dumps(self.sample()),0),self.sample())

    def test_failure_diagnostics_accept_only_fixed_stages(self):
        raw = b'PAIR_STAGE app\r\nPAIR_STAGE window\r\nC:/private/data\n'
        self.assertEqual(pair.last_stage(raw), 'window')
        self.assertEqual(pair.last_stage(b'PAIR_STAGE app\nPAIR_STAGE ready\n'), 'ready')
        for data in (b'', b'PAIR_STAGE window data', b'PAIR_STAGE C:/private',
                     b'PAIR_STAGE not-allowed', b'Error: unknown', b'garbage PAIR_STAGE app'):
            self.assertEqual(pair.last_stage(data), 'unknown')
        for raw, reason in ((b'', 'early-exit'), (b'untrusted path', 'unexpected-output'),
                            (b'PAIR_SAMPLE {}', 'invalid-sample')):
            with self.assertRaises(pair.PairFailure) as caught:
                pair.read_sample(raw, 0)
            self.assertEqual(str(caught.exception), reason)
        valid = 'PAIR_SAMPLE ' + json.dumps(self.sample())
        self.assertEqual(pair.read_sample((valid + '\r\n').encode(), 0), valid)

    def test_process_and_duration_gates(self):
        points=[dict(seconds=5*i, privateBytes=9000000, workingBytes=5000000,
                     cpuSeconds=i/10, processes=2, webviews=0) for i in range(61)]
        pair.validate_series(points,'slint')
        for series in (points[:-1],points[:1]+points[12:],points[::-1],points[:25]+[dict(points[25],webviews=1)]+points[26:]):
            with self.assertRaises(ValueError):
                pair.validate_series(series,'slint')
        with self.assertRaises(ValueError):
            pair.validate_series(points,'tauri')
        pair.validate_series([dict(row,webviews=1) for row in points],'tauri')

    def test_five_minutes_means_elapsed_since_the_first_snapshot(self):
        points = [dict(seconds=5*i, privateBytes=1, workingBytes=1, processes=2,
                       webviews=1, cpuSeconds=0) for i in range(61)]
        points[0]['seconds'] = 0.125
        with self.assertRaisesRegex(pair.PairFailure, '^series-span$'):
            pair.validate_series(points, 'tauri')
        points[-1]['seconds'] = 300.125
        pair.validate_series(points, 'tauri')
        for key, val, why in [('privateBytes',0,'memory'), ('workingBytes',0,'memory'),
                              ('webviews',0,'browser'), ('webviews',2,'processes'),
                              ('seconds',4,'interval'), ('cpuSeconds',-1,'cpu')]:
            bad = points.copy()
            bad[2] = dict(bad[2], **{key:val})
            with self.assertRaisesRegex(pair.PairFailure, '^series-2-'+why+'$'):
                pair.validate_series(bad, 'tauri')

    def test_sampling_deadlines_include_the_initial_collection_cost(self):
        from unittest.mock import patch
        from types import SimpleNamespace
        import contextlib
        clock = [80.0]
        process = SimpleNamespace(pid=7, create_time=lambda:1, name=lambda:'fixture.exe',
                                  children=lambda recursive:[], is_running=lambda:True,
                                  oneshot=contextlib.nullcontext,
                                  cpu_times=lambda:SimpleNamespace(user=0, system=1))
        def snapshot():
            clock[0] += 0.125 if clock[0] == 80.0 else 0.001
            return SimpleNamespace(private=7, rss=5)
        process.memory_info = snapshot
        fake = SimpleNamespace(perf_counter=lambda:clock[0], monotonic=lambda:clock[0],
                               sleep=lambda delay:clock.__setitem__(0,clock[0]+delay))
        with patch.dict('sys.modules', psutil=SimpleNamespace(Process=lambda pid:process)), \
                patch.object(pair,'time',fake):
            series = pair.measure(7,'slint')
        self.assertEqual(len(series),61)
        self.assertGreaterEqual(series[-1]['seconds']-series[0]['seconds'],300)

    def test_one_new_process_then_two_window_reopens_per_cycle(self):
        lines=['PAIR_SAMPLE '+json.dumps(self.sample(i)) for i in range(3)]+['PAIR_PASS']
        samples=pair.validate_run(lines,b'a',b'a',process_index=4)
        self.assertEqual([(s['processIndex'],s['sampleKind']) for s in samples],
                         [(4,'new-process'),(4,'window-reopen'),(4,'window-reopen')])
        for bad in (0, 6, True, '1'):
            with self.assertRaises(ValueError):
                pair.validate_run(lines,b'a',b'a',process_index=bad)

    def test_cleanup_ignores_only_already_vanished_children(self):
        import tempfile
        from pathlib import Path
        with tempfile.TemporaryDirectory() as root:
            folder=Path(root)/'fixture'
            folder.mkdir()
            vanished=folder/'webview'/'cache'
            pair.cleanup_error(folder,vanished,FileNotFoundError())
            for path,error in [(folder,FileNotFoundError()),(folder.parent/'other',FileNotFoundError()),
                               (vanished,PermissionError()),(vanished,OSError())]:
                with self.assertRaises(type(error)):
                    pair.cleanup_error(folder,path,error)
            pair.cleanup_fixture(folder)
            self.assertFalse(folder.exists())
            with self.assertRaises(FileNotFoundError):
                pair.cleanup_fixture(folder)

    @unittest.skipUnless(pair.sys.platform == 'win32', 'Windows sharing violation')
    def test_cleanup_retries_a_webview_file_until_its_writer_closes(self):
        import tempfile
        from pathlib import Path
        from unittest.mock import patch
        with tempfile.TemporaryDirectory() as root:
            fixture = Path(root) / 'fixture'
            sessions = fixture / 'pair-webview-test' / 'EBWebView' / 'Default' / 'EdgeSessions'
            sessions.mkdir(parents=True)
            log = sessions / 'SessionRestoreLog'
            with log.open('wb') as writer:
                def release(delay):
                    self.assertGreater(delay, 0)
                    self.assertTrue(log.exists())
                    writer.close()
                with patch.object(pair.time, 'sleep', side_effect=release) as retry:
                    pair.cleanup_fixture(fixture)
                    retry.assert_called_once()
            self.assertFalse(fixture.exists())

    def test_cleanup_bounds_sharing_retries_and_rejects_access_denied(self):
        from unittest.mock import patch
        from pathlib import Path
        for code in (32, 5):
            error = PermissionError('fixture in use')
            error.winerror = code
            with patch.object(pair.shutil, 'rmtree', side_effect=error) as remove, \
                    patch.object(pair.time, 'sleep') as pause:
                with self.assertRaises(PermissionError) as caught:
                    pair.cleanup_fixture(Path('fixture'))
                self.assertIs(caught.exception, error)
                self.assertEqual(remove.call_count, pause.call_count + 1)
                if code == 32:
                    self.assertGreater(pause.call_count, 0)
                    self.assertLessEqual(sum(c.args[0] for c in pause.call_args_list), 10)
                else:
                    pause.assert_not_called()

    def test_orders_cover_both_start_positions(self):
        orders=pair.paired_orders()
        self.assertEqual(len(orders),5)
        self.assertTrue(all(sorted(item)==['slint','tauri'] for item in orders))
        self.assertIn(sum(item[0]=='tauri' for item in orders),(2,3))

    def test_file_identity_and_sequence(self):
        pair.validate_run(['PAIR_SAMPLE '+json.dumps(self.sample(i)) for i in range(3)]+['PAIR_PASS'],b'a',b'a',1)
        for suffix in ([],['PAIR_PASS','PAIR_PASS'],['other']):
            with self.assertRaises(ValueError):
                pair.validate_run(['PAIR_SAMPLE '+json.dumps(self.sample(i)) for i in range(3)]+suffix,b'a',b'a',1)
        with self.assertRaises(ValueError):
            pair.validate_run(['PAIR_SAMPLE '+json.dumps(self.sample(i)) for i in range(3)]+['PAIR_PASS'],b'a',b'b',1)

if __name__=='__main__':
    unittest.main()
