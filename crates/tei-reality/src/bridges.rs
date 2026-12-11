#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

use crate::ledger::{NodeSigner, sha256_hex};
use crate::replay_eval::ReplayEvaluationResult;

// ---------------------------------------------------------------------------
// 1. Transaction Science TV (`txscience-ticker` / `wai.feed.state` MOQT)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TickerItem {
    pub label: String,
    pub value: String,
    pub change: String,
    pub change_percent: String,
    pub direction: String, // "up" | "down" | "flat"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Lane {
    pub name: String,
    pub label: String,
    pub items: Vec<TickerItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TickerFeed {
    pub lanes: Vec<Lane>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CausalOp {
    pub op: String, // "CREATE" | "SET_CELL" | "DELETE"
    pub track: Vec<String>,
    pub row_id: String,
    pub col: Option<String>,
    pub value: serde_json::Value,
    pub signer_pubkey_hex: String,
    pub signature_hex: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TxScienceTvExport {
    pub protocol: String,
    pub track: Vec<String>,
    pub ticker_feed: TickerFeed,
    pub causal_ops: Vec<CausalOp>,
}

pub fn build_txscience_tv_export(replay: &ReplayEvaluationResult) -> TxScienceTvExport {
    let signer = NodeSigner::from_seed("TEI-TV-FEED", "thermoedge-txscience-tv-v1");
    let track = vec![
        "tv".to_string(),
        signer.pubkey_hex.clone(),
        "feed".to_string(),
    ];

    let s = &replay.running_sum;
    let dir_s = if s.running_sum_s >= 0.0 { "up" } else { "down" };

    let sum_lane = Lane {
        name: "reality_sum".into(),
        label: "Reality Sum".into(),
        items: vec![
            TickerItem {
                label: replay.target.clone(),
                value: format!("S(t) {:+.2}", s.running_sum_s),
                change: format!("d(t) {:.2}s", s.threshold_distance_d),
                change_percent: format!("{:.0}% cross 24h", s.crossing_prob_24h * 100.0),
                direction: dir_s.into(),
            },
            TickerItem {
                label: "HOLD-CLK".into(),
                value: if replay.quarantined_count > 0 { "OCXO-LOCK".into() } else { "<= 100 ns".into() },
                change: format!("{} obs", replay.observation_count),
                change_percent: format!("{} quar", replay.quarantined_count),
                direction: "flat".into(),
            },
        ],
    };

    let branch_items = replay
        .branches
        .iter()
        .take(3)
        .map(|b| TickerItem {
            label: b.id.replace("br-", "").to_uppercase(),
            value: format!("{:.1}%", b.weight * 100.0),
            change: format!("{:+.1}% exp", b.expected_shift_pct),
            change_percent: if b.pruned { "PRUNED".into() } else { "ACTIVE".into() },
            direction: if b.expected_shift_pct >= 0.0 { "up" } else { "down" }.into(),
        })
        .collect();

    let prop_items = replay
        .propagation
        .iter()
        .take(3)
        .map(|p| TickerItem {
            label: p.market.clone(),
            value: format!("{:+.2}", p.signed_impact),
            change: format!("lag {}s", p.lag_from_source_s),
            change_percent: format!("hop {}", p.hops),
            direction: if p.signed_impact >= 0.0 { "up" } else { "down" }.into(),
        })
        .collect();

    let feed = TickerFeed {
        lanes: vec![
            sum_lane,
            Lane {
                name: "branch_odds".into(),
                label: "Branch Odds".into(),
                items: branch_items,
            },
            Lane {
                name: "many_worlds".into(),
                label: "Many Worlds".into(),
                items: prop_items,
            },
        ],
        updated_at: replay.as_of_label.clone(),
    };

    let ops = vec![
        CausalOp {
            op: "SET_CELL".into(),
            track: track.clone(),
            row_id: replay.target.clone(),
            col: Some("running_sum_s".into()),
            value: serde_json::json!(s.running_sum_s),
            signer_pubkey_hex: signer.pubkey_hex.clone(),
            signature_hex: signer.sign_canonical(&format!("SET|{}|{:.6}", replay.target, s.running_sum_s)),
        },
        CausalOp {
            op: "SET_CELL".into(),
            track: track.clone(),
            row_id: replay.target.clone(),
            col: Some("dominant_branch".into()),
            value: serde_json::json!(replay.horizon_fan.dominant_branch_label),
            signer_pubkey_hex: signer.pubkey_hex.clone(),
            signature_hex: signer.sign_canonical(&format!("SET|{}|{}", replay.target, replay.horizon_fan.dominant_branch_id)),
        },
    ];

    TxScienceTvExport {
        protocol: "txscience-ticker/v1 + wai.feed.state".into(),
        track,
        ticker_feed: feed,
        causal_ops: ops,
    }
}

// ---------------------------------------------------------------------------
// 2. Settlement Desk (`settlement-desk/1`) + HTTP 402 (`x402`) Signal Pricing
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SettlementDeskRecord {
    pub profile: String, // "settlement-desk/1"
    pub seq: u64,
    pub prev: String,
    pub steward: String,
    pub account: String,
    pub run: String,
    pub role: String,
    pub mode: String, // "research" | "paper" | "live"
    pub code_or_model: String,
    pub inputs_hash: String,
    pub output_summary: String,
    pub intent: String,
    pub joules: f64,
    pub tokens: u64,
    pub issued_at_s: i64,
    pub live_model_execution_forbidden: bool,
    pub signature_hex: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct X402MeteredOffer {
    pub scheme: String, // "x402-exact-usdc"
    pub resource: String,
    pub price_per_query_usdc: f64,
    pub custody_model: String,
    pub sanctions_screen_cadence_min: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SettlementDeskBundle {
    pub profile: String,
    pub enforcement_summary: String,
    pub x402_offer: X402MeteredOffer,
    pub records: Vec<SettlementDeskRecord>,
    pub bundle_sha256: String,
}

pub fn build_settlement_bundle(replay: &ReplayEvaluationResult) -> SettlementDeskBundle {
    let signer = NodeSigner::from_seed("TEI-SETTLEMENT-BRIDGE", "thermoedge-settlement-desk-1");
    let genesis_hash = sha256_hex(&format!("GENESIS|{}|{}", replay.scenario_id, replay.as_of_s));
    let inputs_hash = sha256_hex(&serde_json::to_string(&replay.running_sum.contributions).unwrap_or_default());

    let mut seq = 1u64;
    let rec1_payload = format!("1|{genesis_hash}|research|market|{}", replay.target);
    let r1 = SettlementDeskRecord {
        profile: "settlement-desk/1".into(),
        seq,
        prev: genesis_hash.clone(),
        steward: "thermoedge-reality-steward".into(),
        account: "acct-class-a-signals".into(),
        run: replay.scenario_id.clone(),
        role: "market".into(), // Model role -> strictly paper/research only!
        mode: "research".into(),
        code_or_model: "tei-reality-planner-v1".into(),
        inputs_hash: inputs_hash.clone(),
        output_summary: format!(
            "S(t)={:.3}, d(t)={:.2}, dominant_branch={}",
            replay.running_sum.running_sum_s,
            replay.running_sum.threshold_distance_d,
            replay.horizon_fan.dominant_branch_id
        ),
        intent: "Emit signed bitemporal state for risk desk evaluation".into(),
        joules: 0.42,
        tokens: 680,
        issued_at_s: replay.as_of_s,
        live_model_execution_forbidden: true,
        signature_hex: signer.sign_canonical(&rec1_payload),
    };
    let h1 = sha256_hex(&serde_json::to_string(&r1).unwrap_or_default());

    seq = 2;
    let rec2_payload = format!("2|{h1}|paper|risk|{}", replay.target);
    let r2 = SettlementDeskRecord {
        profile: "settlement-desk/1".into(),
        seq,
        prev: h1.clone(),
        steward: "thermoedge-risk-gate".into(),
        account: "acct-client-mandate-01".into(),
        run: replay.scenario_id.clone(),
        role: "risk".into(), // Deterministic code role
        mode: "paper".into(),
        code_or_model: "tei-reality-det-risk-v1".into(),
        inputs_hash: h1,
        output_summary: format!(
            "Alert={}, crossing_24h={:.1}%, stability={}",
            replay.running_sum.alert_status,
            replay.running_sum.crossing_prob_24h * 100.0,
            replay.shapley.attribution_stable_under_minor_drop
        ),
        intent: "Deterministic risk gate checks mandate & price collar without holding signing keys".into(),
        joules: 0.018,
        tokens: 0,
        issued_at_s: replay.as_of_s,
        live_model_execution_forbidden: true,
        signature_hex: signer.sign_canonical(&rec2_payload),
    };

    let records = vec![r1, r2];
    let bundle_sha256 = sha256_hex(&serde_json::to_string(&records).unwrap_or_default());

    SettlementDeskBundle {
        profile: "settlement-desk/1".into(),
        enforcement_summary: "Strict role isolation: model roles operate solely in research/paper modes (live model signatures rejected structurally); deterministic replay uses signed records only; user passkey/Zodiac gate retains unilateral custody.".into(),
        x402_offer: X402MeteredOffer {
            scheme: "x402-exact-usdc".into(),
            resource: format!("/api/reality/replay?scenario={}&as_of={}", replay.scenario_id, replay.as_of_s),
            price_per_query_usdc: 0.05,
            custody_model: "Non-custodial HTTP 402 receipt metering (FIN-2019-G001 §4.2.1 passkey self-custody)".into(),
            sanctions_screen_cadence_min: 15,
        },
        records,
        bundle_sha256,
    }
}
