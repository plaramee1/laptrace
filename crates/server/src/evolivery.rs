//! AC EVO liveries (#145): which garage GUID is which livery.
//!
//! EVO's garage save holds one car GUID (`selected_car_pguid`), and that GUID is
//! not per car but per car + mechanical preset + visual preset: 254 in
//! `guid_map.carhashguid` for 71 cars. The GUIDs are random per profile, but the
//! map's keys are not: in build 25170311 a key is the 64-bit FNV-1a of
//!
//! ```text
//! <actor path> <mechanical preset path> <visual preset path> "1"
//! ```
//!
//! joined with nothing between, spelled as in the car's `.carfinalstate` in the
//! content package (docs/evo-launcher.md "Liveries"). So choosing a livery is
//! choosing a GUID, and `evolaunch::edit_garage` already writes one.
//!
//! The rule is trusted only while it holds on this profile's own files: some key
//! must match, and no GUID in EVO's logs may belong to another car. Otherwise the
//! liveries are display only.

use crate::evocontent::{Content, Package};
use crate::evoimages;
use crate::evolaunch::{self, pb, Car};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub const FILE: &str = "liveries.json";
type Guid = (u64, u64);

/// One `.carfinalstate`: a car in one mechanical and one visual preset.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub car: String,
    pub actor: String,
    pub mech: String,
    pub visual: String,
    /// The presets' own names ("ABS TC", "296 GT3 Plain").
    #[serde(default)]
    pub mech_name: String,
    #[serde(default)]
    pub visual_name: String,
    /// Race number on the car; 0: none.
    #[serde(default)]
    pub number: u64,
}

/// `content\…\preset_m4gt3_mech_1.mechanicalcarpreset` -> `preset_m4gt3_mech_1`.
fn stem(path: &str) -> String {
    let f = path.rsplit('\\').next().unwrap_or_default();
    f.rsplit_once('.').map_or(f, |x| x.0).to_lowercase()
}

impl Row {
    /// The key EVO files this livery's GUID under.
    pub fn key(&self) -> u64 {
        [self.actor.as_str(), &self.mech, &self.visual, "1"]
            .iter()
            .flat_map(|s| s.bytes())
            .fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
    }

    /// The thumbnail's name in the package, without `.texture`.
    fn thumb(&self) -> String {
        format!("{}-{}-{}", self.car, stem(&self.mech), stem(&self.visual))
    }
}

/// Actor, mechanical preset and visual preset of a `CarFinalStateData`.
pub fn final_state(b: &[u8]) -> Option<(String, String, String)> {
    let f = pb::parse(b)?;
    let body = pb::parse(pb::bytes(&f, 10)?)?;
    Some((pb::string(&f, 2)?, pb::string(&body, 1)?, pb::string(&body, 2)?))
}

/// Every livery in the package, by car, then as the thumbnails are ordered.
pub fn read(pkg: &Package) -> Vec<Row> {
    let note = |path: &str| pkg.read(path).and_then(|b| pb::parse(&b)).unwrap_or_default();
    let mut out = Vec::new();
    for e in pkg.entries() {
        let l = e.path.to_lowercase();
        let Some(car) = l.strip_prefix("content\\cars\\").and_then(|r| r.split('\\').next()) else { continue };
        if !l.ends_with(".carfinalstate") {
            continue;
        }
        let Some((actor, mech, visual)) = pkg.read(&e.path).as_deref().and_then(final_state) else { continue };
        let (m, v) = (note(&mech), note(&visual));
        let name = |f: &[pb::Field]| pb::string(f, 3).unwrap_or_default().trim().to_string();
        out.push(Row { car: car.into(), mech_name: name(&m), visual_name: name(&v), number: pb::uint(&v, 13).unwrap_or(0), actor, mech, visual });
    }
    sorted(out)
}

/// In thumbnail order, each key once (the package has a test copy of one car's).
fn sorted(mut rows: Vec<Row>) -> Vec<Row> {
    rows.sort_by_cached_key(|r| (r.car.clone(), evoimages::preset_numbers(&r.thumb()), r.thumb()));
    rows.dedup_by_key(|r| r.key());
    rows
}

pub fn extract(pkg: &Package, put: &dyn Fn(&str, &[u8]) -> Result<(), String>) -> Result<(), String> {
    put(FILE, &serde_json::to_vec(&read(pkg)).map_err(|e| e.to_string())?)
}

pub fn load(json: &[u8]) -> Vec<Row> {
    sorted(serde_json::from_slice(json).unwrap_or_default())
}

/// `guid_map.carhashguid`: key -> GUID.
pub fn guid_map(b: &[u8]) -> HashMap<u64, Guid> {
    pb::parse(b)
        .unwrap_or_default()
        .iter()
        .filter(|e| e.num == 1)
        .filter_map(|e| match &e.val {
            pb::Val::Len(b) => pb::parse(b).and_then(|x| Some((pb::uint(&x, 1)?, evolaunch::pguid(pb::bytes(&x, 2)?)?))),
            _ => None,
        })
        .collect()
}

/// The liveries' GUIDs in this profile, when the key rule holds on its files.
#[derive(Debug, Default)]
pub struct Guids(HashMap<u64, Guid>);

impl Guids {
    /// `map`: guid_map.carhashguid; `logged`: the cars EVO's logs name with a GUID.
    pub fn new(rows: &[Row], map: &[u8], logged: &BTreeMap<String, Guid>) -> Result<Guids, String> {
        let by_key = guid_map(map);
        let mine: HashMap<u64, Guid> = rows.iter().filter_map(|r| Some((r.key(), *by_key.get(&r.key())?))).collect();
        if mine.is_empty() {
            return Err("none of EVO's car ids could be matched to a livery".into());
        }
        let cars: HashMap<Guid, &str> = rows.iter().filter_map(|r| Some((*mine.get(&r.key())?, r.car.as_str()))).collect();
        for (car, g) in logged {
            if let Some(c) = cars.get(g).filter(|c| *c != car) {
                return Err(format!("EVO's log says {car} where a livery of {c} was expected"));
            }
        }
        Ok(Guids(mine))
    }

    pub fn of(&self, r: &Row) -> Option<Guid> {
        self.0.get(&r.key()).copied()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }
}

/// Fill a car's liveries, and its GUID from them. `selected`: the garage's GUID.
pub fn apply(c: &mut Car, content: &Content, guids: &Guids, selected: Option<Guid>) {
    let rows: Vec<&Row> = content.liveries.iter().filter(|r| r.car == c.id).collect();
    let mechs: BTreeSet<&str> = rows.iter().map(|r| r.mech.as_str()).collect();
    if rows.iter().all(|r| guids.of(r).is_none()) {
        return; // the pictures stay, display only
    }
    if let Some(r) = rows.iter().find(|r| selected.is_some() && guids.of(r) == selected) {
        c.selected = true;
        c.guid = guids.of(r).map(evolaunch::fmt_guid);
    } else if c.guid.is_none() {
        // never driven: EVO's first livery
        c.guid = rows.iter().find_map(|r| guids.of(r)).map(evolaunch::fmt_guid);
    }
    c.liveries = rows
        .iter()
        .map(|r| {
            let f = evoimages::livery_file(&c.id, &r.thumb());
            let n = f[c.id.len() + 1..].trim_end_matches(".jpg").to_string();
            evolaunch::Livery {
                image: content.image("liveries", &f).or_else(|| c.image.clone()).unwrap_or_default(),
                label: if r.visual_name.is_empty() { format!("Livery {n}") } else { r.visual_name.clone() },
                name: n,
                version: (mechs.len() > 1).then(|| if r.mech_name.is_empty() { stem(&r.mech) } else { r.mech_name.clone() }),
                number: r.number,
                guid: guids.of(r).map(evolaunch::fmt_guid),
            }
        })
        .collect();
}

/// The update guard's line (#150). Liveries that cannot be matched are display
/// only, which is no reason to block the other saves.
pub fn guard_check(rows: &[Row], map: Option<&[u8]>, garage: Option<&[u8]>) -> Result<String, String> {
    let g = match Guids::new(rows, map.unwrap_or_default(), &BTreeMap::new()) {
        Ok(g) => g,
        Err(e) => return Ok(format!("{e}; they are shown, not chosen")),
    };
    let Some((garage, was)) = garage.filter(|b| pb::exact(b).is_some()).and_then(|b| Some((b, evolaunch::selected_car(b)?))) else {
        return Ok("not checked: see the garage save".into());
    };
    for r in rows {
        let Some(to) = g.of(r) else { continue };
        let b = evolaunch::edit_garage(garage, to)?;
        if evolaunch::selected_car(&b) != Some(to) || evolaunch::edit_garage(&b, was)? != garage {
            return Err(format!("writing {} does not give the same bytes when put back", r.thumb()));
        }
    }
    Ok(format!("{} liveries matched, the same bytes after each is written and put back", g.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    // copies of the real files on the game PC, build 25170311
    const ROWS: &[u8] = include_bytes!("../testdata/evo/liveries.json");
    const MAP: &[u8] = include_bytes!("../testdata/evo/guid_map.carhashguid");
    const GARAGE_BMW: &[u8] = include_bytes!("../testdata/evo/garage.drivergarage");
    const GARAGE_MX5: &[u8] = include_bytes!("../testdata/evo/garage-mx5.drivergarage");
    const FERRARI_99: &[u8] = include_bytes!("../testdata/evo/ferrari_296_gt3_visual_99.carfinalstate");
    const BMW: Guid = (0x446c104013bda9cf, 0xc0d902935ef9b082);
    const FERRARI: Guid = (0x4c6e9b3ca6551ddf, 0x574eca4962423f9d);
    const MX5: Guid = (0x440d059fe70db3fc, 0x717cf009b552b993);

    /// The GUIDs EVO's own logs name on the game PC.
    fn logged() -> BTreeMap<String, Guid> {
        [("ks_bmw_m4_gt3", BMW), ("ks_ferrari_296_gt3", FERRARI), ("ks_mazda_mx5_nd_cup", MX5)].map(|(c, g)| (c.to_string(), g)).into()
    }

    #[test]
    fn keys_match_every_entry_of_the_real_map() {
        let rows = load(ROWS);
        let map = guid_map(MAP);
        assert_eq!((rows.len(), map.len()), (256, 254));
        let keys: BTreeSet<u64> = rows.iter().map(Row::key).collect();
        assert!(map.keys().all(|k| keys.contains(k)), "every GUID EVO has is one of the liveries");
        let missing: Vec<String> = rows.iter().filter(|r| !map.contains_key(&r.key())).map(Row::thumb).collect();
        assert_eq!(missing, ["ks_volkswagen_golf_r_mk8-preset_mk8r_mech_1-preset_mk8r_visual_10", "ks_volkswagen_golf_r_mk8-preset_mk8r_mech_1-preset_mk8r_visual_11"]);
        // the GUIDs in EVO's logs are the same cars
        let g = Guids::new(&rows, MAP, &logged()).unwrap();
        for (car, guid) in logged() {
            let r = rows.iter().find(|r| g.of(r) == Some(guid)).unwrap();
            assert_eq!(r.car, car);
            assert!(r.visual.ends_with("_visual_1.visualcarpreset"), "{}", r.visual);
        }
    }

    #[test]
    fn every_livery_round_trips_in_the_real_garages() {
        let rows = load(ROWS);
        let g = Guids::new(&rows, MAP, &logged()).unwrap();
        for garage in [GARAGE_BMW, GARAGE_MX5] {
            let was = evolaunch::selected_car(garage).unwrap();
            let mut n = 0;
            for r in &rows {
                let Some(to) = g.of(r) else { continue };
                let b = evolaunch::edit_garage(garage, to).unwrap();
                assert!(pb::exact(&b).is_some());
                assert_eq!(evolaunch::selected_car(&b), Some(to));
                assert_eq!(evolaunch::edit_garage(&b, was).unwrap(), garage, "{}", r.thumb());
                n += 1;
            }
            assert_eq!(n, 254);
            assert!(guard_check(&rows, Some(MAP), Some(garage)).unwrap().starts_with("254 liveries"));
        }
    }

    #[test]
    fn reads_a_real_final_state() {
        let (a, m, v) = final_state(FERRARI_99).unwrap();
        let rows = load(ROWS);
        let r = rows.iter().find(|r| r.visual == v).unwrap();
        assert_eq!((&r.actor, &r.mech, r.visual_name.as_str()), (&a, &m, "296 GT3 Plain"));
        assert!(guid_map(MAP).contains_key(&r.key()));
    }

    #[test]
    fn not_trusted_when_the_files_disagree() {
        let rows = load(ROWS);
        assert!(Guids::new(&rows, &[], &logged()).is_err(), "no guid map");
        assert!(Guids::new(&[], MAP, &logged()).is_err(), "no liveries read");
        let mut odd = rows.clone();
        odd.iter_mut().for_each(|r| r.actor.push('x'));
        assert!(Guids::new(&odd, MAP, &logged()).is_err(), "another key rule");
        let mut wrong = logged();
        wrong.insert("ks_audi_r8_lms_gt3_evo_2".into(), BMW);
        assert!(Guids::new(&rows, MAP, &wrong).is_err(), "a GUID of another car");
        assert!(guard_check(&odd, Some(MAP), Some(GARAGE_BMW)).unwrap().contains("not chosen"), "does not block the other saves");
    }

    fn car(id: &str, guid: Option<Guid>, selected: bool) -> Car {
        let lc: BTreeMap<String, Guid> = guid.map(|g| (id.to_string(), g)).into_iter().collect();
        let row = crate::evocontent::cars(include_bytes!("../testdata/evo/cars.table")).into_iter().filter(|r| r.id == id).collect::<Vec<_>>();
        evolaunch::cars(&evolaunch::CarInputs {
            rows: &row,
            mass: &HashMap::new(),
            log_cars: &lc,
            known: &BTreeSet::new(),
            selected: guid.filter(|_| selected),
            laps: &[],
            results: &[],
            logged: &[],
        })
        .remove(0)
    }

    #[test]
    fn fills_a_cars_liveries() {
        let content = Content { liveries: load(ROWS), ..Content::default() };
        let g = Guids::new(&content.liveries, MAP, &logged()).unwrap();
        let row = |v: &str| content.liveries.iter().find(|r| r.visual.ends_with(&format!("{v}.visualcarpreset"))).unwrap();

        let mut c = car("ks_ferrari_296_gt3", Some(FERRARI), false);
        apply(&mut c, &content, &g, Some(BMW));
        assert_eq!((c.selected, c.guid.as_deref()), (false, Some("4c6e9b3ca6551ddf-574eca4962423f9d")), "the last one driven");
        assert_eq!(c.liveries.iter().map(|l| (l.name.as_str(), l.label.as_str())).collect::<Vec<_>>(), [("1", "296 GT3 Presentation"), ("99", "296 GT3 Plain")]);
        assert!(c.liveries.iter().all(|l| l.guid.is_some() && l.version.is_none()));

        // another livery of it is in EVO's garage: the car counts as selected, with that livery
        let plain = g.of(row("preset_296gt3_visual_99")).unwrap();
        apply(&mut c, &content, &g, Some(plain));
        assert_eq!((c.selected, c.guid.clone()), (true, Some(evolaunch::fmt_guid(plain))));

        // never driven: the first livery's GUID
        let mut c = car("ks_porsche_992_gt3_cup", None, false);
        apply(&mut c, &content, &g, Some(BMW));
        assert_eq!((c.liveries.len(), c.guid.clone()), (21, c.liveries[0].guid.clone()));
        let versions: BTreeSet<_> = c.liveries.iter().filter_map(|l| l.version.clone()).collect();
        assert_eq!(versions.into_iter().collect::<Vec<_>>(), ["ABS", "ABS TC", "No ABS No TC"]);
        assert_eq!(c.liveries.iter().map(|l| l.name.as_str()).collect::<BTreeSet<_>>().len(), 21, "one picture per version and livery");

        // EVO has no GUID for two of the Golf's
        let mut c = car("ks_volkswagen_golf_r_mk8", None, false);
        apply(&mut c, &content, &g, None);
        assert_eq!(c.liveries.iter().filter(|l| l.guid.is_none()).map(|l| l.name.as_str()).collect::<Vec<_>>(), ["10", "11"]);

        // not trusted: as before, pictures only
        let mut c = car("ks_porsche_992_gt3_cup", None, false);
        apply(&mut c, &content, &Guids::default(), Some(BMW));
        assert!(c.guid.is_none() && c.liveries.is_empty());
    }
}
