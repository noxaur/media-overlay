import unittest

from usage import gpu_delta, summary


class UsageTest(unittest.TestCase):
    def test_gpu_missing_reset_or_replaced_is_unknown(self):
        before = {(7, 1): 10}
        for after in [{}, {(7, 1): 9}, {(7, 2): 20}]:
            self.assertIsNone(gpu_delta(before, after, {7}))
        self.assertIsNone(gpu_delta({}, {}, {7}))
        self.assertEqual(gpu_delta(before, before, {7}), 0)

    def test_gpu_is_summed_by_client_and_process(self):
        a = {(7, 1): 100, (7, 2): 10, (8, 3): 20, (9, 4): 30}
        b = {(7, 1): 102, (7, 2): 15, (8, 3): 21, (9, 4): 80}
        self.assertEqual(gpu_delta(a, b, {7, 8}), 8)

    def test_spikes_and_unknown_samples_survive_summary(self):
        rows = [dict(cpu=0.05, tree_mb=16, peak_mb=225, gpu=0, windowserver_gpu=1) for _ in range(100)]
        rows[-1].update(cpu=8, tree_mb=40, gpu=None)
        result = summary(rows)
        self.assertEqual(result['cpu_p99'], 0.05)
        self.assertEqual(result['cpu_max'], 8)
        self.assertEqual(result['app_lifetime_peak_mb'], 225)
        self.assertEqual(result['tree_mb_max'], 40)
        self.assertIsNone(result['gpu_max'])
        self.assertEqual(result['gpu_samples'], 99)
        self.assertEqual(result['gpu_observed_max'], 0)

    def test_unavailable_gpu_is_not_idle(self):
        result = summary([dict(cpu=1, tree_mb=10, peak_mb=11, gpu=None, windowserver_gpu=None)])
        self.assertEqual(result['gpu_samples'], 0)
        self.assertIsNone(result['gpu_observed_max'])
        self.assertIsNone(result['gpu_max'])
