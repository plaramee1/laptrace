#!/usr/bin/env python3
"""One-off fetch of display data for the EVO launcher (#128): a photo for every
EVO track and car, plus a track's number of turns, from Wikipedia / Wikimedia Commons.

Run by hand, not by the server:

    python3 tools/evo-content-fetch.py            # fetch what is missing
    python3 tools/evo-content-fetch.py --all      # fetch everything again
    python3 tools/evo-content-fetch.py --tracks   # fetch the track photos again

Writes web/public/evo/content.json and web/public/evo/<kind>-<id>.webp (640 px
wide, via cwebp). Every image keeps its source page, file page, author and
licence in content.json. Only freely licensed images are used (Wikipedia's
`pageimages` with `pilicense=free`, then the article's other Commons files).
Names, brands, years, classes, nations, layouts, lengths, driver limits and
masses come from EVO itself (crates/server/src/evocontent.rs); this file is
for pictures and the two extra numbers only.
"""
import json
import os
import re
import subprocess
import sys
import tempfile
import time
import urllib.parse
import urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "web", "public", "evo")
UA = {"User-Agent": "laptrace-content-fetch/0.2 (personal sim-racing tool; one-off run)"}
WIDTH = 640

# EVO track name (tracks.table) -> Wikipedia titles to try, in order.
TRACKS = {
    "Brands Hatch": ["Brands Hatch"],
    "Circuit de Spa Francorchamps": ["Circuit de Spa-Francorchamps"],
    "Circuit Of The Americas": ["Circuit of the Americas"],
    "Donington Park": ["Donington Park"],
    "Fuji Speedway": ["Fuji Speedway"],
    "Imola": ["Imola Circuit"],
    "Kyalami": ["Kyalami"],
    "Laguna Seca": ["Laguna Seca"],
    "Monza": ["Monza Circuit"],
    "Mount Panorama": ["Mount Panorama Circuit"],
    "Nurburgring": ["Nürburgring"],
    "Oulton Park": ["Oulton Park"],
    "Paul Ricard": ["Circuit Paul Ricard"],
    "Red Bull Ring": ["Red Bull Ring"],
    "Road Atlanta": ["Michelin Raceway Road Atlanta"],
    "Sebring International Raceway": ["Sebring International Raceway"],
    "Suzuka": ["Suzuka International Racing Course"],
    "Watkins Glen International": ["Watkins Glen International"],
}

# EVO car id (cars.table) -> Wikipedia titles, most specific first. Empty:
# no page about that model has a free photo; the card shows a placeholder.
CARS = {
    "ks_abarth_695_biposto": ["Abarth 695 Biposto", "Abarth 500"],
    "ks_alfa_romeo_75_turbo_evo": ["Alfa Romeo 75"],
    "ks_alfa_romeo_giulia_gta_sprint": ["Alfa Romeo Giulia Sprint GTA", "Alfa Romeo Giulia (105)"],
    "ks_alfa_romeo_giulia_gtam": ["Alfa Romeo Giulia GTA", "Alfa Romeo Giulia (952)"],
    "ks_alfa_romeo_junior": ["Alfa Romeo Junior (2024)", "Alfa Romeo Junior"],
    "ks_alpine_a110_s": ["Alpine A110 (2017)"],
    "ks_alpine_a290_b": [],  # only pages about another model were found
    "ks_audi_r8_v10_performance": ["Audi R8 (Type 4S)", "Audi R8"],
    "ks_audi_r8_lms_gt2": ["Audi R8 LMS GT2", "Audi R8 LMS"],
    "ks_audi_r8_lms_gt3_evo_2": ["Audi R8 LMS"],
    "ks_audi_r8_lms_gt4_evo": ["Audi R8 LMS GT4", "Audi R8 LMS"],
    "ks_audi_rs_3_sportback": [],  # only pages about another model were found
    "ks_audi_rs_6_avant": ["Audi RS 6"],
    "ks_audi_sport_quattro": ["Audi Sport quattro", "Audi Quattro"],
    "ks_bmw_m3_e30_evo_iii": [],  # only pages about another model were found
    "ks_bmw_m3_e46_csl": ["BMW M3 (E46)"],
    "ks_bmw_m2_coupe": ["BMW M2"],
    "ks_bmw_m2_cs_racing": ["BMW M2 CS Racing", "BMW M2"],
    "ks_bmw_m4_csl": ["BMW M4 CSL", "BMW M4"],
    "ks_bmw_m4_gt3": ["BMW M4 GT3"],
    "ks_bmw_m8_competition": ["BMW M8"],
    "ks_caterham_485_csr": ["Caterham Seven"],
    "ks_caterham_academy": ["Caterham Academy", "Caterham Seven"],
    "ks_chevrolet_camaro_zl1": ["Chevrolet Camaro (sixth generation)", "Chevrolet Camaro"],
    "ks_dallara_exp": ["Dallara EXP", "Dallara Stradale"],
    "ks_dallara_stradale_coupe": ["Dallara Stradale"],
    "ks_datsun_240z_fairlady": ["Nissan S30"],
    "ks_ferrari_288_gto": ["Ferrari 288 GTO"],
    "ks_ferrari_296_gtb": ["Ferrari 296"],
    "ks_ferrari_296_gt3": ["Ferrari 296 GT3"],
    "ks_ferrari_488_challenge_evo": ["Ferrari 488 Challenge", "Ferrari 488"],
    "ks_ferrari_daytona_sp3": ["Ferrari Daytona SP3"],
    "ks_ferrari_f40_lm": ["Ferrari F40 LM", "Ferrari F40"],
    "ks_ferrari_sf_25": ["Ferrari SF-25"],
    "ks_ferrari_f2004": ["Ferrari F2004"],
    "ks_ford_escort_rs_cosworth": ["Ford Escort RS Cosworth"],
    "ks_ford_mustang_gt3": ["Ford Mustang GT3"],
    "ks_honda_nsx_r": ["Honda NSX-R", "Honda NSX (first generation)"],
    "ks_honda_s2000_ap1": ["Honda S2000"],
    "ks_hyundai_i30_n_hb": ["Hyundai i30 N", "Hyundai i30"],
    "ks_ktm_x_bow_gt2": ["KTM X-Bow GT2", "KTM X-Bow"],
    "ks_ktm_x_bow_gt4": ["KTM X-Bow GT4", "KTM X-Bow"],
    "ks_lamborghini_countach": ["Lamborghini Countach"],
    "ks_lamborghini_huracan_st_evo2": ["Lamborghini Huracán Super Trofeo", "Lamborghini Huracán"],
    "ks_lamborghini_huracan_sto": ["Lamborghini Huracán STO", "Lamborghini Huracán"],
    "ks_lancia_delta_hf_integrale_evo_ii": ["Lancia Delta HF Integrale", "Lancia Delta"],
    "ks_lotus_emira": ["Lotus Emira"],
    "ks_lotus_exige_v6_cup": ["Lotus Exige"],
    "ks_maserati_mc20_gt2": ["Maserati GT2", "Maserati MC20"],
    "ks_mazda_mx5_na": ["Mazda MX-5 (NA)"],
    "ks_mazda_mx5_nd_cup": ["Mazda MX-5 Cup", "Mazda MX-5 (ND)"],
    "ks_mazda_rx7_fd": ["Mazda RX-7"],
    "ks_mercedes_190e_evo_ii": ["Mercedes-Benz 190E 2.5-16 Evolution II", "Mercedes-Benz 190 (W201)"],
    "ks_mercedes_amg_gt2": ["Mercedes-AMG GT2", "Mercedes-AMG GT"],
    "ks_mini_jcs_1990": [],  # only pages about another model were found
    "ks_peugeot_205_t16": ["Peugeot 205 Turbo 16"],
    "ks_porsche_718_cayman_gt4_cs_mr": ["Porsche 718 Cayman GT4 Clubsport", "Porsche 718 Cayman"],
    "ks_porsche_718_cayman_gt4_rs": ["Porsche 718 Cayman GT4 RS", "Porsche 718 Cayman"],
    "ks_porsche_935": ["Porsche 935 (2018)", "Porsche 935"],
    "ks_porsche_964_turbo_3_6": ["Porsche 964"],
    "ks_porsche_991ii_gt2_rs_clubsport_evo": ["Porsche 911 GT2 RS Clubsport", "Porsche 911 GT2"],
    "ks_porsche_992_gt3_cup": ["Porsche 911 GT3 Cup", "Porsche 992"],
    "ks_porsche_992_gt3_r_rennsport": ["Porsche 911 GT3 R (992)", "Porsche 911 GT3 R"],
    "ks_porsche_992_gt3_rs": ["Porsche 992"],
    "ks_renault_5_gt_turbo": ["Renault 5 GT Turbo", "Renault 5"],
    "ks_toyota_ae86_sprinter_trueno": ["Toyota AE86"],
    "ks_toyota_gr86": ["Toyota GR86", "Toyota 86"],
    "ks_toyota_supra_mkiv": [],  # only pages about another model were found
    "ks_volkswagen_golf_gti_mk1": ["Volkswagen Golf Mk1"],
    "ks_volkswagen_golf_gti_mk8": ["Volkswagen Golf Mk8"],
    "ks_volkswagen_golf_r_mk8": ["Volkswagen Golf Mk8"],
}

_last = [0.0]


def get(url):
    """GET with a polite pace and backoff on 429."""
    for attempt in range(6):
        wait = 1.2 - (time.time() - _last[0])
        if wait > 0:
            time.sleep(wait)
        _last[0] = time.time()
        try:
            return urllib.request.urlopen(urllib.request.Request(url, headers=UA), timeout=30).read()
        except urllib.error.HTTPError as e:
            if e.code == 429 and attempt < 5:
                time.sleep(10 * (attempt + 1))
                continue
            raise


def api(host, **params):
    q = urllib.parse.urlencode({**params, "format": "json", "formatversion": 2})
    return json.loads(get(f"https://{host}/w/api.php?{q}"))


def page(title):
    """(resolved title, lead free image file name, all files on the page, wikitext) or None."""
    r = api("en.wikipedia.org", action="query", titles=title, redirects=1, prop="pageimages|images|revisions",
            piprop="name", pilicense="free", imlimit=50, rvprop="content", rvslots="main")
    p = r["query"]["pages"][0]
    if p.get("missing"):
        return None
    text = p.get("revisions", [{}])[0].get("slots", {}).get("main", {}).get("content", "")
    files = [i["title"].split(":", 1)[1] for i in p.get("images", [])]
    return p["title"], p.get("pageimage"), files, text


# Track photos that are not of the track: statues, crashes, press boxes, posters, old-race shots.
NOT_TRACK = re.compile(r"(statue|accident|crash|press|poster|portrait|amphitheat|^1[89]\d\d[ _-]|^20[01]\d[ _-].*(gp|race|grand))", re.I)
BAD = re.compile(r"(logo|flag|icon|map|layout|circuit[_ ]?diagram|svg$|commons-logo|wiki|symbol|question|edit|crystal|portal|ambox)", re.I)


def is_photo(name):
    return bool(name) and name.lower().endswith((".jpg", ".jpeg", ".png", ".webp")) and not BAD.search(name)


def file_info(name):
    r = api("commons.wikimedia.org", action="query", titles=f"File:{name}", prop="imageinfo",
            iiprop="url|extmetadata", iiurlwidth=WIDTH)
    p = r["query"]["pages"][0]
    if p.get("missing") or "imageinfo" not in p:
        return None
    ii = p["imageinfo"][0]
    md = ii.get("extmetadata", {})
    val = lambda k: re.sub(r"<[^>]+>", "", md.get(k, {}).get("value", "")).strip()
    lic = val("LicenseShortName")
    if not lic or "fair use" in lic.lower() or val("NonFree"):
        return None
    return {"file": f"https://commons.wikimedia.org/wiki/File:{urllib.parse.quote(name.replace(' ', '_'))}",
            "thumb": ii.get("thumburl") or ii["url"], "author": val("Artist")[:200], "licence": lic,
            "licence_url": val("LicenseUrl")}


def infobox_number(text, keys, unit_re):
    for k in keys:
        m = re.search(r"\|\s*" + k + r"\s*=\s*([^\n]*)", text, re.I)
        if not m:
            continue
        v = re.sub(r"\{\{convert\|([\d.,]+)\|([a-zA-Z]+)[^}]*\}\}", r"\1 \2", m.group(1))
        n = re.search(r"([\d][\d.,]*)\s*" + unit_re, v, re.I)
        if n:
            return float(n.group(1).replace(",", ""))
    return None


def fetch(kind, key, titles, out_json):
    for t in titles:
        pg = page(t)
        if not pg:
            continue
        title, lead, files, text = pg
        cands = ([lead] if is_photo(lead) else []) + [f for f in files if is_photo(f) and f != lead]
        if kind == "track":
            cands = [c for c in cands if not NOT_TRACK.search(c) and c.lower().endswith((".jpg", ".jpeg"))]
        for name in cands[:6]:
            info = file_info(name)
            if not info:
                continue
            slug = re.sub(r"[^a-z0-9_]+", "_", key.lower()).strip("_")
            dst = f"{kind}-{slug}.webp"
            with tempfile.TemporaryDirectory() as td:
                src = os.path.join(td, "img")
                with open(src, "wb") as f:
                    f.write(get(info["thumb"]))
                subprocess.run(["cwebp", "-quiet", "-q", "78", "-resize", str(WIDTH), "0", src, "-o", os.path.join(OUT, dst)], check=True)
            rec = {"image": f"/evo/{dst}", "page": f"https://en.wikipedia.org/wiki/{urllib.parse.quote(title.replace(' ', '_'))}",
                   **{k: v for k, v in info.items() if k != "thumb"}}
            if kind == "track":
                turns = infobox_number(text, ["turns"], r"")
                rec["turns"] = int(turns) if turns else None
            out_json[key] = rec
            print(f"{kind} {key}: {title} -> {name} ({info['licence']})")
            return
    print(f"{kind} {key}: no free image found in {titles}", file=sys.stderr)


def main():
    os.makedirs(OUT, exist_ok=True)
    path = os.path.join(OUT, "content.json")
    data = json.load(open(path)) if os.path.exists(path) else {}
    data.setdefault("tracks", {})
    data.setdefault("cars", {})
    every = "--all" in sys.argv
    if "--tracks" in sys.argv:
        data["tracks"] = {}
    for k in [k for k, t in CARS.items() if not t]:
        data["cars"].pop(k, None)
    for key, titles in TRACKS.items():
        if every or key not in data["tracks"]:
            fetch("track", key, titles, data["tracks"])
    for key, titles in CARS.items():
        if every or key not in data["cars"]:
            fetch("car", key, titles, data["cars"])
    data["about"] = ("Display only: photos and a few numbers from Wikipedia / Wikimedia Commons, fetched by "
                     "tools/evo-content-fetch.py. Each entry names its source page, file, author and licence.")
    data["fetched"] = time.strftime("%Y-%m-%d")
    with open(path, "w") as f:
        json.dump(data, f, indent=1, ensure_ascii=False, sort_keys=True)
        f.write("\n")


if __name__ == "__main__":
    main()
