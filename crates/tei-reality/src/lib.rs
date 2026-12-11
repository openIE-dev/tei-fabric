#![forbid(unsafe_code)]

pub mod branch;
pub mod bridges;
pub mod forces;
pub mod ledger;
pub mod planner;
pub mod propagate;
pub mod replay_eval;
pub mod shapley;
pub mod signals;
pub mod workloads;

use serde::{Deserialize, Serialize};

pub use bridges::{SettlementDeskBundle, TxScienceTvExport, build_settlement_bundle, build_txscience_tv_export};
pub use ledger::{BitemporalLedger, ForecastRecord, LedgerError, NodeSigner};
pub use replay_eval::{ReplayEvaluationResult, ScenarioMeta, run_replay, scenarios_catalog};
pub use signals::{FamilySpec, IngestRequest, IngestResult, all_signal_families_catalog, ingest_and_sign};
pub use workloads::{
    ClassBGateRequest, ClassBGateResult, ClassCRevalueRequest, ClassCRevalueResult,
    ClassDTreasuryRequest, ClassDTreasuryResult, HardwareTierSpec, WorkloadClassSpec,
    evaluate_class_b_gate, evaluate_class_d_treasury, hardware_tiers_catalog, revalue_class_c_book,
    workload_classes_catalog,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RealityCatalog {
    pub crate_version: String,
    pub tiers: Vec<HardwareTierSpec>,
    pub workload_classes: Vec<WorkloadClassSpec>,
    pub signal_families: Vec<FamilySpec>,
    pub scenarios: Vec<ScenarioMeta>,
}

pub fn build_catalog() -> RealityCatalog {
    RealityCatalog {
        crate_version: env!("CARGO_PKG_VERSION").into(),
        tiers: hardware_tiers_catalog(),
        workload_classes: workload_classes_catalog(),
        signal_families: all_signal_families_catalog(),
        scenarios: scenarios_catalog(),
    }
}

#[cfg(target_arch = "wasm32")]
mod wasm_api {
    use wasm_bindgen::prelude::*;

    use super::*;

    fn to_json<T: Serialize>(v: &T) -> String {
        serde_json::to_string(v).unwrap_or_else(|e| format!("{{\"error\":\"{e}\"}}"))
    }

    #[wasm_bindgen]
    pub fn reality_catalog_json() -> String {
        to_json(&build_catalog())
    }

    #[wasm_bindgen]
    pub fn reality_scenarios_json() -> String {
        to_json(&scenarios_catalog())
    }

    #[wasm_bindgen]
    pub fn reality_replay_json(scenario_id: &str, day_or_ts: i64) -> String {
        to_json(&run_replay(scenario_id, day_or_ts))
    }

    #[wasm_bindgen]
    pub fn reality_ingest_json(input_json: &str) -> String {
        let Ok(req) = serde_json::from_str::<IngestRequest>(input_json) else {
            return "{\"error\":\"invalid ingest json\"}".into();
        };
        let signer = NodeSigner::from_seed("TEI-WASM-FIELD-01", "thermoedge-wasm-sensor");
        to_json(&ingest_and_sign(&req, &signer))
    }

    #[wasm_bindgen]
    pub fn reality_class_b_gate_json(input_json: &str) -> String {
        let Ok(req) = serde_json::from_str::<ClassBGateRequest>(input_json) else {
            return "{\"error\":\"invalid class B gate json\"}".into();
        };
        to_json(&evaluate_class_b_gate(&req))
    }

    #[wasm_bindgen]
    pub fn reality_class_c_revalue_json(input_json: &str) -> String {
        let Ok(req) = serde_json::from_str::<ClassCRevalueRequest>(input_json) else {
            return "{\"error\":\"invalid class C revalue json\"}".into();
        };
        to_json(&revalue_class_c_book(&req))
    }

    #[wasm_bindgen]
    pub fn reality_class_d_treasury_json(input_json: &str) -> String {
        let Ok(req) = serde_json::from_str::<ClassDTreasuryRequest>(input_json) else {
            return "{\"error\":\"invalid class D treasury json\"}".into();
        };
        to_json(&evaluate_class_d_treasury(&req))
    }

    #[wasm_bindgen]
    pub fn reality_ticker_json(scenario_id: &str, day_or_ts: i64) -> String {
        let rep = run_replay(scenario_id, day_or_ts);
        to_json(&build_txscience_tv_export(&rep))
    }

    #[wasm_bindgen]
    pub fn reality_settlement_bundle_json(scenario_id: &str, day_or_ts: i64) -> String {
        let rep = run_replay(scenario_id, day_or_ts);
        to_json(&build_settlement_bundle(&rep))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forces::compute_running_sum;
    use crate::ledger::{BranchNode, ForceTerm, PropagationLink, ThresholdSpec};
    use crate::branch::{BranchEvidence, update_and_normalize_branches};
    use crate::propagate::propagate_shock;
    use crate::replay_eval::{T_DEC_01, T_DEC_03, T_DEC_05, build_btc_dec_2026_ledger, run_replay};

    #[test]
    fn m1_bitemporal_replay_and_immutable_forecast() {
        let (mut ledger, signer) = build_btc_dec_2026_ledger();
        // Before Dec 5 payrolls: Payrolls force MUST NOT appear in replay!
        let pre_payrolls = ledger.replay(T_DEC_03 + 60);
        assert!(
            !pre_payrolls.forces.iter().any(|f| f.id == "f-nov-payrolls"),
            "Nov payrolls leaked prior to known_time"
        );
        assert!(pre_payrolls.lookahead_filtered_count >= 2);

        let post_payrolls = ledger.replay(T_DEC_05 + 60);
        assert!(post_payrolls.forces.iter().any(|f| f.id == "f-nov-payrolls"));

        // Edits to issued forecasts MUST be refused!
        let mut dup = ledger.forecasts.values().next().unwrap().clone();
        dup.quantiles[2] = 99.0;
        dup.signature_hex = signer.sign_canonical(&dup.canonical_message());
        let err = ledger.record_forecast(dup).unwrap_err();
        assert!(matches!(err, LedgerError::ImmutableForecast(_)));
    }

    #[test]
    fn m2_stp_ingest_rejects_bad_sig_and_quarantines_gnss_spoof() {
        let signer = NodeSigner::from_seed("TEST-FIELD", "test-field-seed");
        // 1. Valid STP ingestion
        let ok = ingest_and_sign(
            &IngestRequest {
                entity_id: "CUSHING-T01".into(),
                signal_family: "commodities_storage".into(),
                modality: Some("thermal".into()),
                measure: "tank_level".into(),
                raw_value: 100.0,
                raw_unit: Some("k_bbl".into()),
                temp_c: Some(30.0),
                pressure_kpa: Some(102.0),
                valid_time_s: T_DEC_01,
                known_time_s: T_DEC_01,
                source: "Tier1-Node".into(),
                tier: Some(1),
                gnss_skew_ns: Some(50),
                oscillator_drift_ns: Some(20),
                corrupt_signature: Some(false),
            },
            &signer,
        );
        assert!(ok.accepted && !ok.quarantined);
        let obs = ok.observation.unwrap();
        assert!((obs.raw_value - 100.0).abs() < 1e-9);
        assert!((obs.corrected_value - obs.raw_value).abs() > 0.1);

        // 2. Bad signature must be rejected
        let bad = ingest_and_sign(
            &IngestRequest {
                entity_id: "CUSHING-T01".into(),
                signal_family: "commodities_storage".into(),
                modality: None,
                measure: "tank_level".into(),
                raw_value: 100.0,
                raw_unit: None,
                temp_c: None,
                pressure_kpa: None,
                valid_time_s: T_DEC_01,
                known_time_s: T_DEC_01,
                source: "Tier1-Node".into(),
                tier: Some(1),
                gnss_skew_ns: Some(0),
                oscillator_drift_ns: Some(0),
                corrupt_signature: Some(true),
            },
            &signer,
        );
        assert!(!bad.accepted);

        // 3. GNSS spoofing > 1000 ns divergence quarantined
        let spoof = ingest_and_sign(
            &IngestRequest {
                entity_id: "PORT-02".into(),
                signal_family: "freight_ports".into(),
                modality: Some("rf_ais".into()),
                measure: "berth_count".into(),
                raw_value: 12.0,
                raw_unit: None,
                temp_c: None,
                pressure_kpa: None,
                valid_time_s: T_DEC_01,
                known_time_s: T_DEC_01,
                source: "Tier1-Port".into(),
                tier: Some(1),
                gnss_skew_ns: Some(4_500),
                oscillator_drift_ns: Some(30),
                corrupt_signature: Some(false),
            },
            &signer,
        );
        assert!(spoof.accepted && spoof.quarantined);
    }

    #[test]
    fn m3_summation_hand_match_and_dedup_prevents_doubling() {
        let th = ThresholdSpec {
            id: "th1".into(),
            target: "TEST".into(),
            level: -3.0,
            kind: "test".into(),
            mechanism: "test".into(),
            evidence: "test".into(),
        };
        let f1 = ForceTerm {
            id: "f1".into(),
            target: "TEST".into(),
            cluster: "c1".into(),
            cause_key: "same_headline".into(),
            sign: -1.0,
            magnitude: 2.0,
            confidence_weight: 0.75,
            variance: 0.16,
            half_life_s: 86_400.0,
            valid_time_s: 0,
            known_time_s: 0,
            mechanism: "primary".into(),
            source_event_ids: vec![],
        };
        let eval_t = 86_400; // exactly 1 half-life -> decay = 0.5, S = -1 * 0.75 * 2.0 * 0.5 = -0.75
        let s_single = compute_running_sum("TEST", eval_t, &[f1.clone()], Some(&th));
        assert!((s_single.running_sum_s - (-0.75)).abs() < 1e-9);

        // Add exact duplicate with same cause_key -> sum MUST NOT double to -1.50!
        let mut f2 = f1.clone();
        f2.id = "f2".into();
        let s_dup = compute_running_sum("TEST", eval_t, &[f1, f2], Some(&th));
        assert!((s_dup.running_sum_s - (-0.75)).abs() < 1e-9);
    }

    #[test]
    fn m4_branch_bayes_update_sums_to_one_and_prunes() {
        let mut branches = vec![
            BranchNode {
                id: "b1".into(),
                parent_id: "root".into(),
                label: "Up".into(),
                assumptions: "".into(),
                weight: 0.5,
                prior_weight: 0.5,
                expected_shift_pct: 5.0,
                horizon_s: 3600,
                deciding_event: "".into(),
                affected_markets: vec![],
                known_time_s: 0,
                pruned: false,
            },
            BranchNode {
                id: "b2".into(),
                parent_id: "root".into(),
                label: "Down".into(),
                assumptions: "".into(),
                weight: 0.5,
                prior_weight: 0.5,
                expected_shift_pct: -10.0,
                horizon_s: 3600,
                deciding_event: "".into(),
                affected_markets: vec![],
                known_time_s: 0,
                pruned: false,
            },
        ];
        let mut l = std::collections::BTreeMap::new();
        l.insert("b1".into(), 9.9);
        l.insert("b2".into(), 0.05);
        let fan = update_and_normalize_branches(
            &mut branches,
            &[BranchEvidence {
                event_label: "decisive".into(),
                likelihoods: l,
            }],
            0.03,
        );
        assert!(fan.parent_weight_sums_ok);
        assert!(branches[1].pruned);
        assert!((branches[0].weight - 1.0).abs() < 1e-9);
    }

    #[test]
    fn m5_propagation_arrives_at_configured_lags() {
        let links = vec![PropagationLink {
            source_market: "BTC-USD".into(),
            target_market: "CYBER-ETF".into(),
            sign: -1.0,
            typical_lag_s: 180,
            strength: 0.5,
            mechanism: "rotation".into(),
        }];
        let res = propagate_shock("BTC-USD", -2.0, 1_000, &links, 2);
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].arrival_time_s, 1_180);
        assert!((res[0].signed_impact - 1.0).abs() < 1e-9);
    }

    #[test]
    fn m6_shapley_sums_to_event_and_m7_btc_dec_2026_pass_conditions() {
        let d2 = run_replay("btc-dec-2026", 2);
        let d1 = run_replay("btc-dec-2026", 1);
        let d3 = run_replay("btc-dec-2026", 3);
        let d5 = run_replay("btc-dec-2026", 5);
        let d6 = run_replay("btc-dec-2026", 6);

        // Pass condition 1: threshold distance shrinks before Dec 3 statement
        assert!(d2.running_sum.threshold_distance_d < d1.running_sum.threshold_distance_d || d2.running_sum.running_sum_s < d1.running_sum.running_sum_s);
        // Pass condition 2: attribution shows NSA statement as ONE major term (< 70%), Buffett as small term (< 15%)
        assert!(d3.shapley.efficiency_residual < 1e-9);
        let nsa_share = d3.shapley.shares.iter().find(|s| s.force_id == "f-nsa-crypto-warning").unwrap().share_of_event_pct;
        let buffett_share = d3.shapley.shares.iter().find(|s| s.force_id == "f-buffett-passing").unwrap().share_of_event_pct;
        assert!(nsa_share < 70.0 && nsa_share > 20.0);
        assert!(buffett_share < 15.0);
        // Pass condition 3: Nov payrolls enters only after Dec 5 release time
        assert!(!d3.running_sum.contributions.iter().any(|c| c.id == "f-nov-payrolls"));
        assert!(d5.running_sum.contributions.iter().any(|c| c.id == "f-nov-payrolls"));
        // Dec 6 collapses immediate break branch
        assert!(d6.branches.iter().any(|b| b.id == "br-immediate-break" && b.pruned));
        // Planner logged
        assert!(d3.planner_actions_count >= 2);
    }

    #[test]
    fn workload_classes_b_c_d_and_bridges() {
        let b = evaluate_class_b_gate(&ClassBGateRequest {
            symbol: "BTC-PERP".into(),
            side: "buy".into(),
            order_price: 53_100.0,
            reference_mid: 53_000.0,
            quantity: 5.0,
            open_notional_usd: 1_000_000.0,
            credit_limit_usd: 5_000_000.0,
            collar_bps: Some(50.0),
            max_order_notional_usd: Some(1_000_000.0),
            class_a_running_sum_s: -1.5,
            kill_switch_tripped: Some(false),
        });
        assert!(b.order_allowed && b.timing_ns.under_2us_budget);

        let c = revalue_class_c_book(&ClassCRevalueRequest {
            book_notional_usd: 10_000_000.0,
            spot_price: 53_000.0,
            strike_price: 55_000.0,
            annual_vol: 0.55,
            horizon_days: 5.0,
            stress_scenario: "crypto_deleveraging".into(),
            num_paths: Some(2_000),
            backend: Some("probabilistic".into()),
        });
        assert!(c.var_99_usd >= c.var_95_usd);

        let d = evaluate_class_d_treasury(&ClassDTreasuryRequest {
            entity_name: "Test Fund".into(),
            usd_balance: 4_000_000.0,
            eur_balance: 1_000_000.0,
            usdc_balance: 500_000.0,
            pending_inflow_usd: 200_000.0,
            pending_outflow_usd: 150_000.0,
            class_a_stress_flag: None,
            sweep_policy_cap_usd: Some(2_000_000.0),
            human_approved: Some(true),
        });
        assert_eq!(d.refresh_cadence_s, 60);

        let rep = run_replay("btc-dec-2026", 3);
        let tv = build_txscience_tv_export(&rep);
        assert_eq!(tv.ticker_feed.lanes.len(), 3);
        let stl = build_settlement_bundle(&rep);
        assert_eq!(stl.profile, "settlement-desk/1");
        assert!(stl.records[0].live_model_execution_forbidden);
    }
}
