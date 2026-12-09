"""#384: a mix drives each stretch of track with the model that drives it best."""

import json
import tempfile
import unittest
from pathlib import Path

import numpy as np

from laptrace_ml import drive as D
from laptrace_ml import mix as M

BASE = np.array([1.0, 0.0, 0.0])
OTHER = np.array([-1.0, 2.0, 0.0])


def mixer(secs, length=1000.0, blend=20.0):
    return D.Mix(lambda h: BASE, [(lambda h: OTHER, secs)], length, blend)


class MixTest(unittest.TestCase):
    def test_base_outside_member_inside_blended_at_the_ends(self):
        m = mixer([(400, 600)])
        h = np.zeros((30, 3))
        for s, w in ((100, 0.0), (390, 0.0), (400, 0.5), (410, 1.0), (500, 1.0), (600, 0.5), (610, 0.0)):
            m.at = s
            np.testing.assert_allclose(m(h), (1 - w) * BASE + w * OTHER, err_msg=f"station {s}")

    def test_unknown_station_is_the_base(self):
        m = mixer([(0, 1000)])
        m.at = None
        np.testing.assert_allclose(m(np.zeros((30, 3))), BASE)

    def test_a_section_across_the_line(self):
        m = mixer([(900, 1100)])
        self.assertEqual(m.weight(m.members[0][1], 50.0), 1.0)
        self.assertEqual(m.weight(m.members[0][1], 950.0), 1.0)
        self.assertEqual(m.weight(m.members[0][1], 500.0), 0.0)

    def test_policy_step_passes_the_station(self):
        m = mixer([(400, 600)])
        norm = dict(mu=[0.0] * 23, sd=[1.0] * 23, steer_mu=0.0, steer_sd=0.1)
        line = D.Line(np.stack([np.arange(1000.0), np.zeros(1000)], axis=1), np.zeros(1000))
        p = D.Policy(m, norm, "c", line)
        raw = np.zeros(23)
        self.assertGreater(p.step(raw, station=100.0)[0], 0)  # BASE steers +
        p.reset()
        self.assertLess(p.step(raw, station=500.0)[0], 0)  # OTHER steers -
        p.reset()
        self.assertGreater(p.step(raw)[0], 0)  # no station: the base

    def test_stats_count_where_runs_go_off(self):
        with tempfile.TemporaryDirectory() as d:
            def run(name, model, stations, off, temp=0.0):
                lines = [dict(model=model, explore=dict(temp=temp))]
                lines += [dict(st=s, ph="rl") for s in stations]
                lines.append(dict(end="off track: 0.8 m past the left edge" if off else "Stop pressed"))
                Path(d, f"{name}-drive.jsonl").write_text("\n".join(json.dumps(x) for x in lines))

            run("a", "/m/x/work/rl/c.rl.pt", range(0, 500, 10), off=True)
            run("b", "/m/x/work/rl/c.rl.pt", range(0, 300, 10), off=False)
            run("c", "/m/x/work/rl/c.rl.pt", range(0, 900, 10), off=True, temp=3.0)  # too noisy: left out
            st = M.section_stats(sorted(Path(d).glob("*-drive.jsonl")), 1000.0, 200.0)
            s = st["/m/x/work/rl/c.rl.pt"]
            self.assertEqual(s[0], [2, 0])
            self.assertEqual(s[1], [2, 0])
            self.assertEqual(s[2], [0, 1])
            self.assertNotIn(4, s)
            self.assertEqual(M.model_name("/m/night/combo/gen-023/work/rl/c.rl.pt"), "gen-023")

    def test_parse_member(self):
        self.assertEqual(M.parse_member("/a/b.rl.pt=1600-2361,0-100"), ("/a/b.rl.pt", [(1600.0, 2361.0), (0.0, 100.0)]))


if __name__ == "__main__":
    unittest.main()


class DistillTeacherTest(unittest.TestCase):
    def test_batched_teacher_matches_the_live_mix(self):
        import torch

        from laptrace_ml import distill as Di

        base = lambda h: torch.tensor([1.0, 0.0, 0.0]).expand(h.shape[0], 3)
        other = lambda h: torch.tensor([-1.0, 2.0, 0.0]).expand(h.shape[0], 3)
        secs = [(900.0, 1100.0), (400.0, 600.0)]
        live = D.Mix(lambda h: BASE, [(lambda h: OTHER, secs)], 1000.0, 20.0)

        class Env:
            s = torch.tensor([100.0, 395.0, 400.0, 500.0, 605.0, 950.0, 1050.0, 2400.0])
            hist = torch.zeros(8, 30, 3)

        out = Di.mix_teacher(base, [(other, secs)], 1000.0, 20.0)(Env)
        for i, s in enumerate(Env.s.tolist()):
            live.at = s % 1000.0
            np.testing.assert_allclose(out[i].numpy(), live(np.zeros((30, 3))), atol=1e-6, err_msg=f"station {s}")
