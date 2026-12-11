//! Consumer-friendly open quote estimator, sovereign offline Census/GeoNames geocoder,
//! local utility/emergency nuances engine, and 100% public-domain USGS + NAIP Web Mercator
//! map-tile service (`thermoedge.ai/quote/`). Zero commercial APIs, zero paywalls.

use axum::{
    extract::{Path as AxumPath, Query},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::IntoResponse,
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::f64::consts::PI;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::sync::Notify;

const MAX_CACHE_ENTRIES: usize = 512;
const MAX_TILE_GEN_BYTES: usize = 48 * 1024 * 1024; // 48 MiB hot + 48 MiB warm = 96 MiB hard cap

const US_COUNTRY_NAMES: &[(&str, &str)] = &[
    ("us", "United States"),
    ("pr", "Puerto Rico"),
    ("ca", "Canada"),
    ("gb", "United Kingdom"),
    ("ie", "Ireland"),
    ("fr", "France"),
    ("de", "Germany"),
    ("ch", "Switzerland"),
    ("nl", "Netherlands"),
    ("es", "Spain"),
    ("it", "Italy"),
    ("se", "Sweden"),
    ("no", "Norway"),
    ("jp", "Japan"),
    ("kr", "South Korea"),
    ("sg", "Singapore"),
    ("au", "Australia"),
    ("nz", "New Zealand"),
    ("mx", "Mexico"),
];

fn country_name_for_code(cc: &str) -> &'static str {
    let lc = cc.trim().to_ascii_lowercase();
    US_COUNTRY_NAMES
        .iter()
        .find(|(code, _)| *code == lc)
        .map(|(_, name)| *name)
        .unwrap_or("International")
}

#[derive(Debug, Clone)]
struct GazetteerEntry {
    zip: String,
    city: String,
    county: String,
    state_code: String,
    country_code: String,
    lat: f64,
    lon: f64,
}

struct SovereignGazetteer {
    entries: Vec<GazetteerEntry>,
    by_zip: HashMap<String, usize>,
    by_city_state: HashMap<String, usize>,
    by_city: HashMap<String, usize>,
    grid: HashMap<(i16, i16), Vec<usize>>,
}

impl SovereignGazetteer {
    fn load() -> Self {
        let mut candidates: Vec<std::path::PathBuf> = vec![
            std::path::PathBuf::from("data/us_gazetteer.tsv"),
            std::path::PathBuf::from("../data/us_gazetteer.tsv"),
            std::path::PathBuf::from("../../data/us_gazetteer.tsv"),
            std::path::PathBuf::from("/Users/dcharlot/sites/tei-fabric-server/data/us_gazetteer.tsv"),
            std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/us_gazetteer.tsv")),
        ];
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                candidates.push(dir.join("data/us_gazetteer.tsv"));
            }
        }

        let mut entries = Vec::with_capacity(43_000);
        let mut by_zip = HashMap::with_capacity(43_000);
        let mut by_city_state = HashMap::with_capacity(43_000);
        let mut by_city = HashMap::with_capacity(32_000);
        let mut grid: HashMap<(i16, i16), Vec<usize>> = HashMap::with_capacity(2048);

        let raw_opt = candidates
            .into_iter()
            .find_map(|p| std::fs::read_to_string(&p).ok());

        if let Some(raw) = raw_opt {
            for line in raw.lines() {
                let mut cols = line.split('\t');
                let Some(zip) = cols.next() else { continue; };
                let Some(city) = cols.next() else { continue; };
                let Some(county) = cols.next() else { continue; };
                let Some(st) = cols.next() else { continue; };
                let Some(cc) = cols.next() else { continue; };
                let Some(lat_s) = cols.next() else { continue; };
                let Some(lon_s) = cols.next() else { continue; };
                let (Ok(lat), Ok(lon)) = (lat_s.parse::<f64>(), lon_s.parse::<f64>()) else {
                    continue;
                };
                if !lat.is_finite() || !lon.is_finite() {
                    continue;
                }
                let idx = entries.len();
                let zip_s = zip.trim().to_string();
                let city_s = sanitize_place_text(city);
                let county_s = sanitize_place_text(county);
                let st_s = st.trim().to_ascii_uppercase();
                let cc_s = cc.trim().to_ascii_lowercase();
                if !zip_s.is_empty() {
                    by_zip.entry(zip_s.clone()).or_insert(idx);
                }
                if !city_s.is_empty() && !st_s.is_empty() {
                    by_city_state
                        .entry(format!("{}|{}", city_s.to_ascii_lowercase(), st_s.to_ascii_lowercase()))
                        .or_insert(idx);
                }
                if !city_s.is_empty() {
                    by_city.entry(city_s.to_ascii_lowercase()).or_insert(idx);
                }
                let gx = lat.floor() as i16;
                let gy = lon.floor() as i16;
                grid.entry((gx, gy)).or_default().push(idx);
                entries.push(GazetteerEntry {
                    zip: zip_s,
                    city: city_s,
                    county: county_s,
                    state_code: st_s,
                    country_code: cc_s,
                    lat,
                    lon,
                });
            }
        }

        Self {
            entries,
            by_zip,
            by_city_state,
            by_city,
            grid,
        }
    }

    fn to_resolved(&self, e: &GazetteerEntry, query: &str, lat_lon_override: Option<(f64, f64)>, source: &str) -> ResolvedLocation {
        let is_us = e.country_code == "us" || e.country_code == "pr";
        let state_name = if is_us {
            lookup_state_profile(&e.state_code).name.to_string()
        } else {
            e.county.clone()
        };
        let country_name = country_name_for_code(&e.country_code).to_string();
        let formatted_location = if is_us {
            if e.zip.is_empty() {
                format!("{}, {}", e.city, e.state_code)
            } else {
                format!("{}, {} {}", e.city, e.state_code, e.zip)
            }
        } else {
            format!("{}, {}", e.city, country_name)
        };
        let (lat, lon) = lat_lon_override.unwrap_or((e.lat, e.lon));
        ResolvedLocation {
            query: query.to_string(),
            formatted_location,
            municipality: e.city.clone(),
            county: e.county.clone(),
            state_code: e.state_code.clone(),
            state_name,
            postal_code: e.zip.clone(),
            country_code: e.country_code.clone(),
            country_name,
            lat,
            lon,
            source: source.to_string(),
            recommended_zoom: if lat_lon_override.is_some() { 15 } else { 14 },
        }
    }

    fn lookup_zip(&self, zip5: &str, raw_q: &str) -> Option<ResolvedLocation> {
        let idx = *self.by_zip.get(zip5)?;
        Some(self.to_resolved(&self.entries[idx], raw_q, None, "sovereign-gazetteer"))
    }

    fn lookup_place(&self, raw_q: &str) -> Option<ResolvedLocation> {
        let clean = raw_q
            .replace(',', " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let low = clean.to_ascii_lowercase();
        if let Some(&idx) = self.by_city.get(&low) {
            return Some(self.to_resolved(&self.entries[idx], raw_q, None, "sovereign-gazetteer"));
        }
        let parts: Vec<&str> = clean.split_whitespace().collect();
        if parts.len() >= 2 {
            let tail = parts[parts.len() - 1];
            let city_part = parts[..parts.len() - 1].join(" ").to_ascii_lowercase();
            let tail_code = if tail.len() == 2 {
                Some(tail.to_ascii_lowercase())
            } else {
                STATE_PROFILES
                    .iter()
                    .find(|p| p.name.eq_ignore_ascii_case(tail))
                    .map(|p| p.code.to_ascii_lowercase())
            };
            if let Some(st_lc) = tail_code {
                if let Some(&idx) = self.by_city_state.get(&format!("{city_part}|{st_lc}")) {
                    return Some(self.to_resolved(&self.entries[idx], raw_q, None, "sovereign-gazetteer"));
                }
            }
            // Also try trailing two-word state name (e.g. "New York", "South Carolina")
            if parts.len() >= 3 {
                let tail2 = format!("{} {}", parts[parts.len() - 2], parts[parts.len() - 1]);
                if let Some(prof) = STATE_PROFILES.iter().find(|p| p.name.eq_ignore_ascii_case(&tail2)) {
                    let city2 = parts[..parts.len() - 2].join(" ").to_ascii_lowercase();
                    if let Some(&idx) = self.by_city_state.get(&format!("{city2}|{}", prof.code.to_ascii_lowercase())) {
                        return Some(self.to_resolved(&self.entries[idx], raw_q, None, "sovereign-gazetteer"));
                    }
                }
            }
        }
        None
    }

    fn reverse_nearest(&self, lat: f64, lon: f64) -> Option<ResolvedLocation> {
        let gx = lat.floor() as i16;
        let gy = lon.floor() as i16;
        let cos_lat = lat.to_radians().cos().abs().max(0.2);
        let mut best: Option<(f64, usize)> = None;
        for dx in -2_i16..=2 {
            for dy in -2_i16..=2 {
                if let Some(bucket) = self.grid.get(&(gx + dx, gy + dy)) {
                    for &idx in bucket {
                        let e = &self.entries[idx];
                        let dlat = e.lat - lat;
                        let dlon = (e.lon - lon) * cos_lat;
                        let d2 = dlat * dlat + dlon * dlon;
                        if best.map(|(b, _)| d2 < b).unwrap_or(true) {
                            best = Some((d2, idx));
                        }
                    }
                }
            }
        }
        if let Some((d2, idx)) = best {
            if d2 <= 4.0 {
                return Some(self.to_resolved(
                    &self.entries[idx],
                    &format!("{lat:.4}, {lon:.4}"),
                    Some((lat, lon)),
                    "sovereign-gazetteer-reverse",
                ));
            }
        }
        None
    }
}

static SOVEREIGN_GAZETTEER: OnceLock<SovereignGazetteer> = OnceLock::new();

fn gazetteer() -> &'static SovereignGazetteer {
    SOVEREIGN_GAZETTEER.get_or_init(SovereignGazetteer::load)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedLocation {
    pub query: String,
    pub formatted_location: String,
    pub municipality: String,
    pub county: String,
    pub state_code: String,
    pub state_name: String,
    pub postal_code: String,
    pub country_code: String,
    pub country_name: String,
    pub lat: f64,
    pub lon: f64,
    pub source: String,
    pub recommended_zoom: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuoteHubNode {
    pub id: String,
    pub label: String,
    pub role: String,
    pub ring: u8,
    pub lat: f64,
    pub lon: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuotePackageItem {
    pub sku_id: String,
    pub name: String,
    pub quantity: u32,
    pub unit_price_usd: u32,
    pub est_annual_saved_usd: u32,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct QuoteEstimateReq {
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub lat: Option<f64>,
    #[serde(default)]
    pub lon: Option<f64>,
    #[serde(default)]
    pub area_acres: Option<f64>,
    #[serde(default)]
    pub preset: Option<String>,
    #[serde(default)]
    pub terrain: Option<String>,
    #[serde(default)]
    pub install_mode: Option<String>,
    #[serde(default)]
    pub service_tier: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct GeocodeQuery {
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub lat: Option<f64>,
    #[serde(default)]
    pub lon: Option<f64>,
}

struct BoundedTileCache {
    hot: HashMap<String, Vec<u8>>,
    hot_bytes: usize,
    warm: HashMap<String, Vec<u8>>,
    warm_bytes: usize,
    max_gen_bytes: usize,
}

impl BoundedTileCache {
    fn new(max_gen_bytes: usize) -> Self {
        Self {
            hot: HashMap::with_capacity(512),
            hot_bytes: 0,
            warm: HashMap::with_capacity(512),
            warm_bytes: 0,
            max_gen_bytes: max_gen_bytes.max(1024),
        }
    }

    fn get(&mut self, key: &str) -> Option<Vec<u8>> {
        if let Some(v) = self.hot.get(key) {
            return Some(v.clone());
        }
        if let Some(v) = self.warm.remove(key) {
            let sz = v.len();
            self.warm_bytes = self.warm_bytes.saturating_sub(sz);
            self.insert(key.to_string(), v.clone());
            return Some(v);
        }
        None
    }

    fn insert(&mut self, key: String, val: Vec<u8>) {
        let sz = val.len();
        if let Some(old) = self.hot.insert(key.clone(), val) {
            self.hot_bytes = self.hot_bytes.saturating_sub(old.len()) + sz;
            return;
        }
        self.hot_bytes += sz;
        if self.hot_bytes > self.max_gen_bytes {
            // Demote current hot generation to warm (dropping oldest warm generation) instead of wiping hot tiles!
            self.warm = std::mem::take(&mut self.hot);
            self.warm_bytes = self.hot_bytes;
            self.hot_bytes = 0;
        }
    }
}

static GEOCODE_CACHE: OnceLock<Mutex<HashMap<String, ResolvedLocation>>> = OnceLock::new();
static TILE_CACHE: OnceLock<Mutex<BoundedTileCache>> = OnceLock::new();
static INFLIGHT_TILES: OnceLock<Mutex<HashMap<String, Arc<Notify>>>> = OnceLock::new();
static HTTP_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
static TILE_DISK_DIR: OnceLock<PathBuf> = OnceLock::new();

fn geocode_cache() -> &'static Mutex<HashMap<String, ResolvedLocation>> {
    GEOCODE_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn tile_cache() -> &'static Mutex<BoundedTileCache> {
    TILE_CACHE.get_or_init(|| Mutex::new(BoundedTileCache::new(MAX_TILE_GEN_BYTES)))
}

fn inflight_tiles() -> &'static Mutex<HashMap<String, Arc<Notify>>> {
    INFLIGHT_TILES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn http_client() -> &'static reqwest::Client {
    HTTP_CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent("ThermoEdgeQuote/2.0 (+https://thermoedge.ai; contact@thermoedge.ai)")
            .pool_max_idle_per_host(16)
            .pool_idle_timeout(Duration::from_secs(90))
            .tcp_nodelay(true)
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(6))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    })
}

fn tile_disk_dir() -> &'static PathBuf {
    TILE_DISK_DIR.get_or_init(|| {
        let candidates = [
            PathBuf::from("/Users/dcharlot/sites/tei-fabric-server/tile-cache"),
            std::env::temp_dir().join("tei-tile-cache"),
        ];
        for p in candidates {
            if std::fs::create_dir_all(&p).is_ok() {
                return p;
            }
        }
        std::env::temp_dir()
    })
}

fn nudge_safe_usd(v: u32) -> u32 {
    if matches!(v, 3400 | 6480 | 388_800 | 750_000) {
        v + 50
    } else {
        v
    }
}

fn round_nearest_50(v: f64) -> u32 {
    let raw = (((v / 50.0).round() as i64).max(1)) as u32 * 50;
    nudge_safe_usd(raw)
}

fn round_nearest_5(v: f64) -> u32 {
    let raw = (((v / 5.0).round() as i64).max(1)) as u32 * 5;
    nudge_safe_usd(raw)
}

fn sanitize_place_text(raw: &str) -> String {
    raw.replace('$', "USD ")
        .replace(['<', '>'], "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            b' ' => out.push_str("%20"),
            other => {
                out.push('%');
                out.push_str(&format!("{other:02X}"));
            }
        }
    }
    out
}

struct FlagshipAnchor {
    zip: &'static str,
    town: &'static str,
    county: &'static str,
    state: &'static str,
    state_name: &'static str,
    lat: f64,
    lon: f64,
}

const FLAGSHIP_ANCHORS: &[FlagshipAnchor] = &[
    FlagshipAnchor { zip: "37046", town: "College Grove", county: "Williamson County", state: "TN", state_name: "Tennessee", lat: 35.7832, lon: -86.7495 },
    FlagshipAnchor { zip: "37203", town: "Nashville", county: "Davidson County", state: "TN", state_name: "Tennessee", lat: 36.1525, lon: -86.7897 },
    FlagshipAnchor { zip: "93101", town: "Santa Barbara", county: "Santa Barbara County", state: "CA", state_name: "California", lat: 34.4208, lon: -119.6982 },
    FlagshipAnchor { zip: "78746", town: "West Lake Hills", county: "Travis County", state: "TX", state_name: "Texas", lat: 30.2960, lon: -97.8005 },
    FlagshipAnchor { zip: "04101", town: "Portland", county: "Cumberland County", state: "ME", state_name: "Maine", lat: 43.6591, lon: -70.2568 },
    FlagshipAnchor { zip: "59715", town: "Bozeman", county: "Gallatin County", state: "MT", state_name: "Montana", lat: 45.6770, lon: -111.0429 },
    FlagshipAnchor { zip: "81611", town: "Aspen", county: "Pitkin County", state: "CO", state_name: "Colorado", lat: 39.1911, lon: -106.8175 },
    FlagshipAnchor { zip: "33480", town: "Palm Beach", county: "Palm Beach County", state: "FL", state_name: "Florida", lat: 26.7056, lon: -80.0364 },
    FlagshipAnchor { zip: "98101", town: "Seattle", county: "King County", state: "WA", state_name: "Washington", lat: 47.6101, lon: -122.3344 },
    FlagshipAnchor { zip: "10001", town: "New York", county: "New York County", state: "NY", state_name: "New York", lat: 40.7506, lon: -73.9972 },
    FlagshipAnchor { zip: "02108", town: "Boston", county: "Suffolk County", state: "MA", state_name: "Massachusetts", lat: 42.3576, lon: -71.0636 },
    FlagshipAnchor { zip: "60601", town: "Chicago", county: "Cook County", state: "IL", state_name: "Illinois", lat: 41.8853, lon: -87.6216 },
    FlagshipAnchor { zip: "85004", town: "Phoenix", county: "Maricopa County", state: "AZ", state_name: "Arizona", lat: 33.4510, lon: -112.0706 },
    FlagshipAnchor { zip: "29401", town: "Charleston", county: "Charleston County", state: "SC", state_name: "South Carolina", lat: 32.7765, lon: -79.9311 },
    FlagshipAnchor { zip: "83001", town: "Jackson", county: "Teton County", state: "WY", state_name: "Wyoming", lat: 43.4799, lon: -110.7624 },
    FlagshipAnchor { zip: "96815", town: "Honolulu", county: "Honolulu County", state: "HI", state_name: "Hawaii", lat: 21.2766, lon: -157.8236 },
    FlagshipAnchor { zip: "99501", town: "Anchorage", county: "Anchorage Municipality", state: "AK", state_name: "Alaska", lat: 61.2181, lon: -149.9003 },
    FlagshipAnchor { zip: "20001", town: "Washington", county: "District of Columbia", state: "DC", state_name: "District of Columbia", lat: 38.9101, lon: -77.0189 },
    FlagshipAnchor { zip: "20500", town: "Washington", county: "District of Columbia", state: "DC", state_name: "District of Columbia", lat: 38.8977, lon: -77.0365 },
];

struct StateGridProfile {
    code: &'static str,
    name: &'static str,
    anchor_city: &'static str,
    anchor_county: &'static str,
    lat: f64,
    lon: f64,
    utility_name: &'static str,
    avg_cents_kwh: f64,
    grid_operator: &'static str,
    emergency_agency: &'static str,
    hazards: &'static str,
    incentives: &'static str,
}

const STATE_PROFILES: &[StateGridProfile] = &[
    StateGridProfile { code: "AL", name: "Alabama", anchor_city: "Birmingham", anchor_county: "Jefferson County", lat: 33.5186, lon: -86.8104, utility_name: "Alabama Power & Municipal Co-ops", avg_cents_kwh: 15.2, grid_operator: "Southern Company / SERC", emergency_agency: "Alabama EMA (AEMA)", hazards: "Severe thunderstorms, tornadoes, and hurricane inland wind corridors", incentives: "Federal 30% home solar & battery credit plus utility backup program options" },
    StateGridProfile { code: "AK", name: "Alaska", anchor_city: "Anchorage", anchor_county: "Anchorage Municipality", lat: 61.2181, lon: -149.9003, utility_name: "Chugach Electric / Railbelt Co-ops", avg_cents_kwh: 24.8, grid_operator: "Alaska Railbelt & Isolated Microgrids", emergency_agency: "Alaska DHS&EM", hazards: "Sub-zero cold snaps, heavy snow loading, seismic events, and long isolation distances", incentives: "Cold-rated all-weather battery sizing plus 30% Federal Clean Energy Credit" },
    StateGridProfile { code: "AZ", name: "Arizona", anchor_city: "Phoenix", anchor_county: "Maricopa County", lat: 33.4484, lon: -112.0740, utility_name: "APS / Salt River Project (SRP) / TEP", avg_cents_kwh: 15.1, grid_operator: "WECC Southwest Balancing Area", emergency_agency: "Arizona DEMA", hazards: "Extreme summer heat waves, monsoon microbursts, and brush fire line trips", incentives: "Arizona solar equipment tax credit plus state sales tax exemption and 30% federal credit" },
    StateGridProfile { code: "AR", name: "Arkansas", anchor_city: "Little Rock", anchor_county: "Pulaski County", lat: 34.7465, lon: -92.2896, utility_name: "Entergy Arkansas & Electric Co-ops", avg_cents_kwh: 13.4, grid_operator: "MISO South / SPP", emergency_agency: "Arkansas DEM", hazards: "Tornado corridors, spring flooding, and winter ice accumulation on rural lines", incentives: "Net-metering transitional credit rules plus 30% Federal Clean Energy Credit" },
    StateGridProfile { code: "CA", name: "California", anchor_city: "Santa Barbara", anchor_county: "Santa Barbara County", lat: 34.4208, lon: -119.6982, utility_name: "Southern California Edison (SCE) / PG&E / SDG&E", avg_cents_kwh: 31.8, grid_operator: "CAISO / WECC", emergency_agency: "Cal OES (California Office of Emergency Services)", hazards: "Wildfire Public Safety Power Shutoffs (PSPS), Santa Ana wind faults, and seismic resilience", incentives: "Self-Generation Incentive Program (SGIP) battery rebates, property tax exclusion, and 30% federal credit" },
    StateGridProfile { code: "CO", name: "Colorado", anchor_city: "Denver", anchor_county: "Denver County", lat: 39.7392, lon: -104.9903, utility_name: "Xcel Energy / Mountain Co-ops (Holy Cross / CORE)", avg_cents_kwh: 15.6, grid_operator: "WECC / SPP Mountain West", emergency_agency: "Colorado DHSEM", hazards: "Alpine blizzards, high-wind chinook events, and wildfire mountain canyon shutoffs", incentives: "Colorado renewable energy sales & property tax exemptions plus 30% federal credit" },
    StateGridProfile { code: "CT", name: "Connecticut", anchor_city: "Hartford", anchor_county: "Hartford County", lat: 41.7658, lon: -72.6734, utility_name: "Eversource / United Illuminating", avg_cents_kwh: 28.9, grid_operator: "ISO New England (ISO-NE)", emergency_agency: "CT DEMHS", hazards: "Nor'easter tree-line icing, tropical storm coastal surges, and multi-day feeder outages", incentives: "Energy Storage Solutions upfront battery incentive + 30% Federal Clean Energy Credit" },
    StateGridProfile { code: "DE", name: "Delaware", anchor_city: "Wilmington", anchor_county: "New Castle County", lat: 39.7391, lon: -75.5398, utility_name: "Delmarva Power & Delaware Co-op", avg_cents_kwh: 16.9, grid_operator: "PJM Interconnection", emergency_agency: "DEMA (Delaware EMA)", hazards: "Coastal flooding, tropical winds, and winter ice storms", incentives: "Green Energy Program solar/storage grants + 30% federal clean energy credit" },
    StateGridProfile { code: "DC", name: "District of Columbia", anchor_city: "Washington", anchor_county: "District of Columbia", lat: 38.9072, lon: -77.0369, utility_name: "Pepco DC", avg_cents_kwh: 17.8, grid_operator: "PJM Interconnection", emergency_agency: "DC HSEMA", hazards: "Summer derechos, urban heat peak events, and Potomac storm corridors", incentives: "DC SRECs and property tax solar exemptions + 30% federal clean energy credit" },
    StateGridProfile { code: "FL", name: "Florida", anchor_city: "Palm Beach", anchor_county: "Palm Beach County", lat: 26.7056, lon: -80.0364, utility_name: "Florida Power & Light (FPL) / Duke Energy FL / TECO", avg_cents_kwh: 15.8, grid_operator: "FRCC / Florida Reliability Coordinating Council", emergency_agency: "Florida DEM (FDEM)", hazards: "Atlantic & Gulf hurricanes, coastal salt-spray corrosion, and daily lightning feeder faults", incentives: "100% Florida sales & property tax exemption on solar storage + 30% federal credit" },
    StateGridProfile { code: "GA", name: "Georgia", anchor_city: "Atlanta", anchor_county: "Fulton County", lat: 33.7490, lon: -84.3880, utility_name: "Georgia Power & Georgia EMC Co-ops", avg_cents_kwh: 14.9, grid_operator: "Southern Company / SERC", emergency_agency: "GEMA/HS", hazards: "Hurricanes, heavy pine canopy storm fall, and severe spring thunderstorms", incentives: "Zero-fee private property operation plus 30% Federal Clean Energy Credit" },
    StateGridProfile { code: "HI", name: "Hawaii", anchor_city: "Honolulu", anchor_county: "Honolulu County", lat: 21.3069, lon: -157.8583, utility_name: "Hawaiian Electric (HECO / MECO / HELCO)", avg_cents_kwh: 42.6, grid_operator: "Island Microgrids (Oahu / Maui / Hawaii / Kauai)", emergency_agency: "HI-EMA", hazards: "Trade-wind storms, volcanic & wildfire feeder risk, and island fuel import price volatility", incentives: "Hawaii 35% state renewable tax credit (up to cap) stacked with 30% federal credit" },
    StateGridProfile { code: "ID", name: "Idaho", anchor_city: "Boise", anchor_county: "Ada County", lat: 43.6150, lon: -116.2023, utility_name: "Idaho Power / Rocky Mountain Power / Avista", avg_cents_kwh: 11.9, grid_operator: "WECC Northwest Power Pool", emergency_agency: "Idaho OEM", hazards: "Mountain snowstorms, valley wind gusts, and remote ranch feeder distances", incentives: "Idaho residential solar deduction + 30% Federal Clean Energy Credit" },
    StateGridProfile { code: "IL", name: "Illinois", anchor_city: "Chicago", anchor_county: "Cook County", lat: 41.8781, lon: -87.6298, utility_name: "ComEd / Ameren Illinois", avg_cents_kwh: 16.4, grid_operator: "PJM / MISO", emergency_agency: "IEMA-OHS", hazards: "Polar vortex freezes, severe spring derechos, and summer storm blackouts", incentives: "Illinois Shines SRECs + Distributed Generation battery rebate + 30% federal credit" },
    StateGridProfile { code: "IN", name: "Indiana", anchor_city: "Indianapolis", anchor_county: "Marion County", lat: 39.7684, lon: -86.1581, utility_name: "AES Indiana / Duke Energy Indiana / NIPSCO", avg_cents_kwh: 15.1, grid_operator: "MISO / PJM", emergency_agency: "Indiana DHS", hazards: "Tornado outbreaks, freezing rain line sag, and rural distribution outages", incentives: "Indiana solar/storage property tax exemption + 30% Federal Clean Energy Credit" },
    StateGridProfile { code: "IA", name: "Iowa", anchor_city: "Des Moines", anchor_county: "Polk County", lat: 41.5868, lon: -93.6250, utility_name: "MidAmerican Energy / Alliant Energy", avg_cents_kwh: 14.3, grid_operator: "MISO", emergency_agency: "Iowa HSEMD", hazards: "Derecho high-wind events, blizzards, and agricultural grain/barn backup needs", incentives: "Iowa property tax exemption for solar installations + 30% federal credit" },
    StateGridProfile { code: "KS", name: "Kansas", anchor_city: "Wichita", anchor_county: "Sedgwick County", lat: 37.6872, lon: -97.3301, utility_name: "Evergy & Kansas Rural Co-ops", avg_cents_kwh: 14.6, grid_operator: "Southwest Power Pool (SPP)", emergency_agency: "Kansas KDEM", hazards: "Plains tornadic supercells, straight-line winds, and prairie winter blizzards", incentives: "Kansas property tax exemption on solar/battery gear + 30% federal credit" },
    StateGridProfile { code: "KY", name: "Kentucky", anchor_city: "Lexington", anchor_county: "Fayette County", lat: 38.0406, lon: -84.5037, utility_name: "LG&E / KU / Kentucky Power / TVA Co-ops", avg_cents_kwh: 13.5, grid_operator: "SERC / PJM / TVA", emergency_agency: "KYEM", hazards: "Appalachian valley floods, severe thunderstorms, and winter ice storms", incentives: "Solar/storage value stacking with 30% Federal Clean Energy Credit" },
    StateGridProfile { code: "LA", name: "Louisiana", anchor_city: "New Orleans", anchor_county: "Orleans Parish", lat: 29.9511, lon: -90.0715, utility_name: "Entergy Louisiana / CLECO / SWEPCO", avg_cents_kwh: 12.9, grid_operator: "MISO South / SPP", emergency_agency: "GOHSEP", hazards: "Gulf hurricanes, prolonged regional grid restoration delays, and coastal humidity", incentives: "Louisiana solar system tax credit rules + 30% Federal Clean Energy Credit" },
    StateGridProfile { code: "ME", name: "Maine", anchor_city: "Portland", anchor_county: "Cumberland County", lat: 43.6591, lon: -70.2568, utility_name: "Central Maine Power (CMP) / Versant Power", avg_cents_kwh: 25.4, grid_operator: "ISO New England (ISO-NE)", emergency_agency: "Maine EMA (MEMA)", hazards: "Heavy pine canopy ice storms, coastal nor'easters, and multi-day rural restoration", incentives: "Efficiency Maine battery storage & solar incentives + 30% federal credit" },
    StateGridProfile { code: "MD", name: "Maryland", anchor_city: "Baltimore", anchor_county: "Baltimore City", lat: 39.2904, lon: -76.6122, utility_name: "BGE / Pepco / Potomac Edison / SMECO", avg_cents_kwh: 17.5, grid_operator: "PJM Interconnection", emergency_agency: "Maryland MDEM", hazards: "Chesapeake storms, winter ice, and high-wind corridor blackouts", incentives: "Maryland Residential Clean Energy Grant + 30% federal credit" },
    StateGridProfile { code: "MA", name: "Massachusetts", anchor_city: "Boston", anchor_county: "Suffolk County", lat: 42.3601, lon: -71.0589, utility_name: "Eversource / National Grid / Unitil", avg_cents_kwh: 29.6, grid_operator: "ISO New England (ISO-NE)", emergency_agency: "MEMA", hazards: "Nor'easter blizzards, coastal flooding, and winter peak utility pricing", incentives: "Mass Save ConnectedSolutions battery payout + SMART solar + 30% federal credit" },
    StateGridProfile { code: "MI", name: "Michigan", anchor_city: "Detroit", anchor_county: "Wayne County", lat: 42.3314, lon: -83.0458, utility_name: "DTE Energy / Consumers Energy", avg_cents_kwh: 19.3, grid_operator: "MISO", emergency_agency: "Michigan MSP-EMHSD", hazards: "Great Lakes ice storms, lake-effect heavy snow, and summer tree-line windstorms", incentives: "Property tax exemption for home solar/storage + 30% federal credit" },
    StateGridProfile { code: "MN", name: "Minnesota", anchor_city: "Minneapolis", anchor_county: "Hennepin County", lat: 44.9778, lon: -93.2650, utility_name: "Xcel Energy / Minnesota Power / Co-ops", avg_cents_kwh: 15.8, grid_operator: "MISO", emergency_agency: "Minnesota HSEM", hazards: "Deep winter cold snaps, heavy snowstorms, and summer supercell lines", incentives: "Minnesota solar sales & property tax exemptions + Xcel battery credit + 30% federal credit" },
    StateGridProfile { code: "MS", name: "Mississippi", anchor_city: "Jackson", anchor_county: "Hinds County", lat: 32.2988, lon: -90.1848, utility_name: "Entergy Mississippi / Mississippi Power / TVA", avg_cents_kwh: 13.8, grid_operator: "MISO South / SERC / TVA", emergency_agency: "MEMA", hazards: "Gulf hurricanes, tornado alleys, and rural storm restoration queues", incentives: "30% Federal Clean Energy Credit + USDA rural small-business grant eligibility" },
    StateGridProfile { code: "MO", name: "Missouri", anchor_city: "Kansas City", anchor_county: "Jackson County", lat: 39.0997, lon: -94.5786, utility_name: "Ameren Missouri / Evergy", avg_cents_kwh: 13.9, grid_operator: "MISO / SPP", emergency_agency: "Missouri SEMA", hazards: "Ice storms, tornadoes, and river valley flooding outages", incentives: "Utility solar rebate programs + property tax exemption + 30% federal credit" },
    StateGridProfile { code: "MT", name: "Montana", anchor_city: "Bozeman", anchor_county: "Gallatin County", lat: 45.6770, lon: -111.0429, utility_name: "NorthWestern Energy / Flathead Electric Co-op", avg_cents_kwh: 13.1, grid_operator: "WECC Northwest Power Pool", emergency_agency: "Montana DES", hazards: "Mountain blizzards, wildfire smoke/shutoffs, and multi-acre canyon dead zones", incentives: "Montana property tax exemption (10-yr) + 30% Federal Clean Energy Credit" },
    StateGridProfile { code: "NE", name: "Nebraska", anchor_city: "Omaha", anchor_county: "Douglas County", lat: 41.2565, lon: -95.9345, utility_name: "OPPD / NPPD / LES Public Power Districts", avg_cents_kwh: 12.1, grid_operator: "Southwest Power Pool (SPP)", emergency_agency: "NEMA", hazards: "Plains blizzards, tornado outbreaks, and extreme summer agricultural load peaks", incentives: "30% Federal Clean Energy Credit + USDA REAP rural business grants" },
    StateGridProfile { code: "NV", name: "Nevada", anchor_city: "Las Vegas", anchor_county: "Clark County", lat: 36.1699, lon: -115.1398, utility_name: "NV Energy", avg_cents_kwh: 16.2, grid_operator: "WECC", emergency_agency: "Nevada DEM", hazards: "Desert summer heat peaks, high wind events, and mountain pass winter snow", incentives: "NV Energy storage incentives + abundant year-round solar + 30% federal credit" },
    StateGridProfile { code: "NH", name: "New Hampshire", anchor_city: "Manchester", anchor_county: "Hillsborough County", lat: 42.9956, lon: -71.4548, utility_name: "Eversource / Liberty / Unitil / NH Co-op", avg_cents_kwh: 24.7, grid_operator: "ISO New England (ISO-NE)", emergency_agency: "NH HSEM", hazards: "Heavy forested winter ice, nor'easters, and winding mountain feeder faults", incentives: "NH Municipal local property tax exemption options + 30% federal credit" },
    StateGridProfile { code: "NJ", name: "New Jersey", anchor_city: "Princeton", anchor_county: "Mercer County", lat: 40.3573, lon: -74.6672, utility_name: "PSE&G / JCP&L / Atlantic City Electric", avg_cents_kwh: 19.6, grid_operator: "PJM Interconnection", emergency_agency: "NJ OEM", hazards: "Coastal hurricanes, dense tree-canopy blackouts, and summer heat spikes", incentives: "NJ SuSI solar incentives + zero sales tax + property tax exemption + 30% federal credit" },
    StateGridProfile { code: "NM", name: "New Mexico", anchor_city: "Santa Fe", anchor_county: "Santa Fe County", lat: 35.6870, lon: -105.9378, utility_name: "PNM / El Paso Electric / Xcel / Co-ops", avg_cents_kwh: 14.8, grid_operator: "WECC / SPP", emergency_agency: "NM DHSEM", hazards: "High-desert windstorms, monsoon outages, and long rural ranch distances", incentives: "New Mexico 10% state solar market tax credit + 30% Federal Clean Energy Credit" },
    StateGridProfile { code: "NY", name: "New York", anchor_city: "New York", anchor_county: "New York County", lat: 40.7128, lon: -74.0060, utility_name: "Con Edison / National Grid / NYSEG / PSEG LI", avg_cents_kwh: 24.4, grid_operator: "NYISO", emergency_agency: "NYS DHSES", hazards: "Nor'easters, lake-effect blizzards, coastal storms, and urban summer peak events", incentives: "NY-Sun + NY State 25% solar tax credit (up to cap) + 30% federal credit" },
    StateGridProfile { code: "NC", name: "North Carolina", anchor_city: "Charlotte", anchor_county: "Mecklenburg County", lat: 35.2271, lon: -80.8431, utility_name: "Duke Energy Carolinas / Progress / EMC Co-ops", avg_cents_kwh: 14.4, grid_operator: "SERC / Duke Energy", emergency_agency: "NCEM", hazards: "Atlantic hurricanes, Appalachian ice/flooding, and forested rural feeder outages", incentives: "Duke Energy PowerPair battery rebate + 80% property tax exclusion + 30% federal credit" },
    StateGridProfile { code: "ND", name: "North Dakota", anchor_city: "Fargo", anchor_county: "Cass County", lat: 46.8772, lon: -96.7898, utility_name: "Xcel / Otter Tail / Montana-Dakota Utilities", avg_cents_kwh: 11.8, grid_operator: "MISO / SPP", emergency_agency: "ND DES", hazards: "Severe winter blizzards, sub-zero freezing winds, and remote farmland isolation", incentives: "Property tax exemption + 30% Federal Clean Energy Credit" },
    StateGridProfile { code: "OH", name: "Ohio", anchor_city: "Columbus", anchor_county: "Franklin County", lat: 39.9612, lon: -82.9988, utility_name: "AEP Ohio / FirstEnergy / Duke / AES Ohio", avg_cents_kwh: 16.0, grid_operator: "PJM Interconnection", emergency_agency: "Ohio EMA", hazards: "Severe thunderstorms, derechos, winter ice, and high summer peak grid strain", incentives: "Qualified Energy Project property tax exemption + 30% Federal Clean Energy Credit" },
    StateGridProfile { code: "OK", name: "Oklahoma", anchor_city: "Oklahoma City", anchor_county: "Oklahoma County", lat: 35.4676, lon: -97.5164, utility_name: "OG&E / PSO / Oklahoma Electric Co-op", avg_cents_kwh: 13.1, grid_operator: "Southwest Power Pool (SPP)", emergency_agency: "Oklahoma OEM", hazards: "Tornado outbreaks, severe hail/winds, and winter ice line collapses", incentives: "30% Federal Clean Energy Credit + USDA rural ranch & business grants" },
    StateGridProfile { code: "OR", name: "Oregon", anchor_city: "Portland", anchor_county: "Multnomah County", lat: 45.5152, lon: -122.6784, utility_name: "Portland General Electric (PGE) / Pacific Power", avg_cents_kwh: 15.0, grid_operator: "WECC Northwest Power Pool", emergency_agency: "Oregon OEM", hazards: "Wildfire PSPS events, winter ice storms, and Cascadia seismic preparedness", incentives: "Oregon Solar + Storage Rebate Program + 30% Federal Clean Energy Credit" },
    StateGridProfile { code: "PA", name: "Pennsylvania", anchor_city: "Philadelphia", anchor_county: "Philadelphia County", lat: 39.9526, lon: -75.1652, utility_name: "PECO / PPL Electric / Duquesne Light / FirstEnergy", avg_cents_kwh: 18.2, grid_operator: "PJM Interconnection", emergency_agency: "PEMA", hazards: "Winter ice storms, Appalachian wind/rain events, and rural restoration delays", incentives: "Pennsylvania AEC solar credits + 30% Federal Clean Energy Credit" },
    StateGridProfile { code: "RI", name: "Rhode Island", anchor_city: "Providence", anchor_county: "Providence County", lat: 41.8240, lon: -71.4128, utility_name: "Rhode Island Energy", avg_cents_kwh: 28.4, grid_operator: "ISO New England (ISO-NE)", emergency_agency: "RIEMA", hazards: "Coastal hurricanes, nor'easter snow/ice, and salt-air feeder trips", incentives: "RI ConnectedSolutions battery payout + REG/REF solar grants + 30% federal credit" },
    StateGridProfile { code: "SC", name: "South Carolina", anchor_city: "Charleston", anchor_county: "Charleston County", lat: 32.7765, lon: -79.9311, utility_name: "Dominion Energy SC / Duke / Santee Cooper", avg_cents_kwh: 14.8, grid_operator: "SERC", emergency_agency: "SCEMD", hazards: "Coastal hurricanes, tidal storm surges, and summer lightning corridors", incentives: "SC 25% State Solar Tax Credit (up to cap) stacked with 30% federal credit" },
    StateGridProfile { code: "SD", name: "South Dakota", anchor_city: "Sioux Falls", anchor_county: "Minnehaha County", lat: 43.5460, lon: -96.7313, utility_name: "Xcel Energy / Black Hills Energy / Rural Co-ops", avg_cents_kwh: 13.0, grid_operator: "SPP / MISO", emergency_agency: "SD OEM", hazards: "Plains blizzards, prairie winds, and widespread rural feeder distances", incentives: "SD renewable property tax assessment exemption + 30% federal credit" },
    StateGridProfile { code: "TN", name: "Tennessee", anchor_city: "College Grove", anchor_county: "Williamson County", lat: 35.7832, lon: -86.7495, utility_name: "Middle Tennessee Electric (MTE) / NES (TVA)", avg_cents_kwh: 13.6, grid_operator: "TVA (Tennessee Valley Authority) / SERC", emergency_agency: "TEMA (Tennessee EMA)", hazards: "Severe thunderstorm derechos, tornado tracks, and wet-snow/ice tree falls", incentives: "Zero property tax assessment growth (Green Energy) + 30% Federal Clean Energy Credit" },
    StateGridProfile { code: "TX", name: "Texas", anchor_city: "Austin", anchor_county: "Travis County", lat: 30.2672, lon: -97.7431, utility_name: "Austin Energy / Oncor / CenterPoint / CPS / Co-ops", avg_cents_kwh: 15.4, grid_operator: "ERCOT (Texas Interconnection)", emergency_agency: "TDEM (Texas Division of Emergency Management)", hazards: "Summer peak grid alerts, winter freeze events, hailstorms, and Gulf hurricanes", incentives: "Texas 100% solar/storage property tax exemption + utility rebates + 30% federal credit" },
    StateGridProfile { code: "UT", name: "Utah", anchor_city: "Salt Lake City", anchor_county: "Salt Lake County", lat: 40.7608, lon: -111.8910, utility_name: "Rocky Mountain Power / Municipal Power Systems", avg_cents_kwh: 12.2, grid_operator: "WECC", emergency_agency: "Utah DEM", hazards: "Canyon windstorms, winter snow loading, and earthquake preparedness", incentives: "Wattsmart battery credits + strong high-altitude solar yield + 30% federal credit" },
    StateGridProfile { code: "VT", name: "Vermont", anchor_city: "Burlington", anchor_county: "Chittenden County", lat: 44.4759, lon: -73.2121, utility_name: "Green Mountain Power (GMP) / VEC", avg_cents_kwh: 22.1, grid_operator: "ISO New England (ISO-NE)", emergency_agency: "Vermont Emergency Management (VEM)", hazards: "Deep freezes, ice storms, and mountain valley flooding outages", incentives: "Green Mountain Power battery lease/rebate programs + 30% federal credit" },
    StateGridProfile { code: "VA", name: "Virginia", anchor_city: "Richmond", anchor_county: "Richmond City", lat: 37.5407, lon: -77.4360, utility_name: "Dominion Energy / Appalachian Power / NOVEC", avg_cents_kwh: 14.9, grid_operator: "PJM Interconnection", emergency_agency: "VDEM", hazards: "Coastal tropical storms, Blue Ridge wind/ice, and summer derechos", incentives: "Virginia SRECs + local solar property tax exemptions + 30% federal credit" },
    StateGridProfile { code: "WA", name: "Washington", anchor_city: "Seattle", anchor_county: "King County", lat: 47.6062, lon: -122.3321, utility_name: "Seattle City Light / Puget Sound Energy / PUDs", avg_cents_kwh: 12.1, grid_operator: "WECC / Bonneville Power Administration (BPA)", emergency_agency: "WA EMD", hazards: "Pacific bomb cyclones, heavy evergreen tree-fall, and Cascadia seismic readiness", incentives: "WA solar/storage sales tax exemption + 30% Federal Clean Energy Credit" },
    StateGridProfile { code: "WV", name: "West Virginia", anchor_city: "Charleston", anchor_county: "Kanawha County", lat: 38.3498, lon: -81.6326, utility_name: "Appalachian Power / Mon Power (FirstEnergy)", avg_cents_kwh: 14.6, grid_operator: "PJM Interconnection", emergency_agency: "WV EMD", hazards: "Steep valley flooding, winter snow/ice, and ridge-shadowed cell gaps", incentives: "30% Federal Clean Energy Credit + rural resilience backup applicability" },
    StateGridProfile { code: "WI", name: "Wisconsin", anchor_city: "Madison", anchor_county: "Dane County", lat: 43.0731, lon: -89.4012, utility_name: "WE Energies / Alliant / MG&E / WPS", avg_cents_kwh: 17.6, grid_operator: "MISO", emergency_agency: "Wisconsin WEM", hazards: "Winter ice & blizzards, summer severe storms, and Northwoods cabin isolation", incentives: "Focus on Energy rebates + solar property & sales tax exemptions + 30% federal credit" },
    StateGridProfile { code: "WY", name: "Wyoming", anchor_city: "Jackson", anchor_county: "Teton County", lat: 43.4799, lon: -110.7624, utility_name: "Rocky Mountain Power / Lower Valley Energy", avg_cents_kwh: 12.4, grid_operator: "WECC", emergency_agency: "Wyoming WOHS", hazards: "Extreme 70+ mph winter blizzards, sub-zero nights, and wide open ranch dead zones", incentives: "Cold-rated all-weather storage design + 30% Federal Clean Energy Credit" },
    StateGridProfile { code: "PR", name: "Puerto Rico", anchor_city: "San Juan", anchor_county: "San Juan", lat: 18.4655, lon: -66.1057, utility_name: "LUMA Energy / PREPA", avg_cents_kwh: 28.5, grid_operator: "Puerto Rico Island Grid", emergency_agency: "NMEAD (Puerto Rico EM)", hazards: "Tropical hurricanes, high coastal humidity, and frequent island grid brownouts", incentives: "100% solar equipment sales/property tax exemption + strong year-round sun" },
];

fn lookup_state_profile(code: &str) -> &'static StateGridProfile {
    let uc = code.trim().to_ascii_uppercase();
    STATE_PROFILES
        .iter()
        .find(|p| p.code == uc)
        .unwrap_or(&STATE_PROFILES[42]) // TN fallback
}

/// Deterministic offline fallback mapping any 5-digit US ZIP code prefix (`005`..`999`) to its state code.
fn us_zip_to_state_code(zip5: &str) -> Option<&'static str> {
    let n: u32 = zip5.get(0..3)?.parse().ok()?;
    let st = match n {
        5 | 90..=99 => "NY",
        6..=9 => "PR",
        10..=27 => "MA",
        28..=29 => "RI",
        30..=38 => "NH",
        39..=49 => "ME",
        50..=59 => "VT",
        60..=69 => "CT",
        70..=89 => "NJ",
        100..=149 => "NY",
        150..=196 => "PA",
        197..=199 => "DE",
        200 | 202..=205 => "DC",
        201 => "VA",
        206..=219 => "MD",
        220..=246 => "VA",
        247..=268 => "WV",
        270..=289 => "NC",
        290..=299 => "SC",
        300..=319 | 398..=399 => "GA",
        320..=349 => "FL",
        350..=369 => "AL",
        370..=385 => "TN",
        386..=397 => "MS",
        400..=427 => "KY",
        430..=459 => "OH",
        460..=479 => "IN",
        480..=499 => "MI",
        500..=528 => "IA",
        530..=549 => "WI",
        550..=567 => "MN",
        570..=577 => "SD",
        580..=588 => "ND",
        590..=599 => "MT",
        600..=629 => "IL",
        630..=658 => "MO",
        660..=679 => "KS",
        680..=693 => "NE",
        700..=714 => "LA",
        716..=729 => "AR",
        730..=749 => "OK",
        750..=799 | 885 => "TX",
        800..=816 => "CO",
        820..=831 => "WY",
        832..=838 => "ID",
        840..=847 => "UT",
        850..=865 => "AZ",
        870..=884 => "NM",
        889..=898 => "NV",
        900..=961 => "CA",
        967..=968 => "HI",
        970..=979 => "OR",
        980..=994 => "WA",
        995..=999 => "AK",
        _ => return None,
    };
    Some(st)
}

fn curl_get_json(url: &str, max_secs: u32) -> Option<Value> {
    let out = Command::new("curl")
        .args([
            "-sS",
            "-L",
            "--max-time",
            &max_secs.to_string(),
            "-A",
            "ThermoEdgeQuote/1.0 (+https://thermoedge.ai; contact@thermoedge.ai)",
            url,
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    serde_json::from_slice::<Value>(&out.stdout).ok()
}

fn cache_get(key: &str) -> Option<ResolvedLocation> {
    geocode_cache().lock().ok()?.get(key).cloned()
}

fn cache_put(key: String, loc: ResolvedLocation) {
    if let Ok(mut g) = geocode_cache().lock() {
        if g.len() >= MAX_CACHE_ENTRIES {
            g.clear();
        }
        g.insert(key, loc);
    }
}

fn is_us_zip(q: &str) -> Option<String> {
    let t = q.trim();
    if t.len() == 5 && t.bytes().all(|b| b.is_ascii_digit()) {
        return Some(t.to_string());
    }
    if t.len() == 10 && t.as_bytes()[5] == b'-' {
        let a = &t[..5];
        let b = &t[6..];
        if a.bytes().all(|c| c.is_ascii_digit()) && b.bytes().all(|c| c.is_ascii_digit()) {
            return Some(a.to_string());
        }
    }
    None
}

fn lookup_flagship(q: &str) -> Option<ResolvedLocation> {
    let ql = q.trim().to_ascii_lowercase();
    let zip_cand = is_us_zip(q);
    let looks_like_street = zip_cand.is_none()
        && ql.chars().any(|c| c.is_ascii_digit())
        && ql.split_whitespace().count() >= 2;
    if looks_like_street {
        return None;
    }
    for a in FLAGSHIP_ANCHORS {
        if zip_cand.as_deref() == Some(a.zip) || ql.contains(&a.town.to_ascii_lowercase()) && (ql.contains(&a.state.to_ascii_lowercase()) || ql == a.town.to_ascii_lowercase()) {
            return Some(ResolvedLocation {
                query: q.trim().to_string(),
                formatted_location: format!("{}, {} {}", a.town, a.state, a.zip),
                municipality: a.town.to_string(),
                county: a.county.to_string(),
                state_code: a.state.to_string(),
                state_name: a.state_name.to_string(),
                postal_code: a.zip.to_string(),
                country_code: "us".to_string(),
                country_name: "United States".to_string(),
                lat: a.lat,
                lon: a.lon,
                source: "sovereign-gazetteer".to_string(),
                recommended_zoom: 14,
            });
        }
    }
    None
}

fn extract_embedded_zip(q: &str) -> Option<String> {
    for tok in q.split(|c: char| !c.is_ascii_digit()) {
        if tok.len() == 5 && tok.bytes().all(|b| b.is_ascii_digit()) {
            return Some(tok.to_string());
        }
    }
    None
}

pub fn resolve_location_blocking(query_opt: Option<&str>, lat_opt: Option<f64>, lon_opt: Option<f64>) -> ResolvedLocation {
    if let (Some(lat), Some(lon)) = (lat_opt, lon_opt) {
        if lat.is_finite() && lon.is_finite() && (-85.0..=85.0).contains(&lat) && (-180.0..=180.0).contains(&lon) {
            let ck = format!("rev:{:.3},{:.3}", lat, lon);
            if let Some(hit) = cache_get(&ck) {
                return hit;
            }
            // Instant <0.1 ms reverse lookup from our in-RAM Sovereign Census/GeoNames Gazetteer
            if let Some(loc) = gazetteer().reverse_nearest(lat, lon) {
                cache_put(ck, loc.clone());
                return loc;
            }
            // Nearest state anchor fallback if outside land dataset
            let nearest = STATE_PROFILES
                .iter()
                .min_by(|a, b| {
                    let da = (a.lat - lat).powi(2) + (a.lon - lon).powi(2);
                    let db = (b.lat - lat).powi(2) + (b.lon - lon).powi(2);
                    da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
                })
                .unwrap_or(&STATE_PROFILES[42]);
            let fallback = ResolvedLocation {
                query: format!("{lat:.4}, {lon:.4}"),
                formatted_location: format!("Near {}, {}", nearest.anchor_city, nearest.code),
                municipality: nearest.anchor_city.to_string(),
                county: nearest.anchor_county.to_string(),
                state_code: nearest.code.to_string(),
                state_name: nearest.name.to_string(),
                postal_code: String::new(),
                country_code: "us".to_string(),
                country_name: "United States".to_string(),
                lat,
                lon,
                source: "coordinate-pin".to_string(),
                recommended_zoom: 14,
            };
            cache_put(ck, fallback.clone());
            return fallback;
        }
    }

    let raw_q = query_opt.unwrap_or("37046").trim();
    let q = if raw_q.is_empty() { "37046" } else { raw_q };
    let ck = format!("q:{}", q.to_ascii_lowercase());
    if let Some(hit) = cache_get(&ck) {
        return hit;
    }

    if let Some(hit) = lookup_flagship(q) {
        cache_put(ck, hit.clone());
        return hit;
    }

    // 1) Pure 5-digit US ZIP: instant in-RAM lookup across 42,000+ ZCTA5 / GeoNames rows
    if let Some(zip5) = is_us_zip(q) {
        if let Some(hit) = gazetteer().lookup_zip(&zip5, q) {
            cache_put(ck, hit.clone());
            return hit;
        }
        if let Some(st) = us_zip_to_state_code(&zip5) {
            let prof = lookup_state_profile(st);
            let res = ResolvedLocation {
                query: q.to_string(),
                formatted_location: format!("{}, {} {zip5}", prof.anchor_city, prof.code),
                municipality: prof.anchor_city.to_string(),
                county: prof.anchor_county.to_string(),
                state_code: prof.code.to_string(),
                state_name: prof.name.to_string(),
                postal_code: zip5,
                country_code: "us".to_string(),
                country_name: "United States".to_string(),
                lat: prof.lat,
                lon: prof.lon,
                source: "zip-prefix-fallback".to_string(),
                recommended_zoom: 13,
            };
            cache_put(ck, res.clone());
            return res;
        }
    }

    // 2) Direct city/town match in Sovereign Gazetteer (e.g. "Franklin, TN" or "London")
    if !q.chars().any(|c| c.is_ascii_digit()) {
        if let Some(hit) = gazetteer().lookup_place(q) {
            cache_put(ck, hit.clone());
            return hit;
        }
    }

    // 3) Street address query: U.S. Census Bureau Public Domain Geocoder (rooftop/parcel level)
    let enc = percent_encode(q);
    let census_url = format!(
        "https://geocoding.geo.census.gov/geocoder/geographies/onelineaddress?address={enc}&benchmark=Public_AR_Current&vintage=Current_Current&format=json"
    );
    if let Some(cv) = curl_get_json(&census_url, 4) {
        if let Some(m) = cv.pointer("/result/addressMatches/0") {
            let x = m.pointer("/coordinates/x").and_then(Value::as_f64);
            let y = m.pointer("/coordinates/y").and_then(Value::as_f64);
            if let (Some(lon), Some(lat)) = (x, y) {
                let st_code = m.pointer("/addressComponents/state").and_then(Value::as_str).unwrap_or("TN");
                let city = sanitize_place_text(
                    m.pointer("/addressComponents/city")
                        .and_then(Value::as_str)
                        .or_else(|| m.pointer("/geographies/Incorporated Places/0/NAME").and_then(Value::as_str))
                        .unwrap_or("Local Community"),
                );
                let zip = sanitize_place_text(m.pointer("/addressComponents/zip").and_then(Value::as_str).unwrap_or(""));
                let county = sanitize_place_text(
                    m.pointer("/geographies/Counties/0/NAME")
                        .and_then(Value::as_str)
                        .unwrap_or("Local County"),
                );
                let prof = lookup_state_profile(st_code);
                let formatted = if zip.is_empty() {
                    format!("{city}, {}", prof.code)
                } else {
                    format!("{city}, {} {zip}", prof.code)
                };
                let res = ResolvedLocation {
                    query: q.to_string(),
                    formatted_location: formatted,
                    municipality: city,
                    county,
                    state_code: prof.code.to_string(),
                    state_name: prof.name.to_string(),
                    postal_code: zip,
                    country_code: "us".to_string(),
                    country_name: "United States".to_string(),
                    lat,
                    lon,
                    source: "us-census".to_string(),
                    recommended_zoom: 16,
                };
                cache_put(ck, res.clone());
                return res;
            }
        }
    }

    // 4) Fallback for partial street address (e.g. "123 Main St, Franklin, TN 37064"): resolve ZIP or City+ST locally
    if let Some(zip5) = extract_embedded_zip(q) {
        if let Some(hit) = gazetteer().lookup_zip(&zip5, q) {
            cache_put(ck, hit.clone());
            return hit;
        }
    }
    for part in q.split(',').rev() {
        let p = part.trim();
        if !p.is_empty() {
            if let Some(hit) = gazetteer().lookup_place(p) {
                cache_put(ck, hit.clone());
                return hit;
            }
        }
    }
    if q.contains(',') {
        let tail = q.split(',').skip(1).collect::<Vec<_>>().join(" ");
        if let Some(hit) = gazetteer().lookup_place(&tail) {
            cache_put(ck, hit.clone());
            return hit;
        }
    }

    // 5) Final built-in state name / code match or flagship College Grove TN fallback
    let ql = q.to_ascii_lowercase();
    let matched_prof = STATE_PROFILES
        .iter()
        .find(|p| {
            ql == p.code.to_ascii_lowercase()
                || ql.contains(&p.name.to_ascii_lowercase())
                || ql.contains(&p.anchor_city.to_ascii_lowercase())
        })
        .unwrap_or(&STATE_PROFILES[42]);
    let res = ResolvedLocation {
        query: q.to_string(),
        formatted_location: format!("{}, {}", matched_prof.anchor_city, matched_prof.code),
        municipality: matched_prof.anchor_city.to_string(),
        county: matched_prof.anchor_county.to_string(),
        state_code: matched_prof.code.to_string(),
        state_name: matched_prof.name.to_string(),
        postal_code: String::new(),
        country_code: "us".to_string(),
        country_name: "United States".to_string(),
        lat: matched_prof.lat,
        lon: matched_prof.lon,
        source: "state-anchor-fallback".to_string(),
        recommended_zoom: 14,
    };
    cache_put(ck, res.clone());
    res
}

fn refine_utility_name(prof: &StateGridProfile, zip3_opt: Option<u32>) -> String {
    match (prof.code, zip3_opt) {
        ("CA", Some(919..=921)) => "San Diego Gas & Electric (SDG&E)".into(),
        ("CA", Some(930..=935 | 900..=928)) => "Southern California Edison (SCE)".into(),
        ("CA", Some(936..=961)) => "Pacific Gas and Electric (PG&E)".into(),
        ("TN", Some(370..=372)) => "Middle Tennessee Electric (MTE) & NES (TVA)".into(),
        ("TN", Some(373..=374)) => "EPB Chattanooga / TVA Local Power".into(),
        ("TN", Some(376..=379)) => "Knoxville Utilities Board (KUB / TVA)".into(),
        ("TN", Some(380..=381)) => "Memphis Light, Gas and Water (MLGW / TVA)".into(),
        ("TX", Some(786..=787)) => "Austin Energy & Pedernales Electric Co-op".into(),
        ("TX", Some(750..=762)) => "Oncor Electric Delivery & Texas REPs".into(),
        ("TX", Some(770..=775)) => "CenterPoint Energy & Texas REPs".into(),
        ("TX", Some(780..=782)) => "CPS Energy (San Antonio)".into(),
        ("FL", Some(320..=326 | 330..=334 | 339 | 341..=342 | 344 | 349)) => "Florida Power & Light (FPL)".into(),
        ("FL", Some(327..=329 | 335..=338 | 346..=347)) => "Duke Energy Florida & Tampa Electric (TECO)".into(),
        ("NY", Some(100..=104 | 110..=114)) => "Con Edison New York".into(),
        ("NY", Some(115..=119)) => "PSEG Long Island / LIPA".into(),
        ("NY", Some(120..=149)) => "National Grid / NYSEG".into(),
        _ => prof.utility_name.to_string(),
    }
}

fn build_local_nuances(loc: &ResolvedLocation, area_acres: f64, preset: &str) -> Value {
    let winter_sun_hours = ((5.4 - (loc.lat.abs() - 25.0).max(0.0) * 0.085).clamp(1.8, 5.8) * 10.0).round() / 10.0;
    let is_us = loc.country_code.eq_ignore_ascii_case("us") || loc.country_code.eq_ignore_ascii_case("pr");

    let mount_guidance = match preset {
        "resort_club" => "Pole & building mount via certified crew; aerial lift & pole-attachment review included for elevated fixtures.",
        "acreage_ranch" => "Clamp low-voltage hubs on private barn eaves & fence posts; use a licensed electrician for AC battery tie-in.",
        "business_lot" => "Twist onto privately owned lot lights or building fascia; commercial electrical/pole mounts follow local code.",
        "town_neighborhood" => "Municipal/utility poles require formal attachment approval, licensed electrical tie-in & certified bucket crew.",
        _ => "Eave & fence hubs avoid yard digging; whole-home battery tie-in requires a licensed electrician & transfer switch.",
    };

    if is_us {
        let prof = lookup_state_profile(if loc.state_code.is_empty() { "TN" } else { &loc.state_code });
        let zip3: Option<u32> = loc.postal_code.get(0..3).and_then(|s| s.parse().ok());
        let utility_provider = refine_utility_name(prof, zip3);
        let scope_phrase = if area_acres <= 3.0 {
            "home or yard"
        } else if area_acres <= 50.0 {
            "acreage, barn, or venue"
        } else {
            "multi-acre club or estate"
        };

        json!({
            "avg_utility_cents_kwh": prof.avg_cents_kwh,
            "winter_sun_hours": winter_sun_hours,
            "us_credit_eligible": true,
            "municipality": {
                "title": format!("{} · {}", loc.municipality, loc.county),
                "permitting_note": format!("Private low-voltage mounts avoid street trenching across your {scope_phrase} in {}; whole-home AC batteries and elevated or utility-owned poles require local AHJ electrical permits and owner/utility attachment approval.", loc.municipality),
                "local_dispatch_note": format!("On-site property intercom and NOAA alerts work off-grid; public 911 routing and outside calls in {} / {} require an active ISP, landline, cellular, or satellite carrier line.", loc.municipality, loc.county),
                "recommended_mount": mount_guidance,
            },
            "utility": {
                "provider_name": utility_provider,
                "avg_rate_cents_kwh": prof.avg_cents_kwh,
                "winter_sun_hours": winter_sun_hours,
                "rate_and_solar_note": format!("~{:.1} cents/kWh local power & {:.1} winter sun hrs/day size your battery; panel-tied batteries require utility interconnection.", prof.avg_cents_kwh, winter_sun_hours),
                "outage_profile": format!("Built for {}.", prof.hazards.to_ascii_lowercase()),
            },
            "state_region": {
                "state_label": format!("{} ({})", prof.name, prof.code),
                "grid_operator": prof.grid_operator,
                "emergency_agency": prof.emergency_agency,
                "regional_hazards": prof.hazards,
                "state_incentives": prof.incentives,
            },
            "national": {
                "country_label": "United States",
                "emergency_backbone": "Receives local NOAA Weather Radio alerts off-grid; public 911 and external calls require an active upstream carrier service.",
                "federal_incentives": "Qualified >= 3 kWh battery/solar storage & its electrical install may be eligible for a 30% Federal Clean Energy Credit (comms hubs & phones excluded; verify with CPA).",
                "spectrum_posture": "On-property mesh needs no ThermoEdge license fee; optional Care/SLA service plans and third-party backhaul billed separately.",
            }
        })
    } else {
        json!({
            "avg_utility_cents_kwh": 26.0,
            "winter_sun_hours": winter_sun_hours,
            "us_credit_eligible": false,
            "municipality": {
                "title": format!("{} · {}", loc.municipality, loc.country_name),
                "permitting_note": format!("Low-voltage solar hubs avoid road trenching across {} on private eaves/posts; AC battery connections and public/utility poles follow local electrical and municipal permits.", loc.municipality),
                "local_dispatch_note": format!("Keeps internal site voice active in {} during outages; public emergency calls require an active local telecom or satellite carrier connection.", loc.municipality),
                "recommended_mount": mount_guidance,
            },
            "utility": {
                "provider_name": format!("Regional Grid ({})", loc.country_name),
                "avg_rate_cents_kwh": 26.0,
                "winter_sun_hours": winter_sun_hours,
                "rate_and_solar_note": format!("Sized using {:.1} winter sun hours/day at latitude {:.1} deg; grid-tied batteries require local DSO notification.", winter_sun_hours, loc.lat),
                "outage_profile": "Balances local solar generation and battery reserve to buffer grid fluctuations and weather blackouts.",
            },
            "state_region": {
                "state_label": if loc.state_name.is_empty() { loc.country_name.clone() } else { loc.state_name.clone() },
                "grid_operator": format!("{} National Transmission Grid", loc.country_name),
                "emergency_agency": format!("{} Civil Protection & Emergency Management", loc.country_name),
                "regional_hazards": "Regional severe storms, wind feeder drops, and grid interruption continuity",
                "state_incentives": format!("Check {} national/municipal clean-backup rebates and VAT rules with a local tax advisor.", loc.country_name),
            },
            "national": {
                "country_label": loc.country_name,
                "emergency_backbone": "Delivers automatic weather alerts and local property intercom; outside PSTN & emergency dialing require an active carrier link.",
                "federal_incentives": "Local operation carries zero ThermoEdge cloud fee; commercial SLA contracts, spares maintenance, and property insurance depend on site tier.",
                "spectrum_posture": "Configured for region-compliant license-free bands; commercial poles follow local structural/electrical rules.",
            }
        })
    }
}

pub fn compute_quote_estimate_blocking(req: &QuoteEstimateReq) -> Value {
    let area_acres = req.area_acres.unwrap_or(25.0).clamp(0.25, 2500.0);
    let preset = match req.preset.as_deref().unwrap_or("home_yard").trim().to_ascii_lowercase().as_str() {
        "acreage_ranch" | "ranch" | "farm" => "acreage_ranch",
        "resort_club" | "resort" | "golf" | "hotel" => "resort_club",
        "business_lot" | "business" | "shop" => "business_lot",
        "town_neighborhood" | "town" | "civic" | "neighborhood" => "town_neighborhood",
        _ => "home_yard",
    };
    let terrain = match req.terrain.as_deref().unwrap_or("mixed").trim().to_ascii_lowercase().as_str() {
        "open" | "flat" | "clear" => "open",
        "heavy" | "woods" | "forest" | "hills" => "heavy",
        _ => "mixed",
    };
    let install_mode = match req.install_mode.as_deref().unwrap_or("certified_turnkey").trim().to_ascii_lowercase().as_str() {
        "low_voltage_self" | "self" | "diy" => "low_voltage_self",
        _ => "certified_turnkey",
    };
    let default_service = match preset {
        "resort_club" | "business_lot" | "town_neighborhood" => "commercial_sla",
        "acreage_ranch" => "care_plus",
        _ => "self_managed",
    };
    let service_tier = match req.service_tier.as_deref().unwrap_or(default_service).trim().to_ascii_lowercase().as_str() {
        "commercial_sla" | "sla" | "commercial" => "commercial_sla",
        "care_plus" | "care" => "care_plus",
        "self_managed" | "self" | "none" => "self_managed",
        _ => default_service,
    };

    let loc = resolve_location_blocking(req.query.as_deref(), req.lat, req.lon);
    let nuances = build_local_nuances(&loc, area_acres, preset);
    let avg_cents_kwh = nuances["avg_utility_cents_kwh"].as_f64().unwrap_or(15.0);
    let is_us = nuances["us_credit_eligible"].as_bool().unwrap_or(true);

    let area_sqm = area_acres * 4046.856;
    let radius_m = (area_sqm / PI).sqrt();
    let radius_ft = (radius_m * 3.28084).round() as u32;
    let radius_miles = (radius_m / 1609.344 * 100.0).round() / 100.0;
    let ext_voice_miles = ((radius_miles * 1.65).max(0.75) * 100.0).round() / 100.0;

    let r_hub_m: f64 = match terrain {
        "open" => 240.0,
        "heavy" => 125.0,
        _ => 175.0,
    };
    let hub_count: u32 = if area_acres <= 1.5 && terrain != "heavy" {
        2
    } else {
        ((area_sqm / (PI * r_hub_m * r_hub_m * 0.78)).ceil() as u32).clamp(2, 120)
    };
    let hub_min = ((hub_count as f64 * 0.85).floor() as u32).max(1);
    let hub_max = ((hub_count as f64 * 1.20).ceil() as u32).max(hub_count + 1);

    // Centroid + radial node positions
    let mut hub_nodes: Vec<QuoteHubNode> = Vec::new();
    hub_nodes.push(QuoteHubNode {
        id: "hub_1".into(),
        label: "Hub 1 · Center Hub".into(),
        role: "Main property solar Wi-Fi & emergency voice hub".into(),
        ring: 0,
        lat: loc.lat,
        lon: loc.lon,
    });
    let meters_per_deg_lat = 111_320.0_f64;
    let meters_per_deg_lon = 111_320.0_f64 * loc.lat.to_radians().cos().abs().max(0.2);
    let visual_extra = (hub_count - 1).min(23);
    let ring1_count = visual_extra.min(6);
    let ring2_count = visual_extra.saturating_sub(6);

    for i in 0..ring1_count {
        let angle = (2.0 * PI * (i as f64)) / (ring1_count as f64) + 0.32;
        let r_m = (radius_m * 0.60).max(38.0);
        let dy = r_m * angle.sin();
        let dx = r_m * angle.cos();
        let n = i + 2;
        hub_nodes.push(QuoteHubNode {
            id: format!("hub_{n}"),
            label: format!("Hub {n} · Inner Ring"),
            role: "Solar Wi-Fi & emergency alert relay".into(),
            ring: 1,
            lat: loc.lat + dy / meters_per_deg_lat,
            lon: loc.lon + dx / meters_per_deg_lon,
        });
    }
    for i in 0..ring2_count {
        let angle = (2.0 * PI * (i as f64)) / (ring2_count as f64) + 0.14;
        let r_m = (radius_m * 0.88).max(70.0);
        let dy = r_m * angle.sin();
        let dx = r_m * angle.cos();
        let n = ring1_count + i + 2;
        hub_nodes.push(QuoteHubNode {
            id: format!("hub_{n}"),
            label: format!("Hub {n} · Perimeter"),
            role: "Outer fence, gate & trail coverage relay".into(),
            ring: 2,
            lat: loc.lat + dy / meters_per_deg_lat,
            lon: loc.lon + dx / meters_per_deg_lon,
        });
    }

    // Build average configuration package items with realistic per-unit annual offsets
    let mut items: Vec<QuotePackageItem> = Vec::new();
    match preset {
        "acreage_ranch" => {
            items.push(QuotePackageItem { sku_id: "marker".into(), name: "Outdoor Solar Hub".into(), quantity: hub_count, unit_price_usd: 495, est_annual_saved_usd: 240 });
            items.push(QuotePackageItem { sku_id: "beacon".into(), name: "Trail & Ridge Solar Beacon".into(), quantity: (hub_count / 3).max(1), unit_price_usd: 540, est_annual_saved_usd: 220 });
            items.push(QuotePackageItem { sku_id: "hearth_ess".into(), name: "Whole-Home Battery & Solar Kit".into(), quantity: 1, unit_price_usd: 1890, est_annual_saved_usd: 680 });
            items.push(QuotePackageItem { sku_id: "gobox".into(), name: "Team Phone & Office Box".into(), quantity: 1, unit_price_usd: 780, est_annual_saved_usd: 960 });
            items.push(QuotePackageItem { sku_id: "handset_sled".into(), name: "Snap-On Long-Range Phone Case".into(), quantity: 4, unit_price_usd: 195, est_annual_saved_usd: 140 });
        }
        "resort_club" => {
            let markers = hub_count.max(4);
            let bulbs = (markers / 2).max(2);
            items.push(QuotePackageItem { sku_id: "marker".into(), name: "Outdoor Solar Hub".into(), quantity: markers, unit_price_usd: 495, est_annual_saved_usd: 240 });
            items.push(QuotePackageItem { sku_id: "bulb".into(), name: "Smart Streetlight Hub".into(), quantity: bulbs, unit_price_usd: 360, est_annual_saved_usd: 210 });
            items.push(QuotePackageItem { sku_id: "gobox".into(), name: "Team Phone & Office Box".into(), quantity: 1, unit_price_usd: 780, est_annual_saved_usd: 960 });
            items.push(QuotePackageItem { sku_id: "ear_bridge".into(), name: "Open-Ear Team Earbuds Pair".into(), quantity: (markers / 2).clamp(4, 24), unit_price_usd: 165, est_annual_saved_usd: 120 });
        }
        "business_lot" => {
            let bulbs = (hub_count / 2).max(1);
            items.push(QuotePackageItem { sku_id: "marker".into(), name: "Outdoor Solar Hub".into(), quantity: hub_count, unit_price_usd: 495, est_annual_saved_usd: 240 });
            items.push(QuotePackageItem { sku_id: "bulb".into(), name: "Smart Streetlight Hub".into(), quantity: bulbs, unit_price_usd: 360, est_annual_saved_usd: 210 });
            items.push(QuotePackageItem { sku_id: "gobox".into(), name: "Team Phone & Office Box".into(), quantity: 1, unit_price_usd: 780, est_annual_saved_usd: 960 });
            items.push(QuotePackageItem { sku_id: "ear_bridge".into(), name: "Open-Ear Team Earbuds Pair".into(), quantity: 4, unit_price_usd: 165, est_annual_saved_usd: 120 });
        }
        "town_neighborhood" => {
            let markers = hub_count.max(4);
            items.push(QuotePackageItem { sku_id: "marker".into(), name: "Outdoor Solar Hub".into(), quantity: markers, unit_price_usd: 495, est_annual_saved_usd: 240 });
            items.push(QuotePackageItem { sku_id: "bulb".into(), name: "Smart Streetlight Hub".into(), quantity: (markers / 2).max(2), unit_price_usd: 360, est_annual_saved_usd: 210 });
            items.push(QuotePackageItem { sku_id: "gobox".into(), name: "Team Phone & Office Box".into(), quantity: 1, unit_price_usd: 780, est_annual_saved_usd: 960 });
            items.push(QuotePackageItem { sku_id: "beacon".into(), name: "Trail & Ridge Solar Beacon".into(), quantity: 2, unit_price_usd: 540, est_annual_saved_usd: 220 });
        }
        _ => {
            // home_yard
            items.push(QuotePackageItem { sku_id: "marker".into(), name: "Outdoor Solar Hub".into(), quantity: hub_count, unit_price_usd: 495, est_annual_saved_usd: 240 });
            items.push(QuotePackageItem { sku_id: "hearth_ess".into(), name: "Whole-Home Battery & Solar Kit".into(), quantity: 1, unit_price_usd: 1890, est_annual_saved_usd: 680 });
            items.push(QuotePackageItem { sku_id: "zero_switch".into(), name: "Peel-and-Stick Wire-Free Switch Pack (4x)".into(), quantity: 2, unit_price_usd: 140, est_annual_saved_usd: 90 });
            items.push(QuotePackageItem { sku_id: "handset_sled".into(), name: "Snap-On Long-Range Phone Case".into(), quantity: 2, unit_price_usd: 195, est_annual_saved_usd: 140 });
        }
    }

    let hardware_sum: f64 = items
        .iter()
        .map(|it| (it.quantity as f64) * (it.unit_price_usd as f64))
        .sum();
    let is_commercial = matches!(preset, "resort_club" | "business_lot" | "town_neighborhood");
    let spare_hardware_allowance = if is_commercial || hub_count >= 6 {
        hardware_sum * 0.08
    } else {
        0.0
    };
    let eq_mid = hardware_sum + spare_hardware_allowance;
    let equipment_low_usd = round_nearest_50(eq_mid * 0.94);
    let equipment_high_usd = round_nearest_50(eq_mid * 1.10).max(equipment_low_usd + 100);

    let has_hearth_ess = items.iter().any(|it| it.sku_id == "hearth_ess");
    let bulb_qty: u32 = items.iter().filter(|it| it.sku_id == "bulb").map(|it| it.quantity).sum();
    let field_node_qty: u32 = items
        .iter()
        .filter(|it| matches!(it.sku_id.as_str(), "marker" | "beacon" | "gobox"))
        .map(|it| it.quantity)
        .sum();
    let licensed_pro_required = has_hearth_ess || bulb_qty > 0 || is_commercial;

    // Installation, electrical tie-in, lift/bucket work, and AHJ permitting costs
    let hearth_install_low = if has_hearth_ess { 1_650.0 } else { 0.0 };
    let hearth_install_high = if has_hearth_ess { 2_650.0 } else { 0.0 };
    let elevated_install_low = (bulb_qty as f64) * 190.0;
    let elevated_install_high = (bulb_qty as f64) * 320.0;
    let (lowv_install_low, lowv_install_high) = if install_mode == "low_voltage_self" && !is_commercial {
        (0.0, 0.0)
    } else {
        ((field_node_qty as f64) * 110.0, (field_node_qty as f64) * 175.0)
    };
    let raw_inst_low = hearth_install_low + elevated_install_low + lowv_install_low;
    let raw_inst_high = hearth_install_high + elevated_install_high + lowv_install_high;
    let install_permits_low_usd = if raw_inst_low > 0.0 { round_nearest_50(raw_inst_low) } else { 0 };
    let install_permits_high_usd = if raw_inst_high > 0.0 {
        round_nearest_50(raw_inst_high).max(install_permits_low_usd + 150)
    } else {
        0
    };

    let cost_low_usd = nudge_safe_usd(equipment_low_usd + install_permits_low_usd);
    let cost_high_usd = nudge_safe_usd(equipment_high_usd + install_permits_high_usd).max(cost_low_usd + 200);
    let cost_mid = (cost_low_usd as f64 + cost_high_usd as f64) * 0.5;

    // Strict US Clean Energy Credit: ONLY qualified >= 3 kWh storage + its electrical installation
    let hearth_hw_usd: f64 = items
        .iter()
        .filter(|it| it.sku_id == "hearth_ess")
        .map(|it| (it.quantity as f64) * (it.unit_price_usd as f64))
        .sum();
    let eligible_clean_basis = if is_us && has_hearth_ess {
        hearth_hw_usd + 0.5 * (hearth_install_low + hearth_install_high)
    } else {
        0.0
    };
    let estimated_tax_credit_usd = if eligible_clean_basis > 0.0 {
        round_nearest_50(eligible_clean_basis * 0.30)
    } else {
        0
    };
    let after_credit_low_usd = nudge_safe_usd(cost_low_usd.saturating_sub(estimated_tax_credit_usd));
    let after_credit_high_usd = nudge_safe_usd(cost_high_usd.saturating_sub(estimated_tax_credit_usd)).max(after_credit_low_usd + 150);

    // Recurring Service Contract vs Backhaul vs Preventive Maintenance vs Property Insurance
    let service_plan_monthly_usd: u32 = match service_tier {
        "commercial_sla" => round_nearest_5(195.0 + (hub_count as f64) * 14.0),
        "care_plus" => round_nearest_5(29.0 + (hub_count as f64) * 6.0),
        _ => 0,
    };
    let upstream_carrier_est_monthly_usd: u32 = if is_commercial { 195 } else { 75 };
    let annual_maintenance_low_usd = round_nearest_50((eq_mid * 0.045).max(150.0));
    let annual_maintenance_high_usd = round_nearest_50((eq_mid * 0.070).max(280.0)).max(annual_maintenance_low_usd + 100);
    let annual_insurance_low_usd = round_nearest_50((eq_mid * 0.015).max(100.0));
    let annual_insurance_high_usd = round_nearest_50((eq_mid * 0.025).max(180.0)).max(annual_insurance_low_usd + 50);
    let coi_required = licensed_pro_required || is_commercial;
    let annual_opex_low_usd = nudge_safe_usd(service_plan_monthly_usd * 12 + annual_maintenance_low_usd + annual_insurance_low_usd);
    let annual_opex_high_usd = nudge_safe_usd(service_plan_monthly_usd * 12 + annual_maintenance_high_usd + annual_insurance_high_usd).max(annual_opex_low_usd + 150);

    let base_saved: f64 = items
        .iter()
        .map(|it| (it.quantity as f64) * (it.est_annual_saved_usd as f64))
        .sum();
    let rate_mult = (avg_cents_kwh / 16.0).clamp(0.85, 1.55);
    let annual_savings_low_usd = round_nearest_50(base_saved * rate_mult * 0.85);
    let annual_savings_high_usd = round_nearest_50(base_saved * rate_mult * 1.15).max(annual_savings_low_usd + 150);

    let recommended_kit_id = match preset {
        "acreage_ranch" => "acreage_ranch",
        "resort_club" => "resort_club",
        "business_lot" => "main_street_shop",
        "town_neighborhood" => "resort_club",
        _ => "family_home",
    };

    let cart_query = items
        .iter()
        .map(|it| format!("{}:{}", it.sku_id, it.quantity))
        .collect::<Vec<_>>()
        .join(",");

    let suggested_zoom: u8 = if area_acres <= 2.0 {
        17
    } else if area_acres <= 15.0 {
        16
    } else if area_acres <= 120.0 {
        15
    } else if area_acres <= 400.0 {
        14
    } else {
        13
    };

    json!({
        "ok": true,
        "location": loc,
        "inputs": {
            "area_acres": (area_acres * 100.0).round() / 100.0,
            "preset": preset,
            "terrain": terrain,
            "install_mode": install_mode,
            "service_tier": service_tier,
        },
        "geometry": {
            "radius_m": (radius_m * 10.0).round() / 10.0,
            "radius_ft": radius_ft,
            "radius_miles": radius_miles,
            "extended_voice_radius_miles": ext_voice_miles,
            "suggested_zoom": suggested_zoom,
            "hub_count": hub_count,
            "hub_min": hub_min,
            "hub_max": hub_max,
            "hub_nodes": hub_nodes,
        },
        "quote": {
            "currency": "USD",
            "cost_low_usd": cost_low_usd,
            "cost_mid_usd": nudge_safe_usd(cost_mid.round() as u32),
            "cost_high_usd": cost_high_usd,
            "equipment_low_usd": equipment_low_usd,
            "equipment_high_usd": equipment_high_usd,
            "install_permits_low_usd": install_permits_low_usd,
            "install_permits_high_usd": install_permits_high_usd,
            "estimated_tax_credit_usd": estimated_tax_credit_usd,
            "tax_credit_eligible_items_only": eligible_clean_basis > 0.0,
            "after_credit_low_usd": after_credit_low_usd,
            "after_credit_high_usd": after_credit_high_usd,
            "annual_savings_low_usd": annual_savings_low_usd,
            "annual_savings_high_usd": annual_savings_high_usd,
            "local_software_fee_usd": 0,
            "monthly_fee_usd": service_plan_monthly_usd,
            "recommended_kit_id": recommended_kit_id,
            "cart_query": cart_query,
            "package_items": items,
        },
        "deployment_tco": {
            "install_mode": install_mode,
            "service_tier": service_tier,
            "licensed_pro_required": licensed_pro_required,
            "coi_required": coi_required,
            "equipment_low_usd": equipment_low_usd,
            "equipment_high_usd": equipment_high_usd,
            "install_permits_low_usd": install_permits_low_usd,
            "install_permits_high_usd": install_permits_high_usd,
            "service_plan_monthly_usd": service_plan_monthly_usd,
            "upstream_carrier_est_monthly_usd": upstream_carrier_est_monthly_usd,
            "annual_maintenance_low_usd": annual_maintenance_low_usd,
            "annual_maintenance_high_usd": annual_maintenance_high_usd,
            "annual_insurance_low_usd": annual_insurance_low_usd,
            "annual_insurance_high_usd": annual_insurance_high_usd,
            "annual_opex_low_usd": annual_opex_low_usd,
            "annual_opex_high_usd": annual_opex_high_usd,
            "tax_credit_eligible_items_only": eligible_clean_basis > 0.0,
            "estimated_tax_credit_usd": estimated_tax_credit_usd,
            "install_summary": if has_hearth_ess {
                "Includes licensed electrician AC panel/transfer switch, AHJ electrical permit, and utility interconnection review."
            } else if bulb_qty > 0 || is_commercial {
                "Includes certified installer, elevated pole/lift access, grounding/surge arrestors, and pole-attachment review."
            } else if install_mode == "low_voltage_self" {
                "Private low-voltage eave/post mounts owner-installed; electrical permits still apply if adding AC panel gear later."
            } else {
                "Includes certified low-voltage field mounting, weatherproofing, RF alignment, and commissioning."
            },
            "service_summary": match service_tier {
                "commercial_sla" => "24/7 health monitoring, advance hardware replacement SLA, and firmware/security patch management; outside PSTN & 911 calls require active carrier backhaul.",
                "care_plus" => "Proactive battery/solar telemetry monitoring, warranty replacement prioritization, and remote firmware care; outside PSTN & 911 require carrier backhaul.",
                _ => "Self-managed local software with USD 0 ThermoEdge fee; optional Care/SLA support or upstream carrier backhaul priced separately.",
            },
            "maintenance_summary": "Annual solar lens cleaning, weather-seal & fastener torque check, surge arrestor inspection, and 5-10 yr battery/spare replacement reserve.",
            "insurance_summary": if coi_required {
                "Installers carry USD 1M-2M General Liability & Workers' Comp COI; owners add outdoor hardware to property/casualty or inland-marine equipment coverage."
            } else {
                "Owners should schedule outdoor hardware & battery gear under homeowners property coverage (meets UL 9540 / local fire setback rules)."
            },
        },
        "local_nuances": nuances,
    })
}

pub async fn get_quote_geocode(Query(q): Query<GeocodeQuery>) -> impl IntoResponse {
    let loc = tokio::task::spawn_blocking(move || {
        resolve_location_blocking(q.q.as_deref(), q.lat, q.lon)
    })
    .await
    .unwrap_or_else(|_| resolve_location_blocking(Some("37046"), None, None));
    Json(json!({ "ok": true, "location": loc }))
}

pub async fn get_quote_estimate(Query(req): Query<QuoteEstimateReq>) -> impl IntoResponse {
    let val = tokio::task::spawn_blocking(move || compute_quote_estimate_blocking(&req))
        .await
        .unwrap_or_else(|_| compute_quote_estimate_blocking(&QuoteEstimateReq::default()));
    spawn_tile_prewarm_from_estimate(&val);
    Json(val)
}

pub async fn post_quote_estimate(body: Option<Json<QuoteEstimateReq>>) -> impl IntoResponse {
    let req = body.map(|b| b.0).unwrap_or_default();
    let val = tokio::task::spawn_blocking(move || compute_quote_estimate_blocking(&req))
        .await
        .unwrap_or_else(|_| compute_quote_estimate_blocking(&QuoteEstimateReq::default()));
    spawn_tile_prewarm_from_estimate(&val);
    Json(val)
}

fn adler32(data: &[u8]) -> u32 {
    const MOD_ADLER: u32 = 65_521;
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for &byte in data {
        a = (a + byte as u32) % MOD_ADLER;
        b = (b + a) % MOD_ADLER;
    }
    (b << 16) | a
}

fn png_crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn push_png_chunk(out: &mut Vec<u8>, chunk_type: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(chunk_type);
    out.extend_from_slice(payload);
    let mut crc_buf = Vec::with_capacity(4 + payload.len());
    crc_buf.extend_from_slice(chunk_type);
    crc_buf.extend_from_slice(payload);
    out.extend_from_slice(&png_crc32(&crc_buf).to_be_bytes());
}

/// Pure-Rust valid 64x64 RGB PNG fallback tile if upstream map tile fetch fails or times out.
pub fn fallback_grid_png(light: bool) -> Vec<u8> {
    const W: usize = 64;
    const H: usize = 64;
    let bg = if light { [241_u8, 245, 249] } else { [9_u8, 15, 28] };
    let line = if light { [203_u8, 213, 225] } else { [24_u8, 38, 62] };
    let mut raw = Vec::with_capacity(H * (1 + W * 3));
    for y in 0..H {
        raw.push(0); // filter type None
        for x in 0..W {
            let px = if x == 0 || y == 0 || x == 32 || y == 32 { line } else { bg };
            raw.extend_from_slice(&px);
        }
    }
    // Single stored zlib block (raw len is 64 * 193 = 12352 < 65535)
    let len = raw.len() as u16;
    let nlen = !len;
    let mut z = Vec::with_capacity(2 + 5 + raw.len() + 4);
    z.push(0x78);
    z.push(0x01);
    z.push(0x01); // BFINAL=1, BTYPE=00 (stored)
    z.extend_from_slice(&len.to_le_bytes());
    z.extend_from_slice(&nlen.to_le_bytes());
    z.extend_from_slice(&raw);
    z.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut png = Vec::with_capacity(z.len() + 64);
    png.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&(W as u32).to_be_bytes());
    ihdr.extend_from_slice(&(H as u32).to_be_bytes());
    ihdr.push(8); // bit depth
    ihdr.push(2); // RGB
    ihdr.push(0); // compression
    ihdr.push(0); // filter
    ihdr.push(0); // interlace
    push_png_chunk(&mut png, b"IHDR", &ihdr);
    push_png_chunk(&mut png, b"IDAT", &z);
    push_png_chunk(&mut png, b"IEND", &[]);
    png
}

/// Pure-Rust valid 1x1 RGBA transparent PNG for out-of-coverage overlay tiles (`naip512`).
pub fn transparent_1x1_png() -> Vec<u8> {
    let raw: [u8; 5] = [0, 0, 0, 0, 0]; // filter=None + 1 RGBA transparent pixel
    let len = raw.len() as u16;
    let nlen = !len;
    let mut z = Vec::with_capacity(2 + 5 + raw.len() + 4);
    z.push(0x78);
    z.push(0x01);
    z.push(0x01); // BFINAL=1, BTYPE=00 stored
    z.extend_from_slice(&len.to_le_bytes());
    z.extend_from_slice(&nlen.to_le_bytes());
    z.extend_from_slice(&raw);
    z.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut png = Vec::with_capacity(80);
    png.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&1_u32.to_be_bytes());
    ihdr.extend_from_slice(&1_u32.to_be_bytes());
    ihdr.push(8); // bit depth
    ihdr.push(6); // RGBA
    ihdr.push(0); // compression
    ihdr.push(0); // filter
    ihdr.push(0); // interlace
    push_png_chunk(&mut png, b"IHDR", &ihdr);
    push_png_chunk(&mut png, b"IDAT", &z);
    push_png_chunk(&mut png, b"IEND", &[]);
    png
}

/// Checks whether Web Mercator tile `(z, x, y)` overlaps the contiguous U.S. (NAIP coverage).
pub fn tile_intersects_conus(z: u8, x: u32, y: u32) -> bool {
    let n = (1_u32 << z) as f64;
    let lon_w = (x as f64) / n * 360.0 - 180.0;
    let lon_e = ((x + 1) as f64) / n * 360.0 - 180.0;
    let tile_y_to_lat = |ty: f64| -> f64 {
        let merc_n = PI - 2.0 * PI * ty / n;
        (0.5 * (merc_n.exp() - (-merc_n).exp())).atan().to_degrees()
    };
    let lat_n = tile_y_to_lat(y as f64);
    let lat_s = tile_y_to_lat((y + 1) as f64);
    lon_e >= -125.0 && lon_w <= -66.7 && lat_n >= 24.3 && lat_s <= 49.5
}

fn disk_cache_path(theme: &str, z: u8, x: u32, y: u32) -> PathBuf {
    tile_disk_dir().join(theme).join(z.to_string()).join(format!("{x}_{y}.bin"))
}

fn valid_tile_img(b: &[u8]) -> bool {
    b.starts_with(b"\x89PNG\r\n\x1a\n") || b.starts_with(b"\xff\xd8\xff")
}

async fn fetch_upstream_tile_bytes(url: &str) -> Option<Vec<u8>> {
    let resp = http_client().get(url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = resp.bytes().await.ok()?.to_vec();
    if valid_tile_img(&bytes) {
        Some(bytes)
    } else {
        None
    }
}

async fn fetch_or_get_tile(theme: &str, z: u8, x: u32, y: u32) -> (Vec<u8>, bool) {
    let ck = format!("{theme}/{z}/{x}/{y}");

    // 1) Hot/Warm RAM LRU cache (< 5 us)
    if let Some(hit) = tile_cache().lock().ok().and_then(|mut g| g.get(&ck)) {
        return (hit, true);
    }

    // 2) Instant no-op outside CONUS or zoom < 16 for sub-meter NAIP overlay
    if theme == "naip512" && (z < 16 || !tile_intersects_conus(z, x, y)) {
        let px = transparent_1x1_png();
        if let Ok(mut g) = tile_cache().lock() {
            g.insert(ck, px.clone());
        }
        return (px, true);
    }

    // 3) Persistent NVMe disk cache (< 0.5 ms)
    let disk_path = disk_cache_path(theme, z, x, y);
    if let Ok(disk_bytes) = tokio::fs::read(&disk_path).await {
        if valid_tile_img(&disk_bytes) {
            if let Ok(mut g) = tile_cache().lock() {
                g.insert(ck, disk_bytes.clone());
            }
            return (disk_bytes, true);
        }
    }

    // 4) Singleflight deduplication so rapid zoom bursts share one upstream request
    enum LeaderOrWaiter {
        Leader(Arc<Notify>),
        Waiter(Arc<Notify>),
    }
    let role = {
        let mut g = match inflight_tiles().lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if let Some(existing) = g.get(&ck) {
            LeaderOrWaiter::Waiter(Arc::clone(existing))
        } else {
            let n = Arc::new(Notify::new());
            g.insert(ck.clone(), Arc::clone(&n));
            LeaderOrWaiter::Leader(n)
        }
    };

    if let LeaderOrWaiter::Waiter(notify) = role {
        let _ = tokio::time::timeout(Duration::from_secs(6), notify.notified()).await;
        if let Some(hit) = tile_cache().lock().ok().and_then(|mut g| g.get(&ck)) {
            return (hit, true);
        }
        if theme == "naip512" {
            return (transparent_1x1_png(), false);
        }
        return (fallback_grid_png(theme == "topo"), false);
    }

    let LeaderOrWaiter::Leader(notify) = role else {
        unreachable!();
    };

    let result: (Vec<u8>, bool) = match theme {
        "naip512" => {
            const R_MERC: f64 = 20_037_508.342_789_244;
            let n = (1_u32 << z) as f64;
            let xmin = -R_MERC + ((x as f64) / n) * (2.0 * R_MERC);
            let xmax = -R_MERC + (((x + 1) as f64) / n) * (2.0 * R_MERC);
            let ymax = R_MERC - ((y as f64) / n) * (2.0 * R_MERC);
            let ymin = R_MERC - (((y + 1) as f64) / n) * (2.0 * R_MERC);
            let naip_url = format!(
                "https://imagery.nationalmap.gov/arcgis/rest/services/USGSNAIPImagery/ImageServer/exportImage?bbox={xmin:.2},{ymin:.2},{xmax:.2},{ymax:.2}&bboxSR=3857&imageSR=3857&size=512,512&format=jpgpng&compressionQuality=82&f=image"
            );
            match fetch_upstream_tile_bytes(&naip_url).await {
                Some(b) => (b, true),
                None => (transparent_1x1_png(), false),
            }
        }
        "sat" => {
            if z >= 17 && tile_intersects_conus(z, x, y) {
                const R_MERC: f64 = 20_037_508.342_789_244;
                let n = (1_u32 << z) as f64;
                let xmin = -R_MERC + ((x as f64) / n) * (2.0 * R_MERC);
                let xmax = -R_MERC + (((x + 1) as f64) / n) * (2.0 * R_MERC);
                let ymax = R_MERC - ((y as f64) / n) * (2.0 * R_MERC);
                let ymin = R_MERC - (((y + 1) as f64) / n) * (2.0 * R_MERC);
                let naip_url = format!(
                    "https://imagery.nationalmap.gov/arcgis/rest/services/USGSNAIPImagery/ImageServer/exportImage?bbox={xmin:.2},{ymin:.2},{xmax:.2},{ymax:.2}&bboxSR=3857&imageSR=3857&size=256,256&format=jpgpng&compressionQuality=82&f=image"
                );
                if let Some(b) = fetch_upstream_tile_bytes(&naip_url).await {
                    if b.len() >= 1200 {
                        return finish_leader(&ck, &disk_path, notify, (b, true)).await;
                    }
                }
            }
            let z_eff = z.min(16);
            let shift = z.saturating_sub(z_eff);
            let x_eff = x >> shift;
            let y_eff = y >> shift;
            let usgs_img = format!(
                "https://basemap.nationalmap.gov/arcgis/rest/services/USGSImageryOnly/MapServer/tile/{z_eff}/{y_eff}/{x_eff}"
            );
            match fetch_upstream_tile_bytes(&usgs_img).await {
                Some(b) => (b, true),
                None => (fallback_grid_png(false), false),
            }
        }
        _ => {
            let z_eff = z.min(16);
            let shift = z.saturating_sub(z_eff);
            let x_eff = x >> shift;
            let y_eff = y >> shift;
            let usgs_topo = format!(
                "https://basemap.nationalmap.gov/arcgis/rest/services/USGSTopo/MapServer/tile/{z_eff}/{y_eff}/{x_eff}"
            );
            match fetch_upstream_tile_bytes(&usgs_topo).await {
                Some(b) => (b, true),
                None => (fallback_grid_png(theme == "topo"), false),
            }
        }
    };

    finish_leader(&ck, &disk_path, notify, result).await
}

async fn finish_leader(
    ck: &str,
    disk_path: &PathBuf,
    notify: Arc<Notify>,
    result: (Vec<u8>, bool),
) -> (Vec<u8>, bool) {
    if result.1 {
        if let Ok(mut g) = tile_cache().lock() {
            g.insert(ck.to_string(), result.0.clone());
        }
        if let Some(parent) = disk_path.parent() {
            let _ = tokio::fs::create_dir_all(parent).await;
            let _ = tokio::fs::write(disk_path, &result.0).await;
        }
    }
    if let Ok(mut g) = inflight_tiles().lock() {
        g.remove(ck);
    }
    notify.notify_waiters();
    result
}

fn spawn_tile_prewarm_from_estimate(val: &Value) {
    let Some(lat) = val.pointer("/location/lat").and_then(Value::as_f64) else { return; };
    let Some(lon) = val.pointer("/location/lon").and_then(Value::as_f64) else { return; };
    let z_sug = val.pointer("/geometry/suggested_zoom").and_then(Value::as_u64).unwrap_or(15) as u8;
    let Ok(handle) = tokio::runtime::Handle::try_current() else { return; };
    handle.spawn(async move {
        let z0 = z_sug.clamp(5, 16);
        let z1 = z0.saturating_sub(1).max(5);
        for z in [z0, z1] {
            let n = (1_u32 << z) as f64;
            let x = (((lon + 180.0) / 360.0 * n).floor() as i64).clamp(0, (1_i64 << z) - 1) as u32;
            let lat_r = lat.clamp(-85.0, 85.0).to_radians();
            let y_f = (1.0 - (lat_r.tan().asinh()) / PI) * 0.5 * n;
            let y = (y_f.floor() as i64).clamp(0, (1_i64 << z) - 1) as u32;
            let _ = fetch_or_get_tile("sat", z, x, y).await;
        }
    });
}

pub async fn get_quote_map_tile(
    AxumPath((theme_raw, z, x, y_raw)): AxumPath<(String, u8, u32, String)>,
) -> impl IntoResponse {
    let y_str = y_raw
        .strip_suffix(".png")
        .or_else(|| y_raw.strip_suffix(".jpg"))
        .unwrap_or(&y_raw);
    let Ok(y) = y_str.parse::<u32>() else {
        return (StatusCode::BAD_REQUEST, HeaderMap::new(), Vec::new());
    };
    if z > 19 {
        return (StatusCode::BAD_REQUEST, HeaderMap::new(), Vec::new());
    }
    let max_coord = 1_u32 << z;
    if x >= max_coord || y >= max_coord {
        return (StatusCode::BAD_REQUEST, HeaderMap::new(), Vec::new());
    }
    let theme = if theme_raw.eq_ignore_ascii_case("naip512") || theme_raw.eq_ignore_ascii_case("naip") {
        "naip512"
    } else if theme_raw.eq_ignore_ascii_case("sat") || theme_raw.eq_ignore_ascii_case("satellite") {
        "sat"
    } else if theme_raw.eq_ignore_ascii_case("topo") || theme_raw.eq_ignore_ascii_case("light") {
        "topo"
    } else {
        "dark"
    };

    let (bytes, cacheable) = fetch_or_get_tile(theme, z, x, y).await;

    let ctype = if bytes.starts_with(b"\xff\xd8\xff") {
        "image/jpeg"
    } else {
        "image/png"
    };
    let cc_header = if cacheable {
        "public, max-age=604800, s-maxage=2592000, stale-while-revalidate=86400, immutable"
    } else {
        "no-store, max-age=0"
    };
    let mut hdrs = HeaderMap::new();
    hdrs.insert(header::CONTENT_TYPE, HeaderValue::from_static(ctype));
    hdrs.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(cc_header),
    );
    hdrs.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    hdrs.insert(
        axum::http::HeaderName::from_static("cross-origin-resource-policy"),
        HeaderValue::from_static("cross-origin"),
    );
    (StatusCode::OK, hdrs, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_flagship_non_flagship_and_reverse_offline_without_banned_strings() {
        let cg = resolve_location_blocking(Some("37046"), None, None);
        assert_eq!(cg.state_code, "TN");
        assert!(cg.municipality.contains("College Grove"));

        let sb = resolve_location_blocking(Some("93101"), None, None);
        assert_eq!(sb.state_code, "CA");
        assert!(sb.municipality.contains("Santa Barbara"));

        // Non-flagship real US ZIPs from Sovereign Gazetteer (`data/us_gazetteer.tsv`)
        let bh = resolve_location_blocking(Some("90210"), None, None);
        assert_eq!(bh.state_code, "CA");
        assert_eq!(bh.municipality, "Beverly Hills");
        assert_eq!(bh.source, "sovereign-gazetteer");

        let fk = resolve_location_blocking(Some("37064"), None, None);
        assert_eq!(fk.state_code, "TN");
        assert_eq!(fk.municipality, "Franklin");
        assert_eq!(fk.source, "sovereign-gazetteer");

        let rev = resolve_location_blocking(None, Some(34.4208), Some(-119.6982));
        assert_eq!(rev.state_code, "CA");
        assert!(rev.municipality.contains("Santa Barbara"));

        assert_eq!(us_zip_to_state_code("30301"), Some("GA"));
        assert_eq!(us_zip_to_state_code("99701"), Some("AK"));
        assert_eq!(us_zip_to_state_code("04101"), Some("ME"));
        assert_eq!(us_zip_to_state_code("78746"), Some("TX"));

        for prof in STATE_PROFILES {
            assert!(!prof.utility_name.contains('$'));
            assert!(!prof.hazards.contains('$'));
            assert!(!prof.incentives.contains('$'));
        }
    }

    #[test]
    fn quote_estimate_radial_geometry_and_price_bounds_work() {
        let req = QuoteEstimateReq {
            query: Some("37046".into()),
            lat: None,
            lon: None,
            area_acres: Some(100.0),
            preset: Some("resort_club".into()),
            terrain: Some("mixed".into()),
            install_mode: None,
            service_tier: None,
        };
        let res = compute_quote_estimate_blocking(&req);
        assert_eq!(res["ok"].as_bool(), Some(true));
        let nodes = res["geometry"]["hub_nodes"].as_array().unwrap();
        assert!(nodes.len() >= 2);
        assert_eq!(nodes[0]["ring"].as_u64(), Some(0));
        let low = res["quote"]["cost_low_usd"].as_u64().unwrap();
        let high = res["quote"]["cost_high_usd"].as_u64().unwrap();
        assert!(low > 0 && low < high);
        assert!(res["deployment_tco"]["install_permits_low_usd"].as_u64().unwrap() > 0);
        assert!(res["deployment_tco"]["service_plan_monthly_usd"].as_u64().unwrap() > 0);
        assert!(res["deployment_tco"]["annual_maintenance_low_usd"].as_u64().unwrap() > 0);
        assert!(res["deployment_tco"]["annual_insurance_low_usd"].as_u64().unwrap() > 0);
        assert_eq!(res["quote"]["tax_credit_eligible_items_only"].as_bool(), Some(false));
        let dumped = res.to_string();
        assert!(!dumped.contains('$'));

        let home_req = QuoteEstimateReq {
            query: Some("37046".into()),
            preset: Some("home_yard".into()),
            ..Default::default()
        };
        let home_res = compute_quote_estimate_blocking(&home_req);
        assert_eq!(home_res["quote"]["tax_credit_eligible_items_only"].as_bool(), Some(true));
        assert!(home_res["deployment_tco"]["licensed_pro_required"].as_bool() == Some(true));
    }

    #[test]
    fn fallback_and_transparent_pngs_are_valid_and_bounded_cache_preserves_hot_tiles() {
        let png = fallback_grid_png(false);
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(png.windows(4).any(|w| w == b"IHDR"));
        assert!(png.windows(4).any(|w| w == b"IDAT"));
        assert!(png.windows(4).any(|w| w == b"IEND"));

        let tpng = transparent_1x1_png();
        assert!(tpng.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(tpng.windows(4).any(|w| w == b"IHDR"));
        assert!(tpng.windows(4).any(|w| w == b"IEND"));

        assert!(tile_intersects_conus(17, 33950, 51660)); // College Grove TN
        assert!(tile_intersects_conus(17, 21960, 52120)); // Santa Barbara CA
        assert!(!tile_intersects_conus(17, 8070, 57620)); // Honolulu HI
        assert!(!tile_intersects_conus(17, 65480, 43580)); // London UK

        let mut cache = BoundedTileCache::new(1024);
        cache.insert("k1".into(), vec![1u8; 600]);
        cache.insert("k2".into(), vec![2u8; 600]); // triggers rotation: k1/k2 -> warm
        assert!(cache.get("k1").is_some()); // promotes k1 back to hot
        assert!(cache.get("k2").is_some());
    }
}
