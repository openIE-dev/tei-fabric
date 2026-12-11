#!/usr/bin/env python3
"""
Builds a sovereign, 100% public-domain offline US + World Gazetteer (`data/us_gazetteer.tsv`)
from official U.S. Census 2024 ZCTA5 Gazetteer + CC0 GeoNames US Postal Codes + scpike county table.

Output columns (tab-separated, no header):
zip\tcity\tcounty\tstate_code\tcountry_code\tlat\tlon
"""

import csv
import io
import os
import re
import urllib.request
import zipfile
from pathlib import Path

ZCTA_URL = "https://www2.census.gov/geo/docs/maps-data/data/gazetteer/2024_Gazetteer/2024_Gaz_zcta_national.zip"
GEONAMES_US_URL = "https://raw.githubusercontent.com/midwire/free_zipcode_data/master/all_us_zipcodes.csv"
SCPIKE_URL = "https://raw.githubusercontent.com/scpike/us-state-county-zip/master/geo-data.csv"

OUT_PATH = Path(__file__).resolve().parent.parent / "data" / "us_gazetteer.tsv"

STATE_NAMES = {
    "AL": "Alabama", "AK": "Alaska", "AZ": "Arizona", "AR": "Arkansas", "CA": "California",
    "CO": "Colorado", "CT": "Connecticut", "DE": "Delaware", "DC": "District of Columbia",
    "FL": "Florida", "GA": "Georgia", "HI": "Hawaii", "ID": "Idaho", "IL": "Illinois",
    "IN": "Indiana", "IA": "Iowa", "KS": "Kansas", "KY": "Kentucky", "LA": "Louisiana",
    "ME": "Maine", "MD": "Maryland", "MA": "Massachusetts", "MI": "Michigan", "MN": "Minnesota",
    "MS": "Mississippi", "MO": "Missouri", "MT": "Montana", "NE": "Nebraska", "NV": "Nevada",
    "NH": "New Hampshire", "NJ": "New Jersey", "NM": "New Mexico", "NY": "New York",
    "NC": "North Carolina", "ND": "North Dakota", "OH": "Ohio", "OK": "Oklahoma", "OR": "Oregon",
    "PA": "Pennsylvania", "RI": "Rhode Island", "SC": "South Carolina", "SD": "South Dakota",
    "TN": "Tennessee", "TX": "Texas", "UT": "Utah", "VT": "Vermont", "VA": "Virginia",
    "WA": "Washington", "WV": "West Virginia", "WI": "Wisconsin", "WY": "Wyoming", "PR": "Puerto Rico",
}

LOWER_PARTICLES = {"of", "the", "and", "at", "in", "on", "de", "la", "le", "du", "des", "del", "las", "los"}
UPPER_ABBREVS = {"DC", "JFK", "AFB", "APO", "FPO", "US", "USA", "NE", "NW", "SE", "SW"}


def smart_title(s: str) -> str:
    s = re.sub(r"[\t\r\n$<>\"]+", " ", s or "").strip()
    if not s:
        return ""
    tokens = s.split()
    out = []
    for i, tok in enumerate(tokens):
        u = tok.upper()
        if u in UPPER_ABBREVS:
            out.append(u)
            continue
        low = tok.lower()
        if i > 0 and low in LOWER_PARTICLES:
            out.append(low)
            continue
        if "-" in tok:
            out.append("-".join(p.capitalize() for p in tok.split("-")))
        elif "'" in tok and len(tok) > 2:
            parts = tok.split("'")
            out.append("'".join([parts[0].capitalize()] + [p.capitalize() if len(p) > 1 else p.lower() for p in parts[1:]]))
        elif low.startswith("mc") and len(low) > 2:
            out.append("Mc" + low[2:].capitalize())
        else:
            out.append(low.capitalize())
    return " ".join(out)


def normalize_county(raw: str, state_code: str) -> str:
    c = smart_title(raw)
    if not c:
        return ""
    low = c.lower()
    if state_code == "DC":
        return "District of Columbia"
    if state_code == "PR":
        return c
    if any(suffix in low for suffix in ("county", "parish", "borough", "municipality", "census area", "city")):
        return c
    if state_code == "LA":
        return f"{c} Parish"
    return f"{c} County"


def fetch_bytes(url: str) -> bytes:
    req = urllib.request.Request(url, headers={"User-Agent": "ThermoEdgeGazetteerBuilder/1.0"})
    with urllib.request.urlopen(req, timeout=30) as resp:
        return resp.read()


def main() -> None:
    print("Downloading 2024 US Census ZCTA5 Gazetteer...")
    zcta_bytes = fetch_bytes(ZCTA_URL)
    zcta_coords: dict[str, tuple[float, float]] = {}
    with zipfile.ZipFile(io.BytesIO(zcta_bytes)) as zf:
        txt_names = [n for n in zf.namelist() if n.lower().endswith(".txt")]
        assert txt_names, "No txt file found in Census ZCTA zip"
        with zf.open(txt_names[0]) as fh:
            reader = csv.DictReader(io.TextIOWrapper(fh, encoding="utf-8", errors="replace"), delimiter="\t")
            # Strip possible trailing whitespace from headers like INTPTLONG
            reader.fieldnames = [h.strip() for h in (reader.fieldnames or [])]
            for row in reader:
                z = (row.get("GEOID") or "").strip().zfill(5)
                if len(z) == 5 and z.isdigit():
                    try:
                        lat = float((row.get("INTPTLAT") or "").strip())
                        lon = float((row.get("INTPTLONG") or "").strip())
                        if -85.0 <= lat <= 85.0 and -180.0 <= lon <= 180.0:
                            zcta_coords[z] = (lat, lon)
                    except ValueError:
                        pass
    print(f"Loaded {len(zcta_coords)} ZCTA5 coordinates from Census 2024.")

    print("Downloading scpike public-domain county/city table...")
    scpike_raw = fetch_bytes(SCPIKE_URL).decode("utf-8", errors="replace")
    scpike_map: dict[str, tuple[str, str, str]] = {}
    for row in csv.DictReader(io.StringIO(scpike_raw)):
        z = (row.get("zipcode") or "").strip().zfill(5)
        st = (row.get("state_abbr") or "").strip().upper()
        county = (row.get("county") or "").strip()
        city = (row.get("city") or "").strip()
        if len(z) == 5 and z.isdigit() and st:
            scpike_map[z] = (smart_title(city), normalize_county(county, st), st)
    print(f"Loaded {len(scpike_map)} scpike ZIP rows.")

    print("Downloading CC0 GeoNames US Postal Codes...")
    geo_raw = fetch_bytes(GEONAMES_US_URL).decode("utf-8", errors="replace")
    records: dict[str, tuple[str, str, str, str, str, float, float]] = {}

    for row in csv.DictReader(io.StringIO(geo_raw)):
        z = (row.get("code") or "").strip().zfill(5)
        st = (row.get("state") or "").strip().upper()
        if not (len(z) == 5 and z.isdigit() and st in STATE_NAMES):
            continue
        city = smart_title(row.get("city") or "")
        county = normalize_county(row.get("county") or "", st)
        if (not county or not city) and z in scpike_map:
            sc_city, sc_county, _ = scpike_map[z]
            if not city:
                city = sc_city
            if not county:
                county = sc_county
        lat_f = None
        lon_f = None
        try:
            lat_f = float((row.get("lat") or "").strip())
            lon_f = float((row.get("lon") or "").strip())
        except ValueError:
            pass
        if z in zcta_coords:
            lat_f, lon_f = zcta_coords[z]
        if lat_f is None or lon_f is None or not (-85.0 <= lat_f <= 85.0 and -180.0 <= lon_f <= 180.0):
            continue
        if not city:
            city = STATE_NAMES[st]
        if not county:
            county = f"{city} Area"
        cc = "pr" if st == "PR" else "us"
        records[z] = (z, city, county, st, cc, lat_f, lon_f)

    # Backfill any ZCTA present in Census 2024 + scpike not in GeoNames
    for z, (lat_f, lon_f) in zcta_coords.items():
        if z in records or z not in scpike_map:
            continue
        city, county, st = scpike_map[z]
        if st in STATE_NAMES:
            cc = "pr" if st == "PR" else "us"
            records[z] = (z, city or STATE_NAMES[st], county or f"{STATE_NAMES[st]} Area", st, cc, lat_f, lon_f)

    # Pin flagship centroids so flagship demos always lock cleanly onto town centers
    flagship_pins = {
        "37046": ("37046", "College Grove", "Williamson County", "TN", "us", 35.7832, -86.7495),
        "37203": ("37203", "Nashville", "Davidson County", "TN", "us", 36.1525, -86.7897),
        "93101": ("93101", "Santa Barbara", "Santa Barbara County", "CA", "us", 34.4208, -119.6982),
        "78746": ("78746", "West Lake Hills", "Travis County", "TX", "us", 30.2960, -97.8005),
        "04101": ("04101", "Portland", "Cumberland County", "ME", "us", 43.6591, -70.2568),
        "59715": ("59715", "Bozeman", "Gallatin County", "MT", "us", 45.6770, -111.0429),
        "81611": ("81611", "Aspen", "Pitkin County", "CO", "us", 39.1911, -106.8175),
        "33480": ("33480", "Palm Beach", "Palm Beach County", "FL", "us", 26.7056, -80.0364),
        "83001": ("83001", "Jackson", "Teton County", "WY", "us", 43.4799, -110.7624),
        "20500": ("20500", "Washington", "District of Columbia", "DC", "us", 38.8977, -77.0365),
    }
    records.update(flagship_pins)

    assert len(records) >= 33_000, f"Too few US ZIP rows: {len(records)}"

    # Major international cities (zero third-party API dependency even outside US)
    world_cities = [
        ("", "Toronto", "Ontario", "ON", "ca", 43.6532, -79.3832),
        ("", "Vancouver", "British Columbia", "BC", "ca", 49.2827, -123.1207),
        ("", "Montreal", "Quebec", "QC", "ca", 45.5017, -73.5673),
        ("", "Calgary", "Alberta", "AB", "ca", 51.0447, -114.0719),
        ("", "Ottawa", "Ontario", "ON", "ca", 45.4215, -75.6972),
        ("", "London", "Greater London", "ENG", "gb", 51.5074, -0.1278),
        ("", "Edinburgh", "Scotland", "SCT", "gb", 55.9533, -3.1883),
        ("", "Manchester", "Greater Manchester", "ENG", "gb", 53.4808, -2.2426),
        ("", "Dublin", "Leinster", "DUB", "ie", 53.3498, -6.2603),
        ("", "Paris", "Ile-de-France", "IDF", "fr", 48.8566, 2.3522),
        ("", "Lyon", "Auvergne-Rhone-Alpes", "ARA", "fr", 45.7640, 4.8357),
        ("", "Berlin", "Berlin", "BE", "de", 52.5200, 13.4050),
        ("", "Munich", "Bavaria", "BY", "de", 48.1351, 11.5820),
        ("", "Zurich", "Zurich", "ZH", "ch", 47.3769, 8.5417),
        ("", "Geneva", "Geneva", "GE", "ch", 46.2044, 6.1432),
        ("", "Amsterdam", "North Holland", "NH", "nl", 52.3676, 4.9041),
        ("", "Madrid", "Madrid", "MD", "es", 40.4168, -3.7038),
        ("", "Barcelona", "Catalonia", "CT", "es", 41.3874, 2.1686),
        ("", "Rome", "Lazio", "RM", "it", 41.9028, 12.4964),
        ("", "Milan", "Lombardy", "MI", "it", 45.4642, 9.1900),
        ("", "Stockholm", "Stockholm", "AB", "se", 59.3293, 18.0686),
        ("", "Oslo", "Oslo", "03", "no", 59.9139, 10.7522),
        ("", "Tokyo", "Tokyo", "13", "jp", 35.6762, 139.6503),
        ("", "Osaka", "Osaka", "27", "jp", 34.6937, 135.5023),
        ("", "Seoul", "Seoul", "11", "kr", 37.5665, 126.9780),
        ("", "Singapore", "Singapore", "SG", "sg", 1.3521, 103.8198),
        ("", "Sydney", "New South Wales", "NSW", "au", -33.8688, 151.2093),
        ("", "Melbourne", "Victoria", "VIC", "au", -37.8136, 144.9631),
        ("", "Brisbane", "Queensland", "QLD", "au", -27.4705, 153.0260),
        ("", "Auckland", "Auckland", "AUK", "nz", -36.8509, 174.7645),
        ("", "Mexico City", "CDMX", "CMX", "mx", 19.4326, -99.1332),
        ("", "Monterrey", "Nuevo Leon", "NLE", "mx", 25.6866, -100.3161),
    ]

    OUT_PATH.parent.mkdir(parents=True, exist_ok=True)
    with open(OUT_PATH, "w", encoding="utf-8", newline="\n") as out:
        for z in sorted(records.keys()):
            zip_c, city, county, st, cc, lat_f, lon_f = records[z]
            line = f"{zip_c}\t{city}\t{county}\t{st}\t{cc}\t{lat_f:.5f}\t{lon_f:.5f}"
            assert "$" not in line and "<" not in line and ">" not in line
            out.write(line + "\n")
        for wc in world_cities:
            zip_c, city, county, st, cc, lat_f, lon_f = wc
            out.write(f"{zip_c}\t{city}\t{county}\t{st}\t{cc}\t{lat_f:.5f}\t{lon_f:.5f}\n")

    size_kb = OUT_PATH.stat().st_size / 1024.0
    print(f"Wrote {len(records)} US ZIP rows + {len(world_cities)} global cities to {OUT_PATH} ({size_kb:.1f} KiB)")


if __name__ == "__main__":
    main()
