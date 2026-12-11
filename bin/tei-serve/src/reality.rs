//! HTTP handlers for ThermoEdge Financial Edge & Reality Engine endpoints.

use axum::extract::Query;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use tei_reality::{
    ClassBGateRequest, ClassCRevalueRequest, ClassDTreasuryRequest, IngestRequest, NodeSigner,
    build_catalog, build_settlement_bundle, build_txscience_tv_export, evaluate_class_b_gate,
    evaluate_class_d_treasury, ingest_and_sign, revalue_class_c_book, run_replay,
    scenarios_catalog,
};

#[derive(Debug, Deserialize, Default)]
pub struct ReplayQuery {
    pub scenario: Option<String>,
    pub as_of: Option<i64>,
}

pub async fn get_reality_catalog() -> impl IntoResponse {
    Json(build_catalog())
}

pub async fn get_reality_scenarios() -> impl IntoResponse {
    Json(json!({
        "scenarios": scenarios_catalog(),
        "default_scenario": "btc-dec-2026",
        "default_as_of_day": 3
    }))
}

pub async fn get_reality_replay(Query(q): Query<ReplayQuery>) -> impl IntoResponse {
    let scenario = q.scenario.as_deref().unwrap_or("btc-dec-2026");
    let as_of = q.as_of.unwrap_or(3);
    Json(run_replay(scenario, as_of))
}

pub async fn post_reality_replay(Json(body): Json<Value>) -> impl IntoResponse {
    let scenario = body
        .get("scenario")
        .and_then(Value::as_str)
        .unwrap_or("btc-dec-2026");
    let as_of = body.get("as_of").and_then(Value::as_i64).unwrap_or(3);
    Json(run_replay(scenario, as_of))
}

pub async fn post_reality_ingest(Json(req): Json<IngestRequest>) -> impl IntoResponse {
    let signer = NodeSigner::from_seed("TEI-CLOUD-FIELD-01", "thermoedge-cloud-field-v1");
    let res = ingest_and_sign(&req, &signer);
    let status = if res.accepted {
        StatusCode::OK
    } else {
        StatusCode::BAD_REQUEST
    };
    (status, Json(res))
}

pub async fn post_class_b_gate(Json(req): Json<ClassBGateRequest>) -> impl IntoResponse {
    Json(evaluate_class_b_gate(&req))
}

pub async fn post_class_c_revalue(Json(req): Json<ClassCRevalueRequest>) -> impl IntoResponse {
    Json(revalue_class_c_book(&req))
}

pub async fn post_class_d_treasury(Json(req): Json<ClassDTreasuryRequest>) -> impl IntoResponse {
    Json(evaluate_class_d_treasury(&req))
}

pub async fn get_reality_ticker(Query(q): Query<ReplayQuery>) -> impl IntoResponse {
    let scenario = q.scenario.as_deref().unwrap_or("btc-dec-2026");
    let as_of = q.as_of.unwrap_or(3);
    let rep = run_replay(scenario, as_of);
    Json(build_txscience_tv_export(&rep))
}

pub async fn get_reality_settlement_bundle(Query(q): Query<ReplayQuery>) -> impl IntoResponse {
    let scenario = q.scenario.as_deref().unwrap_or("btc-dec-2026");
    let as_of = q.as_of.unwrap_or(3);
    let rep = run_replay(scenario, as_of);
    Json(build_settlement_bundle(&rep))
}

pub fn handle_mcp_reality(args: &Value) -> Value {
    let action = args
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("replay");
    let scenario = args
        .get("scenario")
        .and_then(Value::as_str)
        .unwrap_or("btc-dec-2026");
    let as_of = args.get("as_of").and_then(Value::as_i64).unwrap_or(3);

    match action {
        "catalog" => serde_json::to_value(build_catalog()).unwrap_or_else(|_| json!({})),
        "ticker" => {
            let rep = run_replay(scenario, as_of);
            serde_json::to_value(build_txscience_tv_export(&rep)).unwrap_or_else(|_| json!({}))
        }
        "settlement_bundle" => {
            let rep = run_replay(scenario, as_of);
            serde_json::to_value(build_settlement_bundle(&rep)).unwrap_or_else(|_| json!({}))
        }
        "class_b_gate" => {
            let req = serde_json::from_value::<ClassBGateRequest>(args.clone()).unwrap_or(
                ClassBGateRequest {
                    symbol: "BTC-PERP".into(),
                    side: "buy".into(),
                    order_price: 53_100.0,
                    reference_mid: 53_000.0,
                    quantity: 5.0,
                    open_notional_usd: 1_200_000.0,
                    credit_limit_usd: 5_000_000.0,
                    collar_bps: Some(50.0),
                    max_order_notional_usd: Some(1_000_000.0),
                    class_a_running_sum_s: -1.8,
                    kill_switch_tripped: Some(false),
                },
            );
            serde_json::to_value(evaluate_class_b_gate(&req)).unwrap_or_else(|_| json!({}))
        }
        "class_c_revalue" => {
            let req = serde_json::from_value::<ClassCRevalueRequest>(args.clone()).unwrap_or(
                ClassCRevalueRequest {
                    book_notional_usd: 10_000_000.0,
                    spot_price: 53_000.0,
                    strike_price: 55_000.0,
                    annual_vol: 0.55,
                    horizon_days: 5.0,
                    stress_scenario: "crypto_deleveraging".into(),
                    num_paths: Some(5_000),
                    backend: Some("probabilistic".into()),
                },
            );
            serde_json::to_value(revalue_class_c_book(&req)).unwrap_or_else(|_| json!({}))
        }
        "class_d_treasury" => {
            let req = serde_json::from_value::<ClassDTreasuryRequest>(args.clone()).unwrap_or(
                ClassDTreasuryRequest {
                    entity_name: "ThermoEdge Treasury Desk".into(),
                    usd_balance: 4_500_000.0,
                    eur_balance: 1_200_000.0,
                    usdc_balance: 800_000.0,
                    pending_inflow_usd: 250_000.0,
                    pending_outflow_usd: 400_000.0,
                    class_a_stress_flag: Some("deleveraging".into()),
                    sweep_policy_cap_usd: Some(2_000_000.0),
                    human_approved: Some(false),
                },
            );
            serde_json::to_value(evaluate_class_d_treasury(&req)).unwrap_or_else(|_| json!({}))
        }
        _ => serde_json::to_value(run_replay(scenario, as_of)).unwrap_or_else(|_| json!({})),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reality_endpoints_return_valid_json() {
        let rep = run_replay("btc-dec-2026", 3);
        assert_eq!(rep.target, "BTC-USD");
        assert!(rep.shapley.efficiency_residual < 1e-6);

        let tv = handle_mcp_reality(&json!({ "action": "ticker", "scenario": "btc-dec-2026", "as_of": 3 }));
        assert_eq!(tv["ticker_feed"]["lanes"].as_array().map(|a| a.len()), Some(3));

        let stl = handle_mcp_reality(&json!({ "action": "settlement_bundle", "scenario": "btc-dec-2026", "as_of": 6 }));
        assert_eq!(stl["profile"], "settlement-desk/1");
    }
}
