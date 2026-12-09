//! Public Paywall-Free Multi-Device Showcase, "If You Implement" Value Discovery & XR Scene API.

use axum::extract::Query;
use axum::http::HeaderMap;
use axum::response::IntoResponse;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize)]
pub struct CloudShowcasePlatform {
    pub id: &'static str,
    pub os_label: &'static str,
    pub product_name: &'static str,
    pub xr_mode: &'static str,
    pub paywall_free: bool,
    pub headline: &'static str,
}

const PLATFORMS: &[CloudShowcasePlatform] = &[
    CloudShowcasePlatform {
        id: "ios_iphone",
        os_label: "iOS 18+ (iPhone)",
        product_name: "ThermoEdge Pocket Field & AR",
        xr_mode: "immersive-ar",
        paywall_free: true,
        headline: "Walk any hotel hallway, golf cart path, or vehicle bay with iPhone LiDAR + UWB to clamp virtual pods in AR and inspect live SoC and USD savings.",
    },
    CloudShowcasePlatform {
        id: "ipados_tablet",
        os_label: "iPadOS 18+ (iPad)",
        product_name: "ThermoEdge Tabletop Property Twin",
        xr_mode: "inline-split",
        paywall_free: true,
        headline: "Hand an iPad across a GM, utility CFO, or fleet VP desk: sketch the estate or depot polygon, watch the 'If You Implement' ledger calculate live, and preview corridor RF heatmaps.",
    },
    CloudShowcasePlatform {
        id: "android_mobile",
        os_label: "Android 14+ & Open AOSP",
        product_name: "ThermoEdge Open Mobile & RF Scanner",
        xr_mode: "immersive-ar",
        paywall_free: true,
        headline: "Zero store or carrier lock-in: connect ThermoSleeve via USB-C to scan Sub-GHz, HaLow, and DECT NR+ links while calculating live on-site OpEx savings.",
    },
    CloudShowcasePlatform {
        id: "visionos_spatial",
        os_label: "visionOS 2+ (Spatial Computer)",
        product_name: "ThermoEdge Spatial Executive Twin",
        xr_mode: "immersive-vr",
        paywall_free: true,
        headline: "Stand around a volumetric 3D hotel, golf resort, or robotaxi depot suspended in the room and pinch any asset to inspect cashflow impact.",
    },
    CloudShowcasePlatform {
        id: "quest3_horizon",
        os_label: "Horizon OS (Meta Quest 3)",
        product_name: "ThermoEdge Passthrough Field & Depot MR",
        xr_mode: "immersive-ar",
        paywall_free: true,
        headline: "Step into a mechanical room, cart barn, or charging bay in Quest 3 full-color passthrough with 1:1 hardware anchors and floating ROI scoreboards.",
    },
];

#[derive(Debug, Clone, Serialize)]
pub struct CloudShowcaseEcosystem {
    pub id: &'static str,
    pub label: &'static str,
    pub unit_label: &'static str,
    pub default_units: u32,
    pub global_footprint_note: &'static str,
}

const ECOSYSTEMS: &[CloudShowcaseEcosystem] = &[
    CloudShowcaseEcosystem {
        id: "hotel_resort",
        label: "Hotels & Resorts",
        unit_label: "guestrooms",
        default_units: 400,
        global_footprint_note: "~190,000+ global properties · ~23.7M guestrooms · ~USD 55B+ annual energy & IT/telecom bleed",
    },
    CloudShowcaseEcosystem {
        id: "golf_course",
        label: "Golf Courses & Turf",
        unit_label: "18-hole courses",
        default_units: 3,
        global_footprint_note: "38,081 world courses (206 countries) · ~2.8M fleet carts · USD 300K–1M typical fairway trenching avoided",
    },
    CloudShowcaseEcosystem {
        id: "driverless_av",
        label: "Driverless & Robotaxis",
        unit_label: "autonomous vehicles",
        default_units: 250,
        global_footprint_note: "5–25 TB/day raw sensor logs per L4 vehicle · USD 18K–26K/veh/yr cellular, teleops, RTK & cloud ingest bleed",
    },
    CloudShowcaseEcosystem {
        id: "mobility_ridehail",
        label: "Ride-Hail & Mobility Fleets",
        unit_label: "fleet vehicles",
        default_units: 1000,
        global_footprint_note: "20M+ active global vehicles · 40M+ daily trips · USD 90–130/veh/mo telematics/dashcam SIMs + curb dwell losses",
    },
    CloudShowcaseEcosystem {
        id: "electric_utility",
        label: "Electric Utilities & Co-ops",
        unit_label: "poles & vaults",
        default_units: 500,
        global_footprint_note: "~180M US distribution poles · 0-Amp PSPS outage survival · Owned CapEx earns regulated ~10% ROE",
    },
    CloudShowcaseEcosystem {
        id: "zero_wire_community",
        label: "Zero-Wire Communities",
        unit_label: "homes",
        default_units: 200,
        global_footprint_note: "Zero switch-leg Romex trenching · Whole-home LTO/LFP ThermoHearth ESS + Solar + Tri-Gen microgrid",
    },
    CloudShowcaseEcosystem {
        id: "sovereign_enterprise",
        label: "Enterprise & Crew Handsets",
        unit_label: "crew seats",
        default_units: 300,
        global_footprint_note: "Zero-cloud team chat, HD video, BYOC voice switchboard, and open handset ThermoSleeve + Auracast headsets",
    },
    CloudShowcaseEcosystem {
        id: "highway_rail_corridor",
        label: "Highways & Freight Rail",
        unit_label: "corridor km",
        default_units: 250,
        global_footprint_note: "462,309 arterial highway miles + 323,492 allied rail nodes + 1,564 port/cable doors",
    },
];

#[derive(Debug, Deserialize)]
pub struct CloudImplementReq {
    #[serde(default = "def_eco")]
    pub ecosystem: String,
    #[serde(default = "def_units")]
    pub units: u32,
    #[serde(default = "def_colease")]
    pub include_colease: bool,
}

fn def_eco() -> String { "hotel_resort".to_string() }
fn def_units() -> u32 { 400 }
fn def_colease() -> bool { true }

impl Default for CloudImplementReq {
    fn default() -> Self {
        Self {
            ecosystem: def_eco(),
            units: def_units(),
            include_colease: def_colease(),
        }
    }
}

fn sha_hex(parts: &[&[u8]]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

pub fn compute_cloud_implement(req: &CloudImplementReq) -> serde_json::Value {
    let key = req.ecosystem.trim().to_ascii_lowercase();
    let u = req.units.max(1);
    let uf = u as f64;
    let (eco, legacy, opex, capex, colease) = match key.as_str() {
        "golf_course" => {
            let carts = (u * 76) as f64;
            (
                "golf_course",
                uf * (55_000.0 + 9_600.0 + 28_400.0 + 32_000.0) + carts * 38.0 * 12.0,
                uf * (2_400.0 + 750.0 + 11_500.0) + carts * 18.0,
                uf * 46_000.0,
                if req.include_colease { uf * 18_500.0 } else { 0.0 },
            )
        }
        "driverless_av" => (
            "driverless_av",
            uf * 21_900.0,
            uf * 3_730.0,
            uf * 1_190.0,
            if req.include_colease { uf * 1_450.0 } else { 0.0 },
        ),
        "mobility_ridehail" => (
            "mobility_ridehail",
            uf * 3_444.0,
            uf * 915.0,
            uf * 495.0,
            if req.include_colease { uf * 240.0 } else { 0.0 },
        ),
        "electric_utility" => (
            "electric_utility",
            uf * 1_240.0,
            uf * 145.0,
            uf * 628.0,
            if req.include_colease { uf * 165.0 } else { 0.0 },
        ),
        "zero_wire_community" => (
            "zero_wire_community",
            uf * 3_430.0,
            uf * 885.0,
            uf * 6_200.0,
            if req.include_colease { uf * 290.0 } else { 0.0 },
        ),
        "sovereign_enterprise" => (
            "sovereign_enterprise",
            uf * 1_404.0,
            uf * 150.0,
            uf * 508.0,
            if req.include_colease { uf * 110.0 } else { 0.0 },
        ),
        "highway_rail_corridor" => (
            "highway_rail_corridor",
            uf * 14_300.0,
            uf * 470.0,
            uf * 440.0,
            if req.include_colease { uf * 195.0 } else { 0.0 },
        ),
        _ => (
            "hotel_resort",
            uf * 4_750.0,
            uf * 1_908.0,
            uf * 848.0,
            if req.include_colease { uf * 380.0 } else { 0.0 },
        ),
    };
    let savings = (legacy - opex).max(0.0);
    let net = savings + colease;
    let payback = if net > 0.0 {
        ((capex / net) * 12.0 * 10.0).round() / 10.0
    } else {
        120.0
    };
    let receipt = sha_hex(&[eco.as_bytes(), &u.to_le_bytes()]);
    json!({
        "ok": true,
        "paywall_free": true,
        "ecosystem": eco,
        "units": u,
        "include_colease": req.include_colease,
        "legacy_annual_bleed_usd": legacy.round(),
        "thermo_annual_opex_usd": opex.round(),
        "thermo_upfront_capex_usd": capex.round(),
        "annual_gross_savings_usd": savings.round(),
        "new_colease_revenue_usd": colease.round(),
        "annual_net_value_usd": net.round(),
        "ten_year_net_value_usd": (net * 10.0 - capex).round(),
        "payback_months": payback,
        "receipt_sha256": receipt
    })
}

pub async fn get_showcase_platforms() -> impl IntoResponse {
    Json(json!({
        "ok": true,
        "paywall_free": true,
        "count": PLATFORMS.len(),
        "platforms": PLATFORMS
    }))
}

pub async fn get_showcase_ecosystems() -> impl IntoResponse {
    Json(json!({
        "ok": true,
        "paywall_free": true,
        "count": ECOSYSTEMS.len(),
        "ecosystems": ECOSYSTEMS
    }))
}

pub async fn post_showcase_implement(body: Option<Json<CloudImplementReq>>) -> impl IntoResponse {
    let req = body.map(|j| j.0).unwrap_or_default();
    let payload = compute_cloud_implement(&req);
    let mut headers = HeaderMap::new();
    if let Some(rc) = payload["receipt_sha256"].as_str().and_then(|s| s.parse().ok()) {
        headers.insert("x-thermoedge-receipt", rc);
    }
    (headers, Json(payload))
}

pub async fn get_showcase_xr_scene(Query(q): Query<HashMap<String, String>>) -> impl IntoResponse {
    let dev_raw = q.get("device").map(String::as_str).unwrap_or("quest3_horizon");
    let eco_raw = q.get("ecosystem").map(String::as_str).unwrap_or("hotel_resort");
    let units = q.get("units").and_then(|s| s.parse::<u32>().ok()).unwrap_or(400);
    let dev = PLATFORMS
        .iter()
        .find(|p| p.id == dev_raw.trim().to_ascii_lowercase())
        .unwrap_or(&PLATFORMS[4]);
    let imp = compute_cloud_implement(&CloudImplementReq {
        ecosystem: eco_raw.to_string(),
        units,
        include_colease: true,
    });
    let passthrough = matches!(dev.id, "quest3_horizon" | "ios_iphone" | "android_mobile");
    let receipt = sha_hex(&[dev.id.as_bytes(), eco_raw.as_bytes(), &units.to_le_bytes()]);
    Json(json!({
        "ok": true,
        "paywall_free": true,
        "device": dev.id,
        "os_label": dev.os_label,
        "webxr_mode": dev.xr_mode,
        "passthrough_enabled": passthrough,
        "ecosystem": imp["ecosystem"],
        "units": units,
        "annual_net_value_usd": imp["annual_net_value_usd"],
        "payback_months": imp["payback_months"],
        "receipt_sha256": receipt
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;

    #[tokio::test]
    async fn showcase_handlers_cover_five_platforms_and_eight_ecosystems() {
        let p = get_showcase_platforms().await.into_response();
        assert_eq!(p.status(), StatusCode::OK);
        let e = get_showcase_ecosystems().await.into_response();
        assert_eq!(e.status(), StatusCode::OK);
        for eco in ECOSYSTEMS {
            let res = compute_cloud_implement(&CloudImplementReq {
                ecosystem: eco.id.to_string(),
                units: eco.default_units,
                include_colease: true,
            });
            assert_eq!(res["ok"], true);
            assert!(res["annual_net_value_usd"].as_f64().unwrap_or(0.0) > 0.0);
        }
    }
}
