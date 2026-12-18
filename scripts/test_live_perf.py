import io
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import live_perf as live


class Parsing(unittest.TestCase):
    def test_stat_uses_process_time_without_children(self):
        line = "42 (odd ) name) S " + "0 " * 10 + "123 45 9 10 0 0 1 0 777 0"
        self.assertEqual(live.parse_stat(line), (777, 168))

    def test_rollup_and_status_fallback(self):
        self.assertEqual(live.memory("""Rss: 4096 kB
Pss: 2560 kB
Pss_Anon: 2048 kB
Private_Clean: 512 kB
Private_Dirty: 1024 kB
Shared_Dirty: 512 kB"""), {"rss_mib": 4, "pss_mib": 2.5, "private_mib": 1.5})
        self.assertEqual(live.memory("VmRSS: 0 kB\nPrivate_Dirty: 0 kB"),
                         {"rss_mib": 0, "pss_mib": None, "private_mib": None})

    def test_pmon_matches_device_and_whole_pid(self):
        output = """# gpu pid type sm mem enc dec jpg ofa fb ccpm command
# Idx # C/G % % % % % % MB MB name
0 123 G 88 22 - - - - 512 0 MediaOverlay
1 12 C+G 0 5 - - - - - 0 MediaOverlay
0 12 G - 7 - - - - 56 0 MediaOverlay"""
        self.assertEqual(live.pmon(output, 12, 0), {"gpu_sm_pct": None, "vram_mib": 56})
        self.assertEqual(live.pmon(output, 12, 1), {"gpu_sm_pct": 0, "vram_mib": None})
        self.assertEqual(live.pmon(output, 1, 0), {"gpu_sm_pct": None, "vram_mib": None})
        old = "# gpu pid type sm mem enc dec fb command\n0 12 G 8 1 - - 0 MediaOverlay"
        self.assertEqual(live.pmon(old, 12, 0), {"gpu_sm_pct": 8, "vram_mib": 0})

    def test_instances(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            with self.assertRaisesRegex(ValueError, "found 0"):
                live.instance(root)
            for pid in ("1", "2"):
                (root / pid).mkdir()
                (root / pid / "comm").write_text("MediaOverlay\n")
                (root / pid / "stat").write_text(f"{pid} (MediaOverlay) S 1")
            with self.assertRaisesRegex(ValueError, "found 2"):
                live.instance(root)
            (root / "2/stat").write_text("2 (MediaOverlay) Z 1")
            self.assertEqual(live.instance(root), root / "1")
            (root / "2/stat").write_text("2 (MediaOverlay) R 1")
            (root / "2/comm").write_text("MediaOverlayX\n")
            self.assertEqual(live.instance(root), root / "1")

    @patch.object(live, "query", side_effect=['s "Playing"', 's "Paused"', 's "Stopped"', ""])
    def test_state(self, query):
        self.assertEqual([live.playback("spotify") for _ in range(4)],
                         ["Playing", "Paused", "Stopped", None])


def run_data(cpu, gpu, state, last=None):
    rows = [dict.fromkeys(live.METRICS) for _ in range(2)]
    rows[0].update(cpu_pct=cpu, gpu_sm_pct=gpu, playback=state, interval_s=1)
    rows[1].update(cpu_pct=0, playback=last, interval_s=2)
    return dict(format=live.FORMAT, samples=rows, scenario="compact", requested_s=3,
                gpu_index=0, gpu_info=None, player="spotify", **live.summarize(rows, "Playing"))


class Aggregation(unittest.TestCase):
    def test_weighted_cpu_and_partial_data(self):
        run = run_data(150, 0, "Paused")
        self.assertEqual(run["playback"], "mixed")
        self.assertEqual(run["unknown_states"], 1)
        self.assertEqual(run["metrics"]["cpu_pct"]["mean"], 50)
        self.assertEqual(run["metrics"]["gpu_sm_pct"],
                         {"mean": 0, "peak": 0, "available": 1, "missing": 1})
        self.assertIsNone(run["metrics"]["pss_mib"]["mean"])

    def test_comparison(self):
        result = live.compare(run_data(60, 0, "Playing"), run_data(30, 4, "Paused"))
        changes = result["mean_changes"]
        self.assertEqual(changes["cpu_pct"], {"delta": -10, "relative_pct": -50})
        self.assertEqual(changes["gpu_sm_pct"], {"delta": 4, "relative_pct": None})
        self.assertIsNone(changes["rss_mib"]["delta"])
        self.assertIn("playback differs", result["warnings"])
        with self.assertRaises(ValueError):
            live.compare({"version": 1}, {})


class CommandLine(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.history = Path(directory.name)
        history = patch.object(live, "HISTORY", self.history)
        history.start()
        self.addCleanup(history.stop)

    @patch.object(live, "capture")
    def test_no_arguments_saves_and_matches(self, capture):
        def measure(args):
            self.assertEqual((args.duration, args.player, args.gpu), (60, "spotify", 0))
            run = run_data(60 if capture.call_count == 1 else 30, 4, "Playing", "Playing")
            run.update(scenario=args.scenario, duration_s=60, requested_s=60,
                       started_utc=f"2026-01-01T00:0{capture.call_count}:00+00:00")
            return run

        capture.side_effect = measure
        with patch("sys.stdout", new_callable=io.StringIO) as output:
            live.main([])
            live.main(["--scenario", "expanded"])
            self.assertNotIn("Compared with", output.getvalue())
            live.main([])
            self.assertIn("Compared with run-2026-01-01T00:01", output.getvalue())
            self.assertIn("-50.0%", output.getvalue())
        self.assertEqual(len(list(self.history.glob("*.json"))), 3)

    def test_unstable_playback_is_excluded(self):
        run = run_data(60, 4, "Paused")
        run.update(duration_s=3, started_utc="2026-01-01")
        with patch("sys.stdout", new_callable=io.StringIO) as output:
            live.report(run)
            self.assertIn("Skipping automatic comparison", output.getvalue())
        run.update(started_utc="2026-01-02", playback="Playing", unknown_states=0)
        self.assertIsNone(live.previous_run(run))

    @patch.object(live, "capture", return_value={"format": live.FORMAT})
    def test_capture_stays_json_only(self, capture):
        with patch("sys.stdout", new_callable=io.StringIO) as output:
            live.main(["--duration", "1", "--scenario", "expanded", "capture", "--gpu", "2"])
            args = capture.call_args.args[0]
            self.assertEqual((args.duration, args.scenario, args.gpu), (1, "expanded", 2))
            self.assertEqual(json.loads(output.getvalue()), capture.return_value)
        self.assertEqual(list(self.history.iterdir()), [])


if __name__ == "__main__":
    unittest.main()
