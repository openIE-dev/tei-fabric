//! Cloud/Sovereign HTTP endpoints for ThermoEdge Zero-Wire Home & Residential Microgrid.

use axum::http::HeaderMap;
use axum::response::IntoResponse;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Serialize)]
pub struct CloudHomeDevice {
    pub id: &'static str,
    pub product_name: &'static str,
    pub family: &'static str,
    pub replaces: &'static str,
    pub recommended_core: &'static str,
    pub compute_tops: f64,
    pub power_source: &'static str,
}

const CLOUD_HOME_DEVICES: &[CloudHomeDevice] = &[
    CloudHomeDevice { id: "hearth_ess", product_name: "ThermoHearth ESS", family: "Power & Microgrid", replaces: "Wall Battery + ATS + Home Server", recommended_core: "te_core_c4_max", compute_tops: 80.0, power_source: "Modular LFP + -40 C LTO + <6.2 ms ATS" },
    CloudHomeDevice { id: "solar_canopy", product_name: "ThermoSolar Array", family: "Power & Microgrid", replaces: "Roof Solar + Microinverter + Comms Box", recommended_core: "te_core_c2_standard", compute_tops: 3.0, power_source: "440 W Bifacial PV + Direct DC MPPT" },
    CloudHomeDevice { id: "tri_gen", product_name: "ThermoGen Tri-Fuel", family: "Power & Microgrid", replaces: "Noisy AC Standby Generator + ATS Box", recommended_core: "te_core_c2_standard", compute_tops: 3.0, power_source: "NG/Propane/Gasoline 48V DC Inverter" },
    CloudHomeDevice { id: "power_strip", product_name: "ThermoStrip & Bank", family: "Power & Microgrid", replaces: "Surge Strip + Desktop UPS + Mesh Pod", recommended_core: "te_core_c3_pro", compute_tops: 18.0, power_source: "1024 Wh Detachable LFP/LTO + 240 W PD" },
    CloudHomeDevice { id: "home_bulb", product_name: "ThermoBulb E26", family: "Zero-Wire Interfaces", replaces: "Recessed Light + Wi-Fi AP + Motion Sensor", recommended_core: "te_core_c2_standard", compute_tops: 3.0, power_source: "E26 Tap + 8-Hr Internal LTO Reserve" },
    CloudHomeDevice { id: "zero_switch", product_name: "ThermoSwitch Zero-Wire", family: "Zero-Wire Interfaces", replaces: "Wired Wall Switch + 3-Way Traveler Romex", recommended_core: "te_core_c0_nano", compute_tops: 0.01, power_source: "220 uJ Kinetic Press + Indoor PV" },
    CloudHomeDevice { id: "thermo_stat", product_name: "ThermoStat Zero-Wire", family: "Zero-Wire Interfaces", replaces: "24 VAC 5-Wire Thermostat + IAQ Sensor", recommended_core: "te_core_c1_micro", compute_tops: 0.25, power_source: "Indoor PV + Thermal dT + 5-Yr LTO" },
    CloudHomeDevice { id: "entry_bell", product_name: "ThermoBell Entry", family: "Zero-Wire Interfaces", replaces: "16 VAC Doorbell + Cloud Video Plan", recommended_core: "te_core_c2_standard", compute_tops: 3.0, power_source: "Solar Trim + 85 Wh -40 C LTO" },
    CloudHomeDevice { id: "fire_sentinel", product_name: "ThermoSafe Alarm", family: "Zero-Wire Interfaces", replaces: "120 V Smoke/CO Loop + 9V Battery Chirps", recommended_core: "te_core_c1_micro", compute_tops: 0.25, power_source: "15-Yr Sealed LTO + Trickle Charge" },
    CloudHomeDevice { id: "load_socket", product_name: "ThermoSocket Relay", family: "Zero-Wire Interfaces", replaces: "Wired Breaker Drop + Standard Outlet", recommended_core: "te_core_c1_micro", compute_tops: 0.25, power_source: "Line-Side AC + <2 ms Series Arc SSR" },
];

#[derive(Debug, Deserialize)]
pub struct CloudHomePlanReq {
    #[serde(default = "def_preset")]
    pub preset: String,
    #[serde(default = "def_sqft")]
    pub sqft: u32,
    #[serde(default = "def_rooms")]
    pub rooms: u32,
    #[serde(default = "def_solar")]
    pub solar_kw: f64,
    #[serde(default = "def_ess")]
    pub ess_kwh: f64,
    #[serde(default = "def_strips")]
    pub strip_banks: u32,
    #[serde(default = "def_trigen")]
    pub include_trigen: bool,
}

fn def_preset() -> String { "single_family_3br".to_string() }
fn def_sqft() -> u32 { 2400 }
fn def_rooms() -> u32 { 8 }
fn def_solar() -> f64 { 8.4 }
fn def_ess() -> f64 { 15.0 }
fn def_strips() -> u32 { 4 }
fn def_trigen() -> bool { true }

impl Default for CloudHomePlanReq {
    fn default() -> Self {
        Self {
            preset: def_preset(),
            sqft: def_sqft(),
            rooms: def_rooms(),
            solar_kw: def_solar(),
            ess_kwh: def_ess(),
            strip_banks: def_strips(),
            include_trigen: def_trigen(),
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct CloudHomeDrillReq {
    #[serde(default)]
    pub preset: String,
    #[serde(default)]
    pub event_kind: String,
}

fn digest_hex(parts: &[&[u8]]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

pub async fn get_home_catalog() -> impl IntoResponse {
    Json(json!({
        "ok": true,
        "count": CLOUD_HOME_DEVICES.len(),
        "families": ["Power & Microgrid", "Zero-Wire Interfaces"],
        "devices": CLOUD_HOME_DEVICES
    }))
}

pub fn build_home_plan_json(req: &CloudHomePlanReq) -> (HeaderMap, Json<serde_json::Value>) {
    let rooms = req.rooms.clamp(2, 48);
    let switches = ((rooms as f64) * 1.6).ceil() as u32;
    let thermostats = ((rooms as f64) / 4.0).ceil().clamp(1.0, 6.0) as u32;
    let alarms = ((rooms as f64) / 2.2).ceil().clamp(2.0, 12.0) as u32;
    let copper_ft_eliminated = switches * 42 + thermostats * 65 + alarms * 48 + 55 + rooms * 38;
    let roughin_saved_usd = (copper_ft_eliminated as f64 * 2.85 + 1600.0).round();
    let ess_usable_kwh = ((req.ess_kwh * 0.92) + (req.strip_banks as f64 * 1.024)).round();
    let outage_autonomy_days = if req.include_trigen { 19.5 } else { 5.5 };
    let receipt = digest_hex(&[req.preset.as_bytes(), &rooms.to_le_bytes(), &req.sqft.to_le_bytes()]);
    let mut headers = HeaderMap::new();
    if let Ok(v) = receipt.parse() {
        headers.insert("x-thermoedge-receipt", v);
    }
    (
        headers,
        Json(json!({
            "ok": true,
            "preset": req.preset,
            "wiring_eliminated": {
                "copper_ft_eliminated": copper_ft_eliminated,
                "roughin_saved_usd": roughin_saved_usd,
            },
            "microgrid": {
                "ess_usable_kwh": ess_usable_kwh,
                "transfer_time_ms": 6.2,
                "outage_autonomy_days": outage_autonomy_days,
            },
            "receipt_sha256": receipt
        })),
    )
}

pub async fn post_home_plan(body: Option<Json<CloudHomePlanReq>>) -> impl IntoResponse {
    let req = body.map(|j| j.0).unwrap_or_default();
    build_home_plan_json(&req)
}

pub async fn post_home_drill(Json(req): Json<CloudHomeDrillReq>) -> impl IntoResponse {
    let kind = req.event_kind.trim().to_ascii_lowercase();
    let (title, latency_ms) = match kind.as_str() {
        "grid_blackout_storm" => ("Severe Grid Blackout & Storm Islanding (<6.2 ms ATS)", 6.2_f64),
        "kitchen_smoke_co" => ("Zero-Wire Dual-Wave Smoke/CO + Stove Arc Interlock", 14.0_f64),
        "front_door_parcel" => ("Zero-Wire Entry Concierge & Temporary Courier Access", 38.0_f64),
        _ => ("Battery-Free Kinetic Switch -> Canopy Light (Breaker & Wi-Fi Router Off)", 1.8_f64),
    };
    let receipt = digest_hex(&[req.preset.as_bytes(), kind.as_bytes()]);
    Json(json!({
        "ok": true,
        "event_kind": kind,
        "title": title,
        "latency_ms": latency_ms,
        "cloud_required": false,
        "grid_offline_survived": true,
        "receipt_sha256": receipt
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;

    #[tokio::test]
    async fn cloud_home_handlers_return_ten_devices_and_drills() {
        let resp = get_home_catalog().await.into_response();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["count"], 10);

        let p_resp = post_home_plan(None).await.into_response();
        assert_eq!(p_resp.status(), StatusCode::OK);
        let pb = axum::body::to_bytes(p_resp.into_body(), 1024 * 1024).await.unwrap();
        let pv: serde_json::Value = serde_json::from_slice(&pb).unwrap();
        assert!(pv["wiring_eliminated"]["copper_ft_eliminated"].as_u64().unwrap() > 400);

        let d_resp = post_home_drill(Json(CloudHomeDrillReq {
            preset: "single_family_3br".into(),
            event_kind: "kinetic_switch_press".into(),
        })).await.into_response();
        assert_eq!(d_resp.status(), StatusCode::OK);
        let db = axum::body::to_bytes(d_resp.into_body(), 1024 * 1024).await.unwrap();
        let dv: serde_json::Value = serde_json::from_slice(&db).unwrap();
        assert_eq!(dv["cloud_required"], false);
    }
}
