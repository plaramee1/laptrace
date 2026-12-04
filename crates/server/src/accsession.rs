//! ACC session types in the launcher (#143): Practice, Hotlap, Qualify, Race
//! (by time) and Race weekend (P/Q/R), with opponents, AI strength and AI
//! aggression.
//!
//! **Where ACC keeps them.** Not in seasonEntity.json: that file is what ACC
//! built for the last session it ran (one `events[0]` with its `race.sessions`).
//! The single-player menu's own state is `Config/menuSettings.json` (UTF-8,
//! CRLF, tabs), read from the file ACC wrote on the game PC on 2026-12-04:
//! - `singlePlayerSeason`: the season the menu is on ("BP_2019");
//! - `seasonGameMode.<season>`: the mode picked in it ("Practice"); the names
//!   are the binary's `EGuiGameModes::` values (Practice, Hotlap, Hotstint,
//!   QuickRace, CustomRace, HotlapSuperpole, SprintRace, Endurance…);
//! - `seasonRaceEventData.<season>.raceEventData.<mode>`: that mode's settings —
//!   `trackName`, `opponentCount`, `skillMultiplier`, `aggroMultiplier`,
//!   `practiceLength` / `qualifyLength` / `raceLength` (seconds), and more;
//! - `globalOpponentCount` / `globalOpponentSkill` / `globalOpponentAggro` and
//!   `globalSeasonTrackName.<season>`, which carry the last values across modes.
//!
//! Practice and Hotlap are ACC's own modes. Qualify, Race and Race weekend are
//! all ACC's Custom Race with the session lengths set: a length of 0 is a
//! session that does not run.
//!
//! Like acclaunch.rs, the writer only changes values already in the file, in
//! place; every other byte stays.

use crate::acclaunch::{parse, Node};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const MENU: &str = "Config/menuSettings.json";
/// Where laptrace remembers the last session picked (next to the database).
const LAST: &str = "acc-session.json";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Practice,
    Hotlap,
    Qualify,
    Race,
    Weekend,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Practice => "Practice",
            Kind::Hotlap => "Hotlap",
            Kind::Qualify => "Qualify",
            Kind::Race => "Race",
            Kind::Weekend => "Race weekend",
        }
    }

    /// ACC's menu mode (`EGuiGameModes`) the session type runs in.
    pub fn mode(self) -> &'static str {
        match self {
            Kind::Practice => "Practice",
            Kind::Hotlap => "Hotlap",
            Kind::Qualify | Kind::Race | Kind::Weekend => "CustomRace",
        }
    }

    /// Hotlap is alone on track.
    pub fn has_ai(self) -> bool {
        self != Kind::Hotlap
    }
}

/// A session as the launcher sends it. Lengths in minutes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub kind: Kind,
    pub practice_min: u32,
    pub qualify_min: u32,
    pub race_min: u32,
    pub opponents: u32,
    /// AI strength, ACC's `skillMultiplier`.
    pub skill: u32,
    /// AI aggression, ACC's `aggroMultiplier`.
    pub aggro: u32,
}

impl Default for Session {
    fn default() -> Self {
        Session { kind: Kind::Practice, practice_min: 20, qualify_min: 10, race_min: 20, opponents: 20, skill: 90, aggro: 50 }
    }
}

/// ACC's menu limits: AI strength 80–100 (ACC's slider), aggression 0–100,
/// a session up to 24 h, and a grid up to the track's pit boxes.
pub const MIN_SKILL: u32 = 80;
pub const MAX_MIN: u32 = 24 * 60;
pub const MAX_OPPONENTS: u32 = 49;

impl Session {
    /// In range: lengths 1 min–24 h, opponents up to the track's pits − 1.
    pub fn clamped(&self, pits: Option<u32>) -> Session {
        let len = |m: u32| m.clamp(1, MAX_MIN);
        let max_opp = pits.map_or(MAX_OPPONENTS, |p| p.saturating_sub(1).min(MAX_OPPONENTS));
        Session {
            kind: self.kind,
            practice_min: len(self.practice_min),
            qualify_min: len(self.qualify_min),
            race_min: len(self.race_min),
            opponents: self.opponents.min(max_opp),
            skill: self.skill.clamp(MIN_SKILL, 100),
            aggro: self.aggro.min(100),
        }
    }

    /// The length keys the session type sets, in seconds. 0 = not run.
    pub fn lengths(&self) -> Vec<(&'static str, u32)> {
        let (p, q, r) = (self.practice_min * 60, self.qualify_min * 60, self.race_min * 60);
        match self.kind {
            Kind::Practice => vec![("practiceLength", p)],
            Kind::Hotlap => vec![],
            Kind::Qualify => vec![("practiceLength", 0), ("qualifyLength", q), ("raceLength", 0)],
            Kind::Race => vec![("practiceLength", 0), ("qualifyLength", 0), ("raceLength", r)],
            Kind::Weekend => vec![("practiceLength", p), ("qualifyLength", q), ("raceLength", r)],
        }
    }
}

fn s(n: &Node) -> Option<&str> {
    match n {
        Node::Str(v, _) => Some(v),
        _ => None,
    }
}

fn num(n: &Node) -> Option<f64> {
    match n {
        Node::Num(v, _) => Some(*v),
        _ => None,
    }
}

/// What the menu holds now.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct MenuNow {
    pub season: Option<String>,
    /// ACC's mode name ("Practice", "CustomRace", …).
    pub mode: Option<String>,
    /// The session it amounts to, when the mode is one laptrace picks.
    pub session: Option<Session>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// (season, mode node, the mode's settings block)
fn locate(root: &Node) -> Result<(String, &Node, &Node), String> {
    let season = root.get("singlePlayerSeason").and_then(s).ok_or("menuSettings.json has no singlePlayerSeason")?.to_string();
    let mode = root.get("seasonGameMode").and_then(|m| m.get(&season)).filter(|n| s(n).is_some()).ok_or(format!("menuSettings.json has no game mode for {season}"))?;
    let events = root.get("seasonRaceEventData").and_then(|m| m.get(&season)).and_then(|m| m.get("raceEventData")).ok_or(format!("menuSettings.json has no event data for {season}"))?;
    Ok((season, mode, events))
}

pub fn menu_now(text: &str) -> MenuNow {
    let Some(root) = parse(text) else { return MenuNow { note: Some("menuSettings.json is not JSON laptrace can read".into()), ..MenuNow::default() } };
    let (season, mode_n, events) = match locate(&root) {
        Ok(v) => v,
        Err(e) => return MenuNow { note: Some(e), ..MenuNow::default() },
    };
    let mode = s(mode_n).unwrap_or_default().to_string();
    let block = events.get(&mode);
    let get = |k: &str| block.and_then(|b| b.get(k)).and_then(num).map(|v| v.max(0.0) as u32);
    let (p, q, r) = (get("practiceLength").unwrap_or(0), get("qualifyLength").unwrap_or(0), get("raceLength").unwrap_or(0));
    let kind = match mode.as_str() {
        "Practice" => Some(Kind::Practice),
        "Hotlap" => Some(Kind::Hotlap),
        "QuickRace" => Some(Kind::Race),
        "CustomRace" => Some(match (p, q, r) {
            (0, _, 0) => Kind::Qualify,
            (0, 0, _) => Kind::Race,
            _ => Kind::Weekend,
        }),
        _ => None,
    };
    let d = Session::default();
    let mins = |sec: u32, dflt: u32| if sec == 0 { dflt } else { sec.div_ceil(60) };
    let session = kind.filter(|_| block.is_some()).map(|kind| Session {
        kind,
        practice_min: mins(p, d.practice_min),
        qualify_min: mins(q, d.qualify_min),
        race_min: mins(r, d.race_min),
        opponents: get("opponentCount").unwrap_or(d.opponents),
        skill: get("skillMultiplier").unwrap_or(d.skill),
        aggro: get("aggroMultiplier").unwrap_or(d.aggro),
    });
    MenuNow { season: Some(season), mode: Some(mode), session, note: None }
}

/// The menu set to the session (and track, if given). Only values already in
/// the file change. Returns the new text and what changed.
pub fn edit_menu(text: &str, se: &Session, track: Option<&str>) -> Result<(String, Vec<String>), String> {
    let root = parse(text).ok_or("menuSettings.json is not JSON laptrace can read; nothing was written")?;
    let (season, mode_n, events) = locate(&root)?;
    let mode = se.kind.mode();
    let block = events.get(mode).ok_or(format!("ACC's {season} season has no {mode} mode; pick the session in ACC"))?;
    let mut cuts: Vec<((usize, usize), String)> = Vec::new();
    let mut changed = Vec::new();

    let old_mode = s(mode_n).unwrap_or_default();
    let before = menu_now(text).session.map(|x| x.kind);
    if old_mode != mode {
        cuts.push((mode_n.span(), serde_json::to_string(mode).unwrap()));
    }
    if before != Some(se.kind) {
        changed.push(format!("Session: {} → {}", before.map_or(old_mode, |k| k.label()), se.kind.label()));
    }

    let mut set_num = |n: &Node, v: u32, what: &str, unit: &str, cuts: &mut Vec<((usize, usize), String)>| {
        let old = num(n).unwrap_or_default();
        if old != f64::from(v) {
            cuts.push((n.span(), v.to_string()));
            let show = |x: f64| if unit == "min" { format!("{}", (x / 60.0).round()) } else { format!("{x}") };
            let u = if unit.is_empty() { String::new() } else { format!(" {unit}") };
            changed.push(format!("{what}: {} → {}{u}", show(old), show(f64::from(v))));
        }
    };
    let need = |k: &str| block.get(k).filter(|n| num(n).is_some()).ok_or(format!("menuSettings.json has no {k} for {mode}; nothing was written"));

    for (k, v) in se.lengths() {
        let what = match k {
            "practiceLength" => "Practice",
            "qualifyLength" => "Qualify",
            _ => "Race",
        };
        set_num(need(k)?, v, what, "min", &mut cuts);
    }
    if se.kind.has_ai() {
        set_num(need("opponentCount")?, se.opponents, "Opponents", "", &mut cuts);
        set_num(need("skillMultiplier")?, se.skill, "AI strength", "", &mut cuts);
        set_num(need("aggroMultiplier")?, se.aggro, "AI aggression", "", &mut cuts);
        // the menu's "last used" values, where it has them; not listed again
        for (k, v) in [("globalOpponentCount", se.opponents), ("globalOpponentSkill", se.skill), ("globalOpponentAggro", se.aggro)] {
            if let Some(n) = root.get(k).filter(|n| num(n).is_some_and(|o| o != f64::from(v))) {
                cuts.push((n.span(), v.to_string()));
            }
        }
    }
    if let Some(t) = track {
        let n = block.get("trackName").filter(|n| s(n).is_some()).ok_or(format!("menuSettings.json has no trackName for {mode}"))?;
        if s(n) != Some(t) {
            cuts.push((n.span(), serde_json::to_string(t).unwrap()));
            changed.push(format!("Track in the {} menu: {} → {t}", se.kind.label(), s(n).unwrap_or_default()));
        }
        if let Some(n) = root.get("globalSeasonTrackName").and_then(|g| g.get(&season)).filter(|n| s(n).is_some_and(|o| o != t)) {
            cuts.push((n.span(), serde_json::to_string(t).unwrap()));
        }
    }
    cuts.sort_by_key(|(sp, _)| std::cmp::Reverse(sp.0));
    let mut out = text.to_string();
    for ((a, b), v) in cuts {
        out.replace_range(a..b, &v);
    }
    Ok((out, changed))
}

// ------------------------------------------------------------------ last pick

pub fn last_path(db: &Path) -> PathBuf {
    db.parent().map(Path::to_path_buf).unwrap_or_default().join(LAST)
}

pub fn load_last(db: &Path) -> Option<Session> {
    serde_json::from_slice(&std::fs::read(last_path(db)).ok()?).ok()
}

pub fn save_last(db: &Path, s: &Session) {
    let _ = std::fs::write(last_path(db), serde_json::to_vec_pretty(s).unwrap_or_default());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The menuSettings.json ACC wrote on the game PC (2026-12-04): BP_2019, Practice.
    const MENU_JSON: &[u8] = include_bytes!("../testdata/acc/menuSettings.json");

    fn menu() -> String {
        let (t, e) = crate::acclaunch::decode(MENU_JSON).unwrap();
        assert_eq!(e, crate::acclaunch::Enc::Utf8);
        t
    }

    fn sess(kind: Kind) -> Session {
        Session { kind, practice_min: 15, qualify_min: 12, race_min: 25, opponents: 19, skill: 95, aggro: 40 }
    }

    /// Every value the edit touched, as (path, value) pairs read with serde.
    fn block(t: &str, mode: &str) -> serde_json::Value {
        let v: serde_json::Value = serde_json::from_str(t).unwrap();
        v["seasonRaceEventData"]["BP_2019"]["raceEventData"][mode].clone()
    }

    /// The text with every JSON value at `paths` blanked: what must be equal
    /// between the original and the edit (all bytes outside the edited values).
    fn without(t: &str, edited: &[(&str, &str)]) -> String {
        let root = parse(t).unwrap();
        let (season, mode_n, events) = locate(&root).unwrap();
        let mut spans = vec![mode_n.span()];
        for (m, k) in edited {
            let n = if *m == "" { root.get(k) } else if *m == "season" { root.get(k).and_then(|g| g.get(&season)) } else { events.get(m).and_then(|b| b.get(k)) };
            spans.push(n.unwrap().span());
        }
        spans.sort_by_key(|s| std::cmp::Reverse(s.0));
        let mut out = t.to_string();
        for (a, b) in spans {
            out.replace_range(a..b, "#");
        }
        out
    }

    #[test]
    fn reads_the_real_menu() {
        let m = menu_now(&menu());
        assert_eq!(m.season.as_deref(), Some("BP_2019"));
        assert_eq!(m.mode.as_deref(), Some("Practice"));
        let s = m.session.unwrap();
        assert_eq!((s.kind, s.practice_min, s.opponents, s.skill, s.aggro), (Kind::Practice, 10, 31, 90, 90));
    }

    #[test]
    fn same_session_changes_nothing() {
        let t = menu();
        let s = menu_now(&t).session.unwrap();
        let (new, changed) = edit_menu(&t, &s, Some("zolder")).unwrap();
        assert!(changed.is_empty(), "{changed:?}");
        assert_eq!(new, t);
    }

    #[test]
    fn each_session_type_sets_its_mode_and_lengths() {
        let t = menu();
        let cases: [(Kind, &str, [Option<u64>; 3]); 5] = [
            (Kind::Practice, "Practice", [Some(900), None, None]),
            (Kind::Hotlap, "Hotlap", [None, None, None]),
            (Kind::Qualify, "CustomRace", [Some(0), Some(720), Some(0)]),
            (Kind::Race, "CustomRace", [Some(0), Some(0), Some(1500)]),
            (Kind::Weekend, "CustomRace", [Some(900), Some(720), Some(1500)]),
        ];
        for (kind, mode, lens) in cases {
            let se = sess(kind);
            let (new, changed) = edit_menu(&t, &se, Some("spa")).unwrap();
            assert!(!changed.is_empty());
            let v: serde_json::Value = serde_json::from_str(&new).unwrap();
            assert_eq!(v["seasonGameMode"]["BP_2019"], mode);
            // the other seasons keep their mode
            assert_eq!(v["seasonGameMode"]["BP_2024"], "Practice");
            let b = block(&new, mode);
            let old = block(&t, mode);
            for (k, want) in ["practiceLength", "qualifyLength", "raceLength"].iter().zip(lens) {
                assert_eq!(b[k].as_u64(), want.or(old[k].as_u64()), "{kind:?} {k}");
            }
            assert_eq!(b["trackName"], "spa");
            if kind.has_ai() {
                assert_eq!((b["opponentCount"].as_u64(), b["skillMultiplier"].as_u64(), b["aggroMultiplier"].as_u64()), (Some(19), Some(95), Some(40)));
                assert_eq!((v["globalOpponentCount"].as_u64(), v["globalOpponentSkill"].as_u64(), v["globalOpponentAggro"].as_u64()), (Some(19), Some(95), Some(40)));
            } else {
                assert_eq!(b["opponentCount"], old["opponentCount"]);
                assert_eq!(v["globalOpponentCount"].as_u64(), Some(31));
            }
            assert_eq!(v["globalSeasonTrackName"]["BP_2019"], "spa");
            // every other mode's block is untouched
            for m in ["Practice", "Hotlap", "CustomRace", "QuickRace"] {
                if m != mode {
                    assert_eq!(block(&new, m), block(&t, m));
                }
            }
            // and it reads back as the same session
            assert_eq!(menu_now(&new).session.unwrap().kind, kind);
            // byte for byte outside the edited values
            let mut edited: Vec<(&str, &str)> = vec![(mode, "trackName"), ("season", "globalSeasonTrackName")];
            edited.extend(se.lengths().iter().map(|(k, _)| (mode, *k)));
            if kind.has_ai() {
                edited.extend([(mode, "opponentCount"), (mode, "skillMultiplier"), (mode, "aggroMultiplier"), ("", "globalOpponentCount"), ("", "globalOpponentSkill"), ("", "globalOpponentAggro")]);
            }
            assert_eq!(without(&new, &edited), without(&t, &edited), "{kind:?}");
            assert_eq!(new.matches("\r\n").count(), t.matches("\r\n").count());
        }
    }

    #[test]
    fn changes_are_listed_in_plain_words() {
        let (_, changed) = edit_menu(&menu(), &sess(Kind::Weekend), Some("spa")).unwrap();
        assert_eq!(
            changed,
            [
                "Session: Practice → Race weekend",
                "Practice: 5 → 15 min",
                "Qualify: 5 → 12 min",
                "Race: 5 → 25 min",
                "Opponents: 16 → 19",
                "AI strength: 100 → 95",
                "AI aggression: 100 → 40",
                "Track in the Race weekend menu: nurburgring → spa",
            ]
        );
    }

    #[test]
    fn custom_race_reads_back_as_its_session_type() {
        let t = menu();
        for k in [Kind::Qualify, Kind::Race, Kind::Weekend] {
            let (new, _) = edit_menu(&t, &sess(k), None).unwrap();
            let s = menu_now(&new).session.unwrap();
            assert_eq!(s.kind, k);
            // switching between them reports the type, not "CustomRace"
            let other = if k == Kind::Race { Kind::Qualify } else { Kind::Race };
            let (_, c) = edit_menu(&new, &sess(other), None).unwrap();
            assert_eq!(c[0], format!("Session: {} → {}", k.label(), other.label()));
        }
    }

    #[test]
    fn missing_keys_are_refused_not_added() {
        let no_season = "{\"seasonGameMode\": {}}";
        assert!(edit_menu(no_season, &sess(Kind::Race), None).unwrap_err().contains("singlePlayerSeason"));
        let no_custom = "{\"singlePlayerSeason\": \"X\", \"seasonGameMode\": {\"X\": \"Practice\"}, \"seasonRaceEventData\": {\"X\": {\"raceEventData\": {\"Practice\": {\"practiceLength\": 60}}}}}";
        assert!(edit_menu(no_custom, &sess(Kind::Race), None).unwrap_err().contains("no CustomRace"));
        // practice without the AI keys: refused, nothing half-written
        assert!(edit_menu(no_custom, &sess(Kind::Practice), None).unwrap_err().contains("opponentCount"));
        assert!(edit_menu("nope", &sess(Kind::Race), None).is_err());
        assert!(menu_now("nope").note.is_some());
    }

    #[test]
    fn clamps_to_acc_limits() {
        let s = Session { kind: Kind::Race, practice_min: 0, qualify_min: 5000, race_min: 30, opponents: 60, skill: 10, aggro: 300 }.clamped(Some(25));
        assert_eq!((s.practice_min, s.qualify_min, s.opponents, s.skill, s.aggro), (1, MAX_MIN, 24, MIN_SKILL, 100));
        assert_eq!(Session { opponents: 60, ..Session::default() }.clamped(None).opponents, MAX_OPPONENTS);
    }

    #[test]
    fn last_session_round_trips() {
        let dir = std::env::temp_dir().join(format!("laptrace-accsession-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("laptrace.db");
        assert_eq!(load_last(&db), None);
        save_last(&db, &sess(Kind::Weekend));
        assert_eq!(load_last(&db), Some(sess(Kind::Weekend)));
        // older or partial files fill in the defaults
        std::fs::write(last_path(&db), "{\"kind\": \"hotlap\"}").unwrap();
        assert_eq!(load_last(&db), Some(Session { kind: Kind::Hotlap, ..Session::default() }));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
