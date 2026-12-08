//! Night training phase 2 (#357): generations of the night loop's policy.
//!
//! Phase 1 drove one deterministic policy from the same Hotlap start, so all
//! 51 episodes of 2026-12-06 went off the left edge at ~70 m and nothing
//! changed. Here:
//!
//! 1. **Every attempt varies** ([`Variation`]): a seed, an exploration
//!    temperature and a hand-over speed, drawn per episode by the server,
//!    passed to `drive live` (`--explore-seed/--explore-temp/--handover-kmh`,
//!    ml/laptrace_ml/explore.py) and stored with the episode. Only the night
//!    loop passes them; a drive started from the page never explores.
//! 2. **Learning between episodes** ([`Lineage`]): after `learn_every` driven
//!    episodes of the champion, with AC closed, the loop runs
//!    `python -m laptrace_ml.nightlearn cycle` (sysid on the night's drive
//!    logs → finetune_real from the champion → its acceptance rule) into a new
//!    generation dir `<models>/night/<combo>/gen-NNN/`. The base model's run is
//!    only read, never written.
//! 3. **A/B in the game** ([`decide`]): a candidate drives `ab_episodes`
//!    episodes with the same variations (seeds, temperature, hand-over) as the
//!    champion's last ones, paired. It is promoted only if it goes further on
//!    average; among equals (within [`SAME_M`] or [`SAME_FRAC`]), only if it
//!    is faster. Otherwise rejected; the champion drives on.
//!
//! Every generation stays in its own dir, so any one can drive again: the
//! page's "Drive gen N" (`POST /api/mlnight/champion`) makes a promoted
//! generation (or the base) the champion again.
//!
//! State: setting `mlnight_gens` (JSON, one [`Lineage`] per base model).

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const GENS_KEY: &str = "mlnight_gens";
/// Distances this close (m), or this close relative to the champion's, are "as far".
pub const SAME_M: f64 = 5.0;
pub const SAME_FRAC: f64 = 0.05;
/// Among equals, faster means at least this much faster per lap (ms).
pub const FASTER_MS: f64 = 50.0;
/// The champion's recent results kept for pairing.
const KEEP_RECENT: usize = 40;
/// Hand-over speeds the server draws: 40 + up to this × temperature (capped at 1).
pub const HANDOVER_MIN_KMH: f64 = 40.0;
pub const HANDOVER_SPAN_KMH: f64 = 15.0;

// ------------------------------------------------------------------ variations

/// How one episode differs from the others.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Variation {
    pub seed: u32,
    /// Action-noise temperature (0: none).
    pub temp: f64,
    /// Hand-over speed (km/h); None: the launch's own (40).
    pub handover_kmh: Option<f64>,
}

impl Variation {
    /// drive.py's flags for it (night loop only).
    pub fn args(&self) -> Vec<String> {
        let mut a = Vec::new();
        if self.temp > 0.0 {
            a.extend(["--explore-seed".to_string(), self.seed.to_string(), "--explore-temp".into(), format!("{:.3}", self.temp)]);
        }
        if let Some(k) = self.handover_kmh {
            a.extend(["--handover-kmh".to_string(), format!("{k:.1}")]);
        }
        a
    }
}

/// splitmix64: the loop's own small RNG (no dependency, reproducible in tests).
pub fn splitmix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// A new variation at temperature `temp` (0: the plain, deterministic drive).
pub fn draw(state: &mut u64, temp: f64) -> Variation {
    let seed = (splitmix(state) >> 32) as u32;
    if temp <= 0.0 {
        return Variation { seed, temp: 0.0, handover_kmh: None };
    }
    let u = (splitmix(state) >> 11) as f64 / (1u64 << 53) as f64;
    let kmh = HANDOVER_MIN_KMH + HANDOVER_SPAN_KMH * temp.min(1.0) * u;
    Variation { seed, temp, handover_kmh: Some((kmh * 10.0).round() / 10.0) }
}

// ------------------------------------------------------------------ generations

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// The model the night started from (its run is never written).
    Base,
    /// nightlearn.py is training it.
    Training,
    /// Trained and accepted in the corrected simulator: driving its A/B.
    Trial,
    /// Won its A/B: it was (or is) the champion.
    Promoted,
    /// Lost its A/B in the game.
    Rejected,
    /// The fine-tune's acceptance rule found nothing better (or too little data).
    NoCandidate,
    /// The job failed or was stopped.
    Failed,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Status::Base => "base",
            Status::Training => "training",
            Status::Trial => "on trial",
            Status::Promoted => "promoted",
            Status::Rejected => "lost in the game",
            Status::NoCandidate => "no candidate",
            Status::Failed => "failed",
        }
    }
}

/// One episode's outcome, for the A/B.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Result1 {
    pub var: Variation,
    pub distance_m: f64,
    pub lap_ms: Option<i32>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Gen {
    pub n: u32,
    /// Its `<combo>.rl.pt` (the candidate's, for one that never got one: the path it would have).
    pub model: String,
    /// The generation's run dir (finetune_real's layout); the base's own run for gen 0.
    pub dir: String,
    pub parent: Option<u32>,
    pub created_ms: u64,
    pub status: Status,
    /// The verdict, in a line.
    pub why: String,
    /// Its A/B: the champion's paired results and its own.
    #[serde(default)]
    pub ab_champion: Vec<Result1>,
    #[serde(default)]
    pub ab_self: Vec<Result1>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Lineage {
    /// The base model (the night settings' model, or the newest AC model then).
    pub base: String,
    pub combo: String,
    pub gens: Vec<Gen>,
    pub champion: u32,
    /// Driven episodes of the champion since the last learning cycle.
    #[serde(default)]
    pub since_learn: u32,
    /// The champion's recent results (newest last), for pairing the next A/B.
    #[serde(default)]
    pub recent: Vec<Result1>,
}

/// What the next episode drives.
#[derive(Clone, Debug, PartialEq)]
pub struct Drive {
    pub model: String,
    pub r#gen: u32,
    pub var: Variation,
    pub trial: bool,
}

/// Where generation `n` of the lineage started from `base` trains. Every
/// lineage of a combo numbers its gens from 1 in the same night dir, so a plain
/// `gen-NNN` that is already on disk belongs to another lineage: reusing it
/// made `nightlearn cycle` answer "already done" with that lineage's result,
/// and a fresh cycle over it overwrote the other lineage's model. Such a gen
/// goes to `<base run>-gen-NNN` instead.
pub fn gen_dir(night_dir: &Path, base: &str, n: u32) -> PathBuf {
    let plain = night_dir.join(format!("gen-{n:03}"));
    if !plain.exists() {
        return plain;
    }
    let tag = run_of(base).and_then(|d| d.file_name().map(|f| f.to_string_lossy().into_owned())).unwrap_or_else(|| "lineage".into());
    night_dir.join(format!("{tag}-gen-{n:03}"))
}

/// The run dir of a `<run>/work/rl/<combo>.rl.pt` model, or None for another layout.
pub fn run_of(model: &str) -> Option<PathBuf> {
    let p = Path::new(model);
    let rl = p.parent()?;
    let work = rl.parent()?;
    (rl.file_name()? == "rl" && work.file_name()? == "work").then(|| work.parent().map(Path::to_path_buf)).flatten()
}

/// Mean distance and mean lap (of the episodes with one).
fn means(r: &[Result1]) -> (f64, Option<f64>) {
    let d = if r.is_empty() { 0.0 } else { r.iter().map(|x| x.distance_m).sum::<f64>() / r.len() as f64 };
    let laps: Vec<f64> = r.iter().filter_map(|x| x.lap_ms).filter(|l| *l > 0).map(f64::from).collect();
    (d, (!laps.is_empty()).then(|| laps.iter().sum::<f64>() / laps.len() as f64))
}

fn m(x: f64) -> String {
    if x >= 1000.0 { format!("{:.2} km", x / 1000.0) } else { format!("{x:.0} m") }
}

/// The A/B verdict: (promote, why). Further on average wins; among equals, faster.
pub fn decide(champion: &[Result1], candidate: &[Result1]) -> (bool, String) {
    let (cd, cl) = means(champion);
    let (nd, nl) = means(candidate);
    let tol = SAME_M.max(SAME_FRAC * cd);
    let n = candidate.len();
    let head = format!("{} → {} on average over {n} episode{}", m(cd), m(nd), if n == 1 { "" } else { "s" });
    if nd > cd + tol {
        return (true, format!("went further: {head}"));
    }
    if nd < cd - tol {
        return (false, format!("did not go as far: {head}"));
    }
    match (cl, nl) {
        (Some(a), Some(b)) if b < a - FASTER_MS => (true, format!("as far and faster: {head}, laps {:.1} s → {:.1} s", a / 1000.0, b / 1000.0)),
        (Some(a), Some(b)) => (false, format!("as far, not faster: {head}, laps {:.1} s → {:.1} s", a / 1000.0, b / 1000.0)),
        _ => (false, format!("as far, no lap to compare: {head}")),
    }
}

impl Lineage {
    pub fn new(base: &str, combo: &str, now_ms: u64) -> Lineage {
        let dir = run_of(base).map(|d| d.display().to_string()).unwrap_or_default();
        Lineage {
            base: base.to_string(),
            combo: combo.to_string(),
            gens: vec![Gen { n: 0, model: base.to_string(), dir, parent: None, created_ms: now_ms, status: Status::Base, why: "the night's starting model".into(), ab_champion: vec![], ab_self: vec![] }],
            champion: 0,
            since_learn: 0,
            recent: Vec::new(),
        }
    }

    pub fn get_gen(&self, n: u32) -> Option<&Gen> {
        self.gens.iter().find(|g| g.n == n)
    }

    fn gen_mut(&mut self, n: u32) -> Option<&mut Gen> {
        self.gens.iter_mut().find(|g| g.n == n)
    }

    pub fn trial(&self) -> Option<&Gen> {
        self.gens.iter().rev().find(|g| g.status == Status::Trial)
    }

    pub fn training(&self) -> Option<&Gen> {
        self.gens.iter().rev().find(|g| g.status == Status::Training)
    }

    /// Why this lineage cannot learn, or None (the champion's run must have finetune_real's layout).
    pub fn cannot_learn(&self) -> Option<String> {
        let g = self.get_gen(self.champion)?;
        if g.dir.is_empty() {
            return Some(format!("learning needs a model inside a run's work/rl folder (with work/data beside it): {} is not", g.model));
        }
        None
    }

    /// Time for a learning cycle?
    pub fn learn_due(&self, every: u32) -> bool {
        every > 0 && self.since_learn >= every && self.trial().is_none() && self.training().is_none() && self.cannot_learn().is_none()
    }

    /// The next episode: the candidate on trial with the champion's paired
    /// variation, else the champion with `fresh`.
    pub fn next_drive(&self, k: u32, fresh: Variation) -> Drive {
        if let Some(t) = self.trial() {
            let i = t.ab_self.len();
            let var = t.ab_champion.get(i).map(|r| r.var.clone()).unwrap_or(fresh);
            return Drive { model: t.model.clone(), r#gen: t.n, var, trial: (i as u32) < k.max(1) };
        }
        let g = self.get_gen(self.champion).or(self.gens.first());
        Drive { model: g.map(|g| g.model.clone()).unwrap_or_else(|| self.base.clone()), r#gen: self.champion, var: fresh, trial: false }
    }

    /// A driven episode of generation `gen` ended. Returns the A/B verdict when it completes one.
    pub fn record(&mut self, r#gen: u32, r: Result1, k: u32) -> Option<(u32, bool, String)> {
        if let Some(t) = self.trial().map(|t| t.n).filter(|n| *n == r#gen) {
            let done = {
                let g = self.gen_mut(t)?;
                g.ab_self.push(r);
                g.ab_self.len() >= g.ab_champion.len().max(1).min(k.max(1) as usize)
            };
            if !done {
                return None;
            }
            let (ok, why) = {
                let g = self.get_gen(t)?;
                decide(&g.ab_champion, &g.ab_self)
            };
            let g = self.gen_mut(t)?;
            g.status = if ok { Status::Promoted } else { Status::Rejected };
            g.why = why.clone();
            if ok {
                self.champion = t;
                // The new champion's A/B episodes are its first results: the next learning counts from here.
                self.recent = self.get_gen(t).map(|g| g.ab_self.clone()).unwrap_or_default();
                self.since_learn = self.recent.len() as u32;
            }
            return Some((t, ok, why));
        }
        if r#gen == self.champion {
            self.recent.push(r);
            if self.recent.len() > KEEP_RECENT {
                self.recent.remove(0);
            }
            self.since_learn += 1;
        }
        None
    }

    /// Start a learning cycle: the new generation's number, dir and the parent's run.
    pub fn start_training(&mut self, night_dir: &Path, now_ms: u64) -> Option<(u32, PathBuf, PathBuf)> {
        let parent = self.get_gen(self.champion)?.clone();
        let n = self.gens.iter().map(|g| g.n).max().unwrap_or(0) + 1;
        let dir = gen_dir(night_dir, &self.base, n);
        let model = dir.join("work").join("rl").join(format!("{}.rl.pt", self.combo));
        self.gens.push(Gen {
            n,
            model: model.display().to_string(),
            dir: dir.display().to_string(),
            parent: Some(parent.n),
            created_ms: now_ms,
            status: Status::Training,
            why: "learning from the night's episodes".into(),
            ab_champion: vec![],
            ab_self: vec![],
        });
        self.since_learn = 0;
        Some((n, dir, PathBuf::from(parent.dir)))
    }

    /// The learning cycle of `n` ended: a candidate goes on trial against the
    /// champion's last `k` results (same variations); anything else is noted.
    pub fn finish_training(&mut self, n: u32, outcome: Outcome, k: u32) -> String {
        let pair: Vec<Result1> = {
            let r = &self.recent;
            r[r.len().saturating_sub(k.max(1) as usize)..].to_vec()
        };
        let Some(g) = self.gen_mut(n) else { return String::new() };
        let line = match outcome {
            Outcome::Candidate { model, why } if !pair.is_empty() => {
                g.status = Status::Trial;
                g.model = model;
                g.ab_champion = pair;
                g.why = format!("candidate ({why}): driving its A/B");
                format!("gen {n} is a candidate ({why}): it drives {} episodes against gen {}", g.ab_champion.len(), self.champion)
            }
            Outcome::Candidate { why, .. } => {
                g.status = Status::Failed;
                g.why = format!("candidate ({why}), but the champion has no driven episode to compare with");
                g.why.clone()
            }
            Outcome::None(why) => {
                g.status = Status::NoCandidate;
                g.why = why;
                format!("gen {n}: no candidate: {}", g.why)
            }
            Outcome::Failed(why) => {
                g.status = Status::Failed;
                g.why = why;
                format!("gen {n}: learning failed: {}", g.why)
            }
        };
        line
    }

    /// Roll back (or forward) to generation `n`: the base or a promoted one. Ends a trial.
    pub fn set_champion(&mut self, n: u32) -> Result<(), String> {
        let g = self.get_gen(n).ok_or_else(|| format!("no generation {n}"))?;
        if !matches!(g.status, Status::Base | Status::Promoted) {
            return Err(format!("gen {n} is {}: only the base or a promoted generation can drive", g.status.label()));
        }
        if !Path::new(&g.model).is_file() {
            return Err(format!("gen {n}'s model is gone: {}", g.model));
        }
        for t in self.gens.iter_mut().filter(|g| g.status == Status::Trial) {
            t.status = Status::Rejected;
            t.why = format!("trial ended: gen {n} chosen by hand");
        }
        self.champion = n;
        self.recent.clear();
        self.since_learn = 0;
        Ok(())
    }
}

/// How a learning cycle ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Candidate { model: String, why: String },
    None(String),
    Failed(String),
}

/// nightlearn.py's cycle.json, as the loop needs it.
#[derive(Clone, Debug, Deserialize, Default, PartialEq)]
pub struct Cycle {
    pub status: String,
    #[serde(default)]
    pub accepted: bool,
    #[serde(default)]
    pub why: String,
    #[serde(default)]
    pub model: Option<String>,
}

/// One learning cycle to run (nightlearn.py's arguments).
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub combo: String,
    pub parent_run: PathBuf,
    pub out: PathBuf,
    pub logs: PathBuf,
    pub gpu: String,
    pub minutes: u32,
}

impl Job {
    pub fn args(&self, live_db: &Path) -> Vec<String> {
        let p = |x: &Path| x.display().to_string();
        vec![
            "cycle".into(),
            "--parent-run".into(),
            p(&self.parent_run),
            "--out".into(),
            p(&self.out),
            "--logs".into(),
            p(&self.logs),
            "--combo".into(),
            self.combo.clone(),
            "--live-db".into(),
            p(live_db),
            "--gpu".into(),
            self.gpu.trim().to_string(),
            "--minutes".into(),
            self.minutes.to_string(),
            // PPO updates: about 20 per minute on the 3070 Ti (finetune_real: 400 in 20 min); the time limit stops it first.
            "--updates".into(),
            (self.minutes * 20).to_string(),
        ]
    }
}

/// A learning process that ended.
#[derive(Clone, Debug, PartialEq)]
pub struct LearnEnd {
    pub code: Option<i32>,
    pub cycle: Option<Cycle>,
    pub last_line: String,
}

/// The process's exit code and its cycle.json -> the outcome.
pub fn outcome(code: Option<i32>, cycle: Option<Cycle>, last_line: &str) -> Outcome {
    match (code, cycle) {
        (Some(0), Some(c)) if c.status == "trained" && c.accepted && c.model.is_some() => Outcome::Candidate { model: c.model.unwrap_or_default(), why: c.why },
        (Some(0), Some(c)) if c.status == "trained" => Outcome::None(format!("the fine-tune found nothing better in the corrected car: {}", c.why)),
        (Some(0), Some(c)) if c.status == "no_data" => Outcome::None(format!("too little data yet: {}", c.why)),
        (Some(0), Some(c)) => Outcome::Failed(c.why),
        (Some(3), _) => Outcome::Failed("stopped: a game started".into()),
        (Some(4), _) => Outcome::Failed(format!("the GPU stayed busy: {last_line}")),
        (_, _) => Outcome::Failed(if last_line.is_empty() { "the learning process ended without a result".into() } else { format!("ended: {last_line}") }),
    }
}

// ------------------------------------------------------------------ persistence

pub fn load_all(conn: &rusqlite::Connection) -> Vec<Lineage> {
    crate::store::setting(conn, GENS_KEY).and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default()
}

pub fn save_all(conn: &rusqlite::Connection, v: &[Lineage]) -> rusqlite::Result<()> {
    crate::store::set_setting(conn, GENS_KEY, &serde_json::to_string(v).unwrap_or_default())
}

/// Replace (or add) `l` in `all`, by base model.
pub fn upsert(all: &mut Vec<Lineage>, l: &Lineage) {
    match all.iter_mut().find(|x| x.base == l.base) {
        Some(x) => *x = l.clone(),
        None => all.push(l.clone()),
    }
}

/// `<models>/night/<combo>`: the generations and the drive logs they learn from.
pub fn night_dir(models: &Path, combo: &str) -> PathBuf {
    models.join("night").join(combo)
}

// ------------------------------------------------------------------ the page

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct GenView {
    pub champion: u32,
    pub champion_model: String,
    /// (gen, episodes driven, of k)
    pub trial: Option<(u32, u32, u32)>,
    pub training: Option<u32>,
    /// Driven episodes until the next learning cycle (None: learning off or impossible).
    pub learn_in: Option<u32>,
    pub cannot_learn: Option<String>,
    /// The newest verdict.
    pub last: Option<String>,
    pub gens: Vec<Gen>,
}

pub fn view(l: &Lineage, every: u32, k: u32) -> GenView {
    GenView {
        champion: l.champion,
        champion_model: l.get_gen(l.champion).map(|g| g.model.clone()).unwrap_or_default(),
        trial: l.trial().map(|t| (t.n, t.ab_self.len() as u32, (t.ab_champion.len() as u32).min(k.max(1)))),
        training: l.training().map(|g| g.n),
        learn_in: (every > 0 && l.cannot_learn().is_none() && l.trial().is_none()).then(|| every.saturating_sub(l.since_learn)),
        cannot_learn: l.cannot_learn(),
        last: l.gens.iter().filter(|g| g.n > 0 && g.status != Status::Training).max_by_key(|g| g.created_ms).map(|g| format!("gen {}: {} — {}", g.n, g.status.label(), g.why)),
        gens: l.gens.clone(),
    }
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;

    fn r(d: f64, seed: u32) -> Result1 {
        Result1 { var: Variation { seed, temp: 1.0, handover_kmh: Some(45.0) }, distance_m: d, lap_ms: None }
    }

    fn lineage() -> Lineage {
        Lineage::new("/m/2026-12-03-sim2real/work/rl/ac-x.rl.pt", "ac-x", 1)
    }

    #[test]
    fn a_gen_dir_taken_by_another_lineage_is_not_reused() {
        let tmp = std::env::temp_dir().join(format!("laptrace-gendir-{}", std::process::id()));
        let night = tmp.join("night").join("ac-x");
        std::fs::create_dir_all(night.join("gen-001")).unwrap();
        let base = night.join("kerb-001/work/rl/ac-x.rl.pt").display().to_string();
        assert_eq!(gen_dir(&night, &base, 1), night.join("kerb-001-gen-001"));
        assert_eq!(gen_dir(&night, &base, 2), night.join("gen-002"));
        let mut l = Lineage::new(&base, "ac-x", 0);
        let (_, dir, _) = l.start_training(&night, 1).unwrap();
        assert_eq!(dir, night.join("kerb-001-gen-001"));
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn variations_differ_and_repeat_from_a_seed() {
        let (mut a, mut b) = (7u64, 7u64);
        let v1 = draw(&mut a, 1.0);
        let v2 = draw(&mut a, 1.0);
        assert_ne!(v1, v2);
        assert_eq!(v1, draw(&mut b, 1.0));
        for _ in 0..200 {
            let v = draw(&mut a, 1.0);
            let k = v.handover_kmh.unwrap();
            assert!((40.0..=55.0).contains(&k), "{k}");
        }
        let plain = draw(&mut a, 0.0);
        assert_eq!((plain.temp, plain.handover_kmh), (0.0, None));
        assert!(plain.args().is_empty(), "temperature 0 drives the plain policy");
        assert_eq!(Variation { seed: 12, temp: 1.0, handover_kmh: Some(47.25) }.args(), ["--explore-seed", "12", "--explore-temp", "1.000", "--handover-kmh", "47.2"]);
    }

    #[test]
    fn run_dir_of_a_model() {
        assert_eq!(run_of("/m/2026-12-03-sim2real/work/rl/ac-x.rl.pt"), Some(PathBuf::from("/m/2026-12-03-sim2real")));
        assert_eq!(run_of("/m/2026-12-02-sim3/work/attempt2/ac-x.rl.pt"), None);
        assert!(Lineage::new("/m/x/ac-x.rl.pt", "ac-x", 0).cannot_learn().is_some());
        assert!(lineage().cannot_learn().is_none());
    }

    #[test]
    fn ab_further_wins_equal_needs_faster() {
        let champ = vec![r(70.0, 1), r(69.0, 2), r(71.0, 3)];
        let (ok, why) = decide(&champ, &[r(410.0, 1), r(300.0, 2), r(90.0, 3)]);
        assert!(ok, "{why}");
        assert!(why.starts_with("went further: 70 m → 267 m"), "{why}");
        assert!(!decide(&champ, &[r(50.0, 1), r(60.0, 2), r(40.0, 3)]).0);
        let (ok, why) = decide(&champ, &[r(72.0, 1), r(70.0, 2), r(73.0, 3)]);
        assert!(!ok && why.contains("no lap to compare"), "{why}");
        let lap = |d: f64, l: i32| Result1 { lap_ms: Some(l), ..r(d, 0) };
        assert!(decide(&[lap(3000.0, 100_000)], &[lap(3010.0, 99_000)]).0, "as far, a second faster");
        assert!(!decide(&[lap(3000.0, 100_000)], &[lap(3010.0, 99_980)]).0, "as far, 20 ms is not faster");
    }

    #[test]
    fn a_learning_cycle_then_a_paired_ab() {
        let mut l = lineage();
        let k = 3;
        for i in 0..10 {
            assert!(!l.learn_due(10));
            assert_eq!(l.record(0, r(70.0, i), k), None);
        }
        assert!(l.learn_due(10));
        let (n, dir, parent) = l.start_training(Path::new("/m/night/ac-x"), 5).unwrap();
        assert_eq!((n, dir.as_path(), parent.as_path()), (1, Path::new("/m/night/ac-x/gen-001"), Path::new("/m/2026-12-03-sim2real")));
        assert!(!l.learn_due(10), "one cycle at a time");
        let line = l.finish_training(1, Outcome::Candidate { model: "/m/night/ac-x/gen-001/work/rl/ac-x.rl.pt".into(), why: "faster".into() }, k);
        assert!(line.contains("drives 3 episodes against gen 0"), "{line}");
        // The candidate drives the champion's last three variations, in order.
        let fresh = Variation { seed: 99, temp: 1.0, handover_kmh: None };
        let d = l.next_drive(k, fresh.clone());
        assert_eq!((d.r#gen, d.var.seed, d.trial), (1, 7, true));
        assert!(l.record(1, r(300.0, 7), k).is_none());
        assert_eq!(l.next_drive(k, fresh.clone()).var.seed, 8);
        assert!(l.record(1, r(250.0, 8), k).is_none());
        let (g, ok, why) = l.record(1, r(90.0, 9), k).unwrap();
        assert!(g == 1 && ok, "{why}");
        assert_eq!(l.champion, 1);
        assert_eq!(l.get_gen(1).unwrap().status, Status::Promoted);
        let d = l.next_drive(k, fresh.clone());
        assert_eq!((d.r#gen, d.var.seed, d.trial), (1, 99, false));
        assert_eq!(d.model, "/m/night/ac-x/gen-001/work/rl/ac-x.rl.pt");
        // The next generation learns from gen 1 (its A/B episodes count).
        for i in 0..7 {
            l.record(1, r(200.0, 20 + i), k);
        }
        assert!(l.learn_due(10));
        let (n, _, parent) = l.start_training(Path::new("/m/night/ac-x"), 6).unwrap();
        assert_eq!((n, parent.as_path()), (2, Path::new("/m/night/ac-x/gen-001")));
        l.finish_training(2, Outcome::None("too little data".into()), k);
        assert_eq!(l.get_gen(2).unwrap().status, Status::NoCandidate);
        assert_eq!(l.champion, 1);
        let v = view(&l, 10, k);
        assert_eq!(v.learn_in, Some(10));
        assert!(v.last.unwrap().starts_with("gen 2: no candidate"));
    }

    #[test]
    fn a_losing_candidate_is_rejected_and_the_champion_drives_on() {
        let mut l = lineage();
        for i in 0..4 {
            l.record(0, r(70.0, i), 2);
        }
        l.start_training(Path::new("/n"), 1);
        l.finish_training(1, Outcome::Candidate { model: "/n/gen-001/work/rl/ac-x.rl.pt".into(), why: "x".into() }, 2);
        assert_eq!(view(&l, 10, 2).trial, Some((1, 0, 2)));
        l.record(1, r(60.0, 2), 2);
        let (_, ok, why) = l.record(1, r(65.0, 3), 2).unwrap();
        assert!(!ok && why.starts_with("did not go as far"), "{why}");
        assert_eq!((l.champion, l.get_gen(1).unwrap().status), (0, Status::Rejected));
        assert_eq!(l.next_drive(2, Variation { seed: 5, temp: 1.0, handover_kmh: None }).r#gen, 0);
        assert!(l.set_champion(1).is_err(), "a rejected generation does not drive");
    }

    #[test]
    fn learning_outcomes() {
        let c = |s: &str, acc: bool| Some(Cycle { status: s.into(), accepted: acc, why: "w".into(), model: acc.then(|| "/g/m.rl.pt".to_string()) });
        assert_eq!(outcome(Some(0), c("trained", true), ""), Outcome::Candidate { model: "/g/m.rl.pt".into(), why: "w".into() });
        assert!(matches!(outcome(Some(0), c("trained", false), ""), Outcome::None(w) if w.contains("nothing better")));
        assert!(matches!(outcome(Some(0), c("no_data", false), ""), Outcome::None(w) if w.contains("too little data")));
        assert_eq!(outcome(Some(3), None, ""), Outcome::Failed("stopped: a game started".into()));
        assert!(matches!(outcome(Some(4), None, "waiting: ollama holds 11.5 GB"), Outcome::Failed(w) if w.contains("ollama")));
        assert!(matches!(outcome(Some(1), None, "Traceback"), Outcome::Failed(w) if w.contains("Traceback")));
    }
}
