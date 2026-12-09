//! Night training's progress bar (#357): where the cycle is and how long
//! until its next result, for the ML driver page (`night.progress` in
//! `GET /api/mlnight`).
//!
//! - **collecting**: the champion drives episode n of `learn_every`.
//! - **learning**: nightlearn.py, AC closed. It writes `<gen dir>/progress.json`
//!   (ml/laptrace_ml/nightprogress.py): the stage, PPO's update k of N, its own
//!   fraction and time left. Between its writes the clock moves on here
//!   ([`learning`]): the fraction and time left at the last write, plus the
//!   time since.
//! - **ab**: a candidate drives episode k of `ab_episodes`, against the
//!   champion's paired results.
//!
//! The times left for collecting and the A/B are from tonight's own pace
//! (start to start of its last episodes). Nothing here is animated: no data,
//! no bar.

use serde::{Deserialize, Serialize};

use crate::mlgen::{Gen, GenView, Result1};
use crate::mlnight::Episode;

/// Episodes of tonight whose start-to-start spacing gives the pace.
const PACE_OF: usize = 20;
/// A progress file older than this is not moved on (the job may hang): shown as written.
const STALE_S: f64 = 900.0;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Progress {
    /// "collecting", "learning", "ab".
    pub phase: &'static str,
    /// "Collecting: episode 3 of 10", "Learning gen 4: Training · update 120 of 300", "Testing gen 4: episode 2 of 5".
    pub text: String,
    /// Learning: its stage ("wait", "prepare", "eval_before", "train", "eval_after"), and all of them in order.
    pub stage: Option<String>,
    pub stages: Vec<String>,
    /// Steps of the phase (episodes, updates) when it has some.
    pub done: Option<f64>,
    pub total: Option<f64>,
    /// 0..1 of the phase; None: no honest number (waiting).
    pub frac: Option<f64>,
    /// Seconds until the phase's result (an estimate).
    pub eta_s: Option<f64>,
    /// The A/B: the champion's paired average distance and the candidate's, so far.
    pub champion_m: Option<f64>,
    pub candidate_m: Option<f64>,
    /// The generations the A/B compares, or the one being learnt.
    pub r#gen: Option<u32>,
    pub champion: Option<u32>,
}

impl Progress {
    fn new(phase: &'static str, text: String) -> Progress {
        Progress { phase, text, stage: None, stages: vec![], done: None, total: None, frac: None, eta_s: None, champion_m: None, candidate_m: None, r#gen: None, champion: None }
    }
}

/// nightprogress.py's file.
#[derive(Deserialize, Debug, Default)]
struct File {
    stage: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    stages: Vec<String>,
    frac: Option<f64>,
    eta_s: Option<f64>,
    done: Option<f64>,
    total: Option<f64>,
    #[serde(default)]
    unit: Option<String>,
    at_s: f64,
}

/// The learning phase from progress.json's text, moved on to `now_s` (unix seconds).
pub fn learning(json: &str, now_s: f64, r#gen: u32, from: u32) -> Option<Progress> {
    let f: File = serde_json::from_str(json).ok()?;
    let dt = (now_s - f.at_s).max(0.0);
    let (frac, eta) = match (f.frac, f.eta_s) {
        (Some(fr), Some(eta)) if dt < STALE_S => {
            // The whole cycle's length at the last write: spent / frac = spent + eta.
            let spent = if fr < 1.0 { fr * eta / (1.0 - fr) } else { 0.0 };
            let total = spent + eta;
            if total > 0.0 { (Some(((spent + dt) / total).min(1.0)), Some((eta - dt).max(0.0))) } else { (Some(fr), Some(0.0)) }
        }
        (fr, eta) => (fr, eta),
    };
    let mut what = if f.label.is_empty() { f.stage.clone() } else { f.label.clone() };
    if let (Some(d), Some(t), Some(u)) = (f.done, f.total, f.unit.as_deref()) {
        if t > 0.0 {
            what = format!("{what} · {} {:.0} of {:.0}", u.trim_end_matches('s'), d, t);
        }
    }
    let mut p = Progress::new("learning", format!("Learning gen {gen} from gen {from}: {what}"));
    p.stage = Some(f.stage);
    p.stages = f.stages;
    p.done = f.done;
    p.total = f.total;
    p.frac = frac;
    p.eta_s = eta.map(|e| e.round());
    p.r#gen = Some(r#gen);
    p.champion = Some(from);
    Some(p)
}

/// Learning, before nightlearn.py wrote anything (AC closing, the process starting).
pub fn learning_starting(doing: &str, r#gen: Option<u32>, from: u32) -> Progress {
    let mut p = Progress::new("learning", if doing.is_empty() { "Learning".into() } else { doing.to_string() });
    p.r#gen = r#gen;
    p.champion = Some(from);
    p.stage = Some("wait".into());
    p
}

/// Seconds from one episode's start to the next, over tonight's last ones (None: fewer than two).
pub fn pace_s(eps: &[Episode], night_ms: Option<u64>) -> Option<f64> {
    let night = night_ms?;
    let mut t: Vec<u64> = eps.iter().filter(|e| e.night_ms == night).map(|e| e.started_ms).collect();
    t.sort_unstable();
    let t = &t[t.len().saturating_sub(PACE_OF)..];
    (t.len() >= 2).then(|| (t[t.len() - 1] - t[0]) as f64 / 1000.0 / (t.len() - 1) as f64)
}

/// Time left for `left` more episodes at `pace`, less what the current one has run (since the last end).
fn eta(left: u32, pace: Option<f64>, since_last_end_s: Option<f64>) -> Option<f64> {
    let p = pace?;
    Some((left as f64 * p - since_last_end_s.unwrap_or(0.0)).max(0.0).round())
}

/// Collecting: `since` episodes driven of `every`; `current`: one is on (or being started).
pub fn collecting(since: u32, every: u32, current: bool, pace: Option<f64>, since_last_end_s: Option<f64>) -> Progress {
    let since = since.min(every);
    let n = if current { (since + 1).min(every) } else { since };
    let mut p = Progress::new("collecting", format!("Collecting: episode {n} of {every}"));
    p.done = Some(since as f64);
    p.total = Some(every as f64);
    p.frac = Some(if every > 0 { since as f64 / every as f64 } else { 0.0 });
    p.eta_s = eta(every - since, pace, since_last_end_s);
    p
}

fn mean(r: &[Result1]) -> Option<f64> {
    (!r.is_empty()).then(|| r.iter().map(|x| x.distance_m).sum::<f64>() / r.len() as f64)
}

/// The A/B: candidate `g` against `champion`, `k` episodes.
pub fn ab(g: &Gen, champion: u32, k: u32, current: bool, pace: Option<f64>, since_last_end_s: Option<f64>) -> Progress {
    let k = (g.ab_champion.len() as u32).min(k.max(1)).max(1);
    let done = (g.ab_self.len() as u32).min(k);
    let n = if current { (done + 1).min(k) } else { done };
    // Paired: the champion's results on the same attempts as the candidate's so far (all of them before the first).
    let paired = if done == 0 { &g.ab_champion[..] } else { &g.ab_champion[..(done as usize).min(g.ab_champion.len())] };
    let mut p = Progress::new("ab", format!("Testing gen {}: episode {n} of {k}", g.n));
    p.done = Some(done as f64);
    p.total = Some(k as f64);
    p.frac = Some(done as f64 / k as f64);
    p.eta_s = eta(k - done, pace, since_last_end_s);
    p.champion_m = mean(paired);
    p.candidate_m = mean(&g.ab_self);
    p.r#gen = Some(g.n);
    p.champion = Some(champion);
    p
}

/// The loop's state (mlnight View.state) and what it knows → the bar, or None (off, waiting, stopping).
pub struct Inputs<'a> {
    pub state: &'a str,
    pub doing: &'a str,
    pub gens: Option<&'a GenView>,
    pub learn_every: u32,
    /// nightlearn.py's progress.json, while it runs.
    pub learn_file: Option<String>,
    pub night_ms: Option<u64>,
    pub eps: &'a [Episode],
    pub now_ms: u64,
}

pub fn build(i: &Inputs) -> Option<Progress> {
    let pace = pace_s(i.eps, i.night_ms);
    let since_end = i.eps.iter().filter(|e| Some(e.night_ms) == i.night_ms).map(|e| e.ended_ms).max().map(|t| i.now_ms.saturating_sub(t) as f64 / 1000.0);
    let current = matches!(i.state, "driving" | "starting" | "recovering");
    let g = i.gens;
    let champion = g.map_or(0, |g| g.champion);
    match i.state {
        "learning" => {
            let n = g.and_then(|g| g.training);
            match (n, i.learn_file.as_deref()) {
                (Some(n), Some(f)) => learning(f, i.now_ms as f64 / 1000.0, n, champion).or_else(|| Some(learning_starting(i.doing, Some(n), champion))),
                _ => Some(learning_starting(i.doing, n, champion)),
            }
        }
        _ if !current => None,
        _ => {
            let g = g?;
            if let Some((n, _, k)) = g.trial {
                let cand = g.gens.iter().find(|x| x.n == n)?;
                return Some(ab(cand, champion, k, current, pace, since_end));
            }
            let left = g.learn_in?;
            if i.learn_every == 0 {
                return None;
            }
            Some(collecting(i.learn_every.saturating_sub(left), i.learn_every, current, pace, since_end))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mlgen::{Status, Variation};

    fn r(d: f64) -> Result1 {
        Result1 { var: Variation { seed: 1, temp: 1.0, handover_kmh: None }, distance_m: d, lap_ms: None }
    }

    fn file(frac: f64, eta: f64, at: f64) -> String {
        format!(r#"{{"v":1,"stage":"train","label":"Training","stages":["prepare","eval_before","train","eval_after"],"frac":{frac},"eta_s":{eta},"done":120,"total":300,"unit":"updates","at_s":{at}}}"#)
    }

    #[test]
    fn learning_moves_the_clock_on_between_writes() {
        // At the write: 600 s spent, 400 s left (60 %); 100 s later: 70 %, 300 s left.
        let p = learning(&file(0.6, 400.0, 1000.0), 1100.0, 4, 3).unwrap();
        assert_eq!(p.phase, "learning");
        assert!((p.frac.unwrap() - 0.7).abs() < 1e-9);
        assert_eq!(p.eta_s, Some(300.0));
        assert_eq!(p.text, "Learning gen 4 from gen 3: Training · update 120 of 300");
        assert_eq!(p.stage.as_deref(), Some("train"));
        assert_eq!(p.stages.len(), 4);
        // Past its estimate: full, nothing left, never above 1.
        let p = learning(&file(0.6, 400.0, 1000.0), 1500.0, 4, 3).unwrap();
        assert_eq!((p.frac, p.eta_s), (Some(1.0), Some(0.0)));
        // A file far older than the job could be: as written.
        let p = learning(&file(0.6, 400.0, 1000.0), 1000.0 + STALE_S + 1.0, 4, 3).unwrap();
        assert_eq!((p.frac, p.eta_s), (Some(0.6), Some(400.0)));
        // A clock behind the file's: not moved back.
        let p = learning(&file(0.6, 400.0, 1000.0), 990.0, 4, 3).unwrap();
        assert_eq!(p.eta_s, Some(400.0));
    }

    #[test]
    fn learning_waiting_for_the_gpu_has_no_number() {
        let p = learning(r#"{"stage":"wait","label":"Waiting for a free GPU","frac":null,"eta_s":null,"at_s":5}"#, 100.0, 2, 1).unwrap();
        assert_eq!((p.frac, p.eta_s), (None, None));
        assert_eq!(p.text, "Learning gen 2 from gen 1: Waiting for a free GPU");
        assert!(learning("not json", 1.0, 1, 0).is_none());
    }

    fn ep(night: u64, start_s: u64, len_s: u64) -> Episode {
        Episode {
            id: start_s as i64, night_ms: night, model: String::new(), combo: String::new(), started_ms: start_s * 1000, ended_ms: (start_s + len_s) * 1000,
            end: crate::mlnight::End::OffTrack, end_label: "off track", reason: String::new(), engaged: true, distance_m: Some(100.0), lap_ms: None, lap_valid: None,
            r#gen: Some(0), seed: None, temp: None, handover_kmh: None, trial: false, laps: None, lap_id: None, log_path: None, reset: None, reset_ms: None,
        }
    }

    #[test]
    fn pace_is_tonights_start_to_start() {
        let eps = vec![ep(1, 0, 10), ep(7, 100, 10), ep(7, 160, 10), ep(7, 220, 10)];
        assert_eq!(pace_s(&eps, Some(7)), Some(60.0));
        assert_eq!(pace_s(&eps, Some(1)), None);
        assert_eq!(pace_s(&eps, None), None);
    }

    #[test]
    fn collecting_counts_the_episode_on() {
        let p = collecting(3, 10, true, Some(60.0), Some(20.0));
        assert_eq!(p.text, "Collecting: episode 4 of 10");
        assert_eq!((p.done, p.total, p.frac), (Some(3.0), Some(10.0), Some(0.3)));
        assert_eq!(p.eta_s, Some(7.0 * 60.0 - 20.0));
        assert_eq!(collecting(10, 10, true, None, None).text, "Collecting: episode 10 of 10");
        assert_eq!(collecting(3, 10, true, None, None).eta_s, None);
    }

    fn trial_gen() -> Gen {
        Gen {
            n: 4, model: String::new(), dir: String::new(), parent: Some(3), created_ms: 0, status: Status::Trial, why: String::new(),
            ab_champion: vec![r(100.0), r(300.0), r(200.0), r(400.0), r(500.0)], ab_self: vec![r(250.0), r(450.0)],
        }
    }

    #[test]
    fn ab_compares_the_paired_attempts() {
        let p = ab(&trial_gen(), 3, 5, true, Some(50.0), Some(0.0));
        assert_eq!(p.text, "Testing gen 4: episode 3 of 5");
        assert_eq!((p.champion_m, p.candidate_m), (Some(200.0), Some(350.0)));
        assert_eq!((p.frac, p.eta_s), (Some(0.4), Some(150.0)));
        let mut g = trial_gen();
        g.ab_self.clear();
        let p = ab(&g, 3, 5, false, None, None);
        assert_eq!((p.champion_m, p.candidate_m, p.text.as_str()), (Some(300.0), None, "Testing gen 4: episode 0 of 5"));
    }

    fn view(trial: Option<(u32, u32, u32)>, training: Option<u32>, learn_in: Option<u32>) -> GenView {
        GenView { champion: 3, champion_model: String::new(), trial, training, learn_in, cannot_learn: None, last: None, gens: vec![trial_gen()] }
    }

    #[test]
    fn build_picks_the_phase() {
        let g = view(None, None, Some(6));
        let mut i = Inputs { state: "driving", doing: "", gens: Some(&g), learn_every: 10, learn_file: None, night_ms: None, eps: &[], now_ms: 0 };
        assert_eq!(build(&i).unwrap().text, "Collecting: episode 5 of 10");
        i.state = "waiting";
        assert!(build(&i).is_none());
        let g = view(Some((4, 2, 5)), None, None);
        i.gens = Some(&g);
        i.state = "recovering";
        assert_eq!(build(&i).unwrap().phase, "ab");
        let g = view(None, Some(5), None);
        i.gens = Some(&g);
        i.state = "learning";
        i.doing = "Waiting for AC to close before learning";
        let p = build(&i).unwrap();
        assert_eq!((p.phase, p.text.as_str(), p.frac), ("learning", "Waiting for AC to close before learning", None));
        i.learn_file = Some(file(0.5, 100.0, 0.0));
        assert_eq!(build(&i).unwrap().frac, Some(0.5));
        // Learning off: no bar while driving.
        let g = view(None, None, None);
        i.gens = Some(&g);
        i.state = "driving";
        assert!(build(&i).is_none());
    }
}
