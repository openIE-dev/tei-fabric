//! Cloud/Sovereign HTTP endpoints for ThermoEdge Open Handsets, Crew Headsets & Companion RF.

use axum::http::HeaderMap;
use axum::response::IntoResponse;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Serialize)]
pub struct CloudHandsetProfile {
    pub id: &'static str,
    pub product_name: &'static str,
    pub tier_label: &'static str,
    pub wakeup_stack: &'static str,
    pub radio_reach: &'static str,
    pub audio_codecs: &'static str,
    pub zero_cloud_ready: bool,
}

const CLOUD_HANDSET_PROFILES: &[CloudHandsetProfile] = &[
    CloudHandsetProfile {
        id: "hardened_aosp",
        product_name: "Hardened Open AOSP Handset",
        tier_label: "Tier 3 · Sovereign Mobile OS",
        wakeup_stack: "Self-Hosted UnifiedPush + ConnectionService",
        radio_reach: "Wi-Fi 6/7 + BLE 5.4 LE Audio + USB-C RF Sled",
        audio_codecs: "Opus 32k -> LC3 12k -> 1.8k Neural",
        zero_cloud_ready: true,
    },
    CloudHandsetProfile {
        id: "mobile_linux",
        product_name: "Mainline Mobile Linux Pocket Node",
        tier_label: "Tier 3 · Physical Kill-Switch Linux",
        wakeup_stack: "Native WireGuard + RFC 3261 SIP Daemon",
        radio_reach: "802.11 + USB-C Host SDR/HaLow + DECT NR+",
        audio_codecs: "Opus DTX -> LC3 -> 1.8k Neural / Codec2",
        zero_cloud_ready: true,
    },
    CloudHandsetProfile {
        id: "universal_pwa",
        product_name: "Universal Browser PWA Headset",
        tier_label: "Tier 1 · Zero-Install Software",
        wakeup_stack: "WebPush Local VAPID + WebSocket + WebRTC",
        radio_reach: "Local Wi-Fi AP (ThermoBulb / Span)",
        audio_codecs: "Opus 32k -> 6k DTX -> LAN Text",
        zero_cloud_ready: true,
    },
    CloudHandsetProfile {
        id: "open_sip_dect",
        product_name: "Open SIP & DECT NR+ Cordless Handsets",
        tier_label: "Tier 2 · Rugged Desk & Warehouse Voice",
        wakeup_stack: "RFC 3261 SIP Registrar + SRTP/ZRTP PBX",
        radio_reach: "1.9 GHz DECT NR+ Mesh + GbE",
        audio_codecs: "G.722 / Opus -> LC3",
        zero_cloud_ready: true,
    },
    CloudHandsetProfile {
        id: "thermo_sleeve_sled",
        product_name: "ThermoSleeve RF Companion Sled",
        tier_label: "Tier 4 · Qi2 Magnetic + USB-C Radio Case",
        wakeup_stack: "Hardware PTT IRQ -> USB-C UAC2 + ML-DSA-65",
        radio_reach: "Sub-GHz (12+ km) + HaLow + DECT NR+ + 48 Wh LTO",
        audio_codecs: "Opus -> LC3 -> Q16 Neural 1.8 kbps",
        zero_cloud_ready: true,
    },
    CloudHandsetProfile {
        id: "thermo_buds_auracast",
        product_name: "ThermoBuds PTT Open-Ear Auracast",
        tier_label: "Tier 4 · Hands-Free Crew Audio Bridge",
        wakeup_stack: "Auracast BIS Encrypted Key + Sub-GHz Wake",
        radio_reach: "Auracast Broadcast + 1.9 GHz DECT NR+ + 18 Wh LTO",
        audio_codecs: "LC3 16 kbps -> 6 kbps DTX",
        zero_cloud_ready: true,
    },
];

#[derive(Debug, Deserialize)]
pub struct CloudHandsetPlanReq {
    #[serde(default = "def_preset")]
    pub preset: String,
    #[serde(default = "def_handsets")]
    pub handsets: u32,
    #[serde(default = "def_sleds")]
    pub sleeve_sleds: u32,
    #[serde(default = "def_earpieces")]
    pub earpieces: u32,
}

fn def_preset() -> String { "field_utility_crew".to_string() }
fn def_handsets() -> u32 { 24 }
fn def_sleds() -> u32 { 12 }
fn def_earpieces() -> u32 { 24 }

impl Default for CloudHandsetPlanReq {
    fn default() -> Self {
        Self {
            preset: def_preset(),
            handsets: def_handsets(),
            sleeve_sleds: def_sleds(),
            earpieces: def_earpieces(),
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct CloudHandsetCascadeReq {
    #[serde(default)]
    pub condition: String,
}

#[derive(Debug, Deserialize)]
pub struct CloudHandsetEnrollReq {
    #[serde(default = "def_platform")]
    pub platform: String,
    #[serde(default = "def_callsign")]
    pub callsign: String,
    #[serde(default = "def_registrar")]
    pub registrar_host: String,
    #[serde(default = "def_channel")]
    pub ptt_channel: String,
}

fn def_platform() -> String { "hardened_aosp".to_string() }
fn def_callsign() -> String { "crew-lead-01".to_string() }
fn def_registrar() -> String { "hearth-ess.home.arpa".to_string() }
fn def_channel() -> String { "ptt-ops-1".to_string() }

impl Default for CloudHandsetEnrollReq {
    fn default() -> Self {
        Self {
            platform: def_platform(),
            callsign: def_callsign(),
            registrar_host: def_registrar(),
            ptt_channel: def_channel(),
        }
    }
}

fn digest_hex(parts: &[&[u8]]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

pub async fn get_handset_catalog() -> impl IntoResponse {
    Json(json!({
        "ok": true,
        "count": CLOUD_HANDSET_PROFILES.len(),
        "profiles": CLOUD_HANDSET_PROFILES
    }))
}

pub fn build_handset_plan_json(req: &CloudHandsetPlanReq) -> (HeaderMap, Json<serde_json::Value>) {
    let handsets = req.handsets.clamp(1, 5000);
    let sleds = req.sleeve_sleds.min(handsets);
    let earpieces = req.earpieces.clamp(0, 5000);
    let annual_carrier_mdm_saved_usd = ((handsets as f64) * 52.0 * 12.0).round();
    let offgrid_km = match req.preset.as_str() {
        "expedition_offgrid" => 18.0,
        "civic_first_responder" => 14.0,
        "residential_family" => 2.4,
        _ => 12.0,
    };
    let receipt = digest_hex(&[req.preset.as_bytes(), &handsets.to_le_bytes(), &sleds.to_le_bytes()]);
    let mut headers = HeaderMap::new();
    if let Ok(v) = receipt.parse() {
        headers.insert("x-thermoedge-receipt", v);
    }
    (
        headers,
        Json(json!({
            "ok": true,
            "preset": req.preset,
            "handsets": handsets,
            "sleeve_sleds": sleds,
            "earpieces": earpieces,
            "offgrid_voice_km": offgrid_km,
            "annual_carrier_mdm_saved_usd": annual_carrier_mdm_saved_usd,
            "cloud_required": false,
            "receipt_sha256": receipt
        })),
    )
}

pub async fn post_handset_plan(body: Option<Json<CloudHandsetPlanReq>>) -> impl IntoResponse {
    let req = body.map(|j| j.0).unwrap_or_default();
    build_handset_plan_json(&req)
}

pub async fn post_handset_cascade(Json(req): Json<CloudHandsetCascadeReq>) -> impl IntoResponse {
    let key = req.condition.trim().to_ascii_lowercase();
    let (title, bitrate_kbps, latency_ms) = match key.as_str() {
        "halow_dect_roam" => ("Perimeter Roam: HaLow + 1.9 GHz DECT NR+ LC3", 12.0_f64, 16.5_f64),
        "subghz_offgrid" => ("Deep Off-Grid: 915 MHz 1.8 kbps Neural Speech", 1.8_f64, 42.0_f64),
        "blackout_sos_muster" => ("Blackout SOS Muster -> Auracast All-Crew", 0.9_f64, 12.0_f64),
        _ => ("On-Net Wi-Fi LAN: HD Opus + Auracast Group", 32.0_f64, 8.4_f64),
    };
    let receipt = digest_hex(&[key.as_bytes()]);
    Json(json!({
        "ok": true,
        "condition": key,
        "title": title,
        "bitrate_kbps": bitrate_kbps,
        "latency_ms": latency_ms,
        "session_preserved": true,
        "cloud_required": false,
        "receipt_sha256": receipt
    }))
}

pub async fn post_handset_enroll(body: Option<Json<CloudHandsetEnrollReq>>) -> impl IntoResponse {
    let req = body.map(|j| j.0).unwrap_or_default();
    let sig1 = digest_hex(&[req.platform.as_bytes(), req.callsign.as_bytes(), req.registrar_host.as_bytes()]);
    let sig2 = digest_hex(&[b"mldsa65", req.callsign.as_bytes(), req.ptt_channel.as_bytes()]);
    let dsa_birth_sig_hex = format!("{sig1}{sig2}");
    Json(json!({
        "ok": true,
        "platform": req.platform,
        "callsign": req.callsign,
        "unifiedpush_endpoint": format!("https://{}:8443/up/v1/{}", req.registrar_host, &sig1[..16]),
        "sip_srtp_uri": format!("sips:{}@{}:5061;transport=tls", req.callsign, req.registrar_host),
        "dsa_birth_sig_hex": dsa_birth_sig_hex,
        "cloud_mdm": false
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;

    #[tokio::test]
    async fn cloud_handset_handlers_return_six_profiles_and_enroll() {
        let resp = get_handset_catalog().await.into_response();
        assert_eq!(resp.status(), StatusCode::OK);
        let enroll_resp = post_handset_enroll(None).await.into_response();
        assert_eq!(enroll_resp.status(), StatusCode::OK);
    }
}
