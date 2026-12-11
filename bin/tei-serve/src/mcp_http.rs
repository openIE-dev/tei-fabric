//! Streamable HTTP MCP Gateway (`GET/POST /mcp`) + `.well-known` Agent/MCP Discovery.
//!
//! Exposes ThermoEdge's energy, Spatial PNT, Regulatory Surface Shield, Life-Kit,
//! Institute for Physical AI (`physicalai-bmi.org`), Showcase ROI, Home, Comms, Handsets,
//! and Pilot Reservation capabilities over standard JSON-RPC 2.0 MCP.

use axum::extract::State;
use axum::response::IntoResponse;
use axum::Json;
use serde_json::{json, Value};

use crate::{AppState, comms, ecosystem_parity, handset, home, orders, reality, showcase};

const MCP_TOOLS_CATALOG: &[(&str, &str)] = &[
    ("thermo_health", "Return live ThermoEdge cloud fabric catalog size and substrate count."),
    ("thermo_life_kit", "Simulate 24-hour property power/connectivity synergy, storm ride-through, and starter kit BOM."),
    ("thermo_spatial_pnt", "Solve GPS-free sub-nanosecond spatial PNT, grid-blackout holdover, and GeoSeal distance-bounding."),
    ("thermo_pai_science", "Run Institute for Physical AI solvers (OER/1, DRIFT/1, RELAX/1, OmniSense, Acoustic Foresight, Drone Greenway, Actuation)."),
    ("thermo_surface_posture", "Evaluate 5-ring global surface connectivity coverage, Part-15/Part-25 posture, and E0406 exclusion."),
    ("thermo_showcase_roi", "Calculate Before-vs-After OpEx/CapEx savings and payback across hospitality, golf, AV fleets, utilities, and homes."),
    ("thermo_home_plan", "Size Zero-Wire Home devices, wire/trenching savings, and solar battery blackout days."),
    ("thermo_comms_plan", "Size private property BYOC SIP switchboard, voice cache cascade, and WAN bandwidth savings."),
    ("thermo_handset_plan", "Plan open-OS cellphones, Snap-On RF Sleeves, and open-ear Auracast headsets without carrier lock-in."),
    ("thermo_reserve_pilot", "Create a direct starter-kit order reservation or custom property quote with an ML-DSA-65 signed receipt."),
    ("thermo_cite_institute", "Return BibTeX, APA, RIS, or CSL-JSON citation for an Institute for Physical AI report or CC0 RFC."),
    ("thermo_site_survey", "Size solar hubs, batteries, phones, and estimated savings from property acres, buildings, and tree canopy."),
    ("thermo_reality_engine", "Run Reality Engine bitemporal replay, running force sum S(t), Bayes branches, Shapley attribution, Class B/C/D workloads, and TV/Settlement bridges."),
];

pub fn mcp_discovery_doc() -> Value {
    let tools: Vec<Value> = MCP_TOOLS_CATALOG
        .iter()
        .map(|(name, description)| json!({ "name": name, "description": description }))
        .collect();
    json!({
        "schema_version": "2024-11-05",
        "name": "thermoedge",
        "title": "ThermoEdge Physical AI & Sovereign Infrastructure MCP Gateway",
        "transport": "streamable-http",
        "endpoint": "https://api.thermoedge.ai/mcp",
        "tool_count": tools.len(),
        "tools": tools,
        "research_authority": "https://physicalai-bmi.org"
    })
}

pub fn agent_card_doc() -> Value {
    let skills: Vec<Value> = MCP_TOOLS_CATALOG
        .iter()
        .map(|(id, desc)| json!({ "id": id, "name": id, "description": desc }))
        .collect();
    json!({
        "name": "ThermoEdge Autonomous Infrastructure Agent",
        "description": "Zero-wire residential/resort microgrids, GPS-free Spatial PNT, off-grid team voice, and Institute for Physical AI (OER/1, DRIFT/1, RELAX/1) verification.",
        "url": "https://api.thermoedge.ai",
        "version": env!("CARGO_PKG_VERSION"),
        "capabilities": {
            "streaming": false,
            "mcp_endpoint": "https://api.thermoedge.ai/mcp",
            "rest_explorer": "https://api.thermoedge.ai/"
        },
        "skills": skills
    })
}

pub async fn get_well_known_mcp() -> impl IntoResponse {
    Json(mcp_discovery_doc())
}

pub async fn get_well_known_agent_card() -> impl IntoResponse {
    Json(agent_card_doc())
}

pub async fn get_mcp_info() -> impl IntoResponse {
    Json(mcp_discovery_doc())
}

fn tool_definitions_json() -> Vec<Value> {
    vec![
        json!({
            "name": "thermo_health",
            "description": "Return live ThermoEdge cloud fabric readiness, primitive catalog size, and compute substrates.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "thermo_life_kit",
            "description": "Simulate 24-hour cross-product energy + connectivity synergy and starter kit BOM.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "scenario": { "type": "string", "description": "family_home | acreage_ranch | resort_club | main_street_shop | coastal_cabin" },
                    "scale": { "type": "integer" },
                    "storm_outage": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "thermo_spatial_pnt",
            "description": "Solve GPS-free sub-nanosecond spatial PNT, grid-blackout holdover, and GeoSeal distance-bounding.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "bandwidth_mhz": { "type": "integer" },
                    "anchors": { "type": "integer" },
                    "blackout_cut_grid_gps": { "type": "boolean" },
                    "geoseal_pqc_auth": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "thermo_pai_science",
            "description": "Run Institute for Physical AI solvers (OER/1, DRIFT/1, RELAX/1, OmniSense, Acoustic Foresight, Drone Greenway, Actuation) and browse corpus.",
            "inputSchema": { "type": "object", "properties": { "mode": { "type": "string" } } }
        }),
        json!({
            "name": "thermo_surface_posture",
            "description": "Evaluate 5-ring global surface connectivity coverage, Part-15/Part-25 regulatory shield, and E0406 cellular exclusion.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "preset": { "type": "string" },
                    "sites_or_vehicles": { "type": "integer" },
                    "test_protected_band_mhz": { "type": "number" }
                }
            }
        }),
        json!({
            "name": "thermo_showcase_roi",
            "description": "Calculate Before-vs-After ROI and payback across hotels, golf courses, autonomous fleets, utilities, and homes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ecosystem": { "type": "string" },
                    "units": { "type": "integer" },
                    "include_colease": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "thermo_home_plan",
            "description": "Size Zero-Wire Home hardware, eliminated copper wiring, and solar battery autonomy.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "preset": { "type": "string" },
                    "sqft": { "type": "integer" },
                    "rooms": { "type": "integer" }
                }
            }
        }),
        json!({
            "name": "thermo_comms_plan",
            "description": "Size property BYOC SIP switchboard, 5-tier voice cache, and WAN reduction.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "preset": { "type": "string" },
                    "seats": { "type": "integer" },
                    "monthly_voice_minutes": { "type": "integer" }
                }
            }
        }),
        json!({
            "name": "thermo_handset_plan",
            "description": "Size open-OS pocket phones, snap-on RF companion sleeves, and Auracast headsets.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "preset": { "type": "string" },
                    "handsets": { "type": "integer" },
                    "sleeve_sleds": { "type": "integer" }
                }
            }
        }),
        json!({
            "name": "thermo_reserve_pilot",
            "description": "Create a direct starter-kit order reservation or custom property quote and issue an ML-DSA-65 signed receipt.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "kit_id": { "type": "string" },
                    "property_name": { "type": "string" },
                    "contact_name": { "type": "string" },
                    "contact_email": { "type": "string" },
                    "prefer_trial_48h": { "type": "boolean" }
                },
                "required": ["contact_email"]
            }
        }),
        json!({
            "name": "thermo_cite_institute",
            "description": "Return a formatted citation (BibTeX, APA, RIS, or CSL-JSON) for a Physical AI Institute report or CC0 RFC.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "code": { "type": "string" },
                    "style": { "type": "string", "description": "bibtex | apa | ris | csl_json" }
                }
            }
        }),
        json!({
            "name": "thermo_site_survey",
            "description": "Compute solar hub count, autonomy hours, hardware BOM, and cart string for a home, ranch, or resort parcel.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "acres": { "type": "integer" },
                    "buildings": { "type": "integer" },
                    "crew_phones": { "type": "integer" },
                    "canopy_pct": { "type": "integer" }
                }
            }
        }),
        json!({
            "name": "thermo_instant_quote",
            "description": "Resolve any ZIP code or address, generate radial centroid hub coordinates, estimate hardware range, and surface 4-tier local utility and emergency nuances.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "US ZIP code, street address, or town/state" },
                    "area_acres": { "type": "number", "description": "Target area in acres (0.25 to 2500)" },
                    "preset": { "type": "string", "description": "home_yard | acreage_ranch | resort_club | business_lot | town_neighborhood" },
                    "terrain": { "type": "string", "description": "open | mixed | heavy" }
                }
            }
        }),
        json!({
            "name": "thermo_reality_engine",
            "description": "Run bitemporal Reality Engine replay (M1-M7), STP ingest & GNSS spoof gate, Class B 15c3-5 hardware gate, Class C Monte Carlo book revaluation, Class D 60s treasury, or Transaction Science TV / Settlement Desk exports.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "description": "replay | catalog | ticker | settlement_bundle | class_b_gate | class_c_revalue | class_d_treasury" },
                    "scenario": { "type": "string", "description": "btc-dec-2026 | cushing-crude-storage | port-freight-chokepoint | ercot-grid-heatwave | industrial-kiln-dip | corn-belt-moisture | gnss-spoof-quarantine" },
                    "as_of": { "type": "integer", "description": "Day 1..7 or Unix UTC timestamp" }
                }
            }
        }),
    ]
}

pub async fn handle_mcp_rpc(state: &AppState, req: Value) -> Value {
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    match method {
        "initialize" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": "thermoedge-api-mcp",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }
        }),
        "notifications/initialized" | "ping" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {}
        }),
        "tools/list" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": { "tools": tool_definitions_json() }
        }),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            let out: Result<Value, String> = match name {
                "thermo_health" => Ok(json!({
                    "ok": true,
                    "catalog_primitives": state.stack.count(),
                    "substrates": state.substrates.len(),
                })),
                "thermo_life_kit" => {
                    let parsed: ecosystem_parity::CloudLifeKitReq = serde_json::from_value(args).unwrap_or_default();
                    Ok(ecosystem_parity::compute_life_kit(&parsed))
                }
                "thermo_spatial_pnt" => {
                    let parsed: ecosystem_parity::CloudSpatialPntReq = serde_json::from_value(args).unwrap_or_default();
                    Ok(ecosystem_parity::compute_spatial_pnt(&parsed))
                }
                "thermo_pai_science" => Ok(ecosystem_parity::compute_pai_science(&args)),
                "thermo_surface_posture" => {
                    let parsed: ecosystem_parity::CloudSurfaceReq = serde_json::from_value(args).unwrap_or_default();
                    Ok(ecosystem_parity::compute_surface_posture(&parsed))
                }
                "thermo_showcase_roi" => {
                    let parsed: showcase::CloudImplementReq = serde_json::from_value(args).unwrap_or_default();
                    Ok(showcase::compute_cloud_implement(&parsed))
                }
                "thermo_home_plan" => {
                    let parsed: home::CloudHomePlanReq = serde_json::from_value(args).unwrap_or_default();
                    let (_, Json(val)) = home::build_home_plan_json(&parsed);
                    Ok(val)
                }
                "thermo_comms_plan" => {
                    let parsed: comms::CloudCommsPlanReq = serde_json::from_value(args).unwrap_or_default();
                    let (_, Json(val)) = comms::build_comms_plan_json(&parsed);
                    Ok(val)
                }
                "thermo_handset_plan" => {
                    let parsed: handset::CloudHandsetPlanReq = serde_json::from_value(args).unwrap_or_default();
                    let (_, Json(val)) = handset::build_handset_plan_json(&parsed);
                    Ok(val)
                }
                "thermo_reserve_pilot" => serde_json::from_value::<orders::OrderReserveReq>(args)
                    .map_err(|e| e.to_string())
                    .and_then(|parsed| orders::create_reservation(&state.orders, parsed)),
                "thermo_cite_institute" => {
                    let code = args.get("code").and_then(Value::as_str).unwrap_or("EFA-RFC-001");
                    let style = args.get("style").and_then(Value::as_str).unwrap_or("bibtex");
                    Ok(ecosystem_parity::compute_pai_citation(code, style))
                }
                "thermo_site_survey" => {
                    let parsed: ecosystem_parity::CloudSiteSurveyReq = serde_json::from_value(args).unwrap_or_default();
                    Ok(ecosystem_parity::compute_site_survey(&parsed))
                }
                "thermo_instant_quote" => {
                    let parsed: crate::quote_estimator::QuoteEstimateReq = serde_json::from_value(args).unwrap_or_default();
                    tokio::task::spawn_blocking(move || {
                        crate::quote_estimator::compute_quote_estimate_blocking(&parsed)
                    })
                    .await
                    .map_err(|e| format!("quote worker join error: {e}"))
                }
                "thermo_reality_engine" => Ok(reality::handle_mcp_reality(&args)),
                other => Err(format!("unknown MCP tool `{other}`")),
            };

            match out {
                Ok(v) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": serde_json::to_string(&v).unwrap_or_default() }]
                    }
                }),
                Err(msg) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "isError": true,
                        "content": [{ "type": "text", "text": msg }]
                    }
                }),
            }
        }
        _ => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": format!("method not found: {method}") }
        }),
    }
}

pub async fn post_mcp(
    State(state): State<AppState>,
    Json(req): Json<Value>,
) -> impl IntoResponse {
    Json(handle_mcp_rpc(&state, req).await)
}
