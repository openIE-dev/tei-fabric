#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ledger::{ForceTerm, ThresholdSpec};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForceContribution {
    pub id: String,
    pub cluster: String,
    pub cause_key: String,
    pub mechanism: String,
    pub raw_signed: f64,
    pub decay_factor: f64,
    pub dedup_weight: f64,
    pub decayed_contribution: f64,
    pub share_pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunningSumState {
    pub target: String,
    pub eval_time_s: i64,
    pub running_sum_s: f64,
    pub sigma_s: f64,
    pub sigma_uncorrelated: f64,
    pub threshold_level: f64,
    pub threshold_distance_d: f64,
    pub velocity_ds_dt_per_day: f64,
    pub crossing_prob_1h: f64,
    pub crossing_prob_24h: f64,
    pub crossing_prob_72h: f64,
    pub alert_status: String,
    pub alert_reason: String,
    pub active_force_count: usize,
    pub deduplicated_cause_count: usize,
    pub contributions: Vec<ForceContribution>,
}

/// Computes S(t), correlated sigma_S(t), d(t), v(t), and threshold crossing probabilities.
/// Duplicated forces sharing the same non-empty `cause_key` share weight `1/k` so N duplicates
/// never multiply the running sum; forces in the same `cluster` correlate at rho = 0.85 so
/// uncertainty reflects shared origin without false 10x confidence gain.
pub fn compute_running_sum(
    target: &str,
    eval_time_s: i64,
    forces: &[ForceTerm],
    threshold: Option<&ThresholdSpec>,
) -> RunningSumState {
    let active: Vec<&ForceTerm> = forces
        .iter()
        .filter(|f| f.target == target && f.known_time_s <= eval_time_s)
        .collect();

    let mut cause_counts: BTreeMap<String, usize> = BTreeMap::new();
    for f in &active {
        let key = if f.cause_key.is_empty() {
            f.id.clone()
        } else {
            f.cause_key.clone()
        };
        *cause_counts.entry(key).or_insert(0) += 1;
    }

    struct TermEval<'a> {
        f: &'a ForceTerm,
        cause_key: String,
        decay: f64,
        dedup_w: f64,
        contrib: f64,
        sigma_eff: f64,
        ds_dt_s: f64,
    }

    let mut evaluated = Vec::with_capacity(active.len());
    let mut running_sum = 0.0_f64;
    let mut ds_dt_per_sec = 0.0_f64;
    let mut total_abs = 0.0_f64;

    for f in &active {
        let cause_key = if f.cause_key.is_empty() {
            f.id.clone()
        } else {
            f.cause_key.clone()
        };
        let count = *cause_counts.get(&cause_key).unwrap_or(&1) as f64;
        let dedup_w = 1.0 / count;
        let dt = (eval_time_s - f.valid_time_s).max(0) as f64;
        let hl = f.half_life_s.max(60.0);
        let decay = 2.0_f64.powf(-dt / hl);
        let sign = if f.sign >= 0.0 { 1.0 } else { -1.0 };
        let contrib = sign * f.confidence_weight * f.magnitude * decay * dedup_w;
        let sigma_eff = f.variance.max(0.0).sqrt() * decay * dedup_w;
        // d/dt of (C * 2^(-dt/hl)) = -ln(2)/hl * contrib
        let ds_dt_s = -(core::f64::consts::LN_2 / hl) * contrib;

        running_sum += contrib;
        ds_dt_per_sec += ds_dt_s;
        total_abs += contrib.abs();

        evaluated.push(TermEval {
            f,
            cause_key,
            decay,
            dedup_w,
            contrib,
            sigma_eff,
            ds_dt_s,
        });
    }

    // Correlated variance matrix across same-cluster forces (rho = 0.85 inside cluster).
    let mut var_corr = 0.0_f64;
    let mut var_uncorr = 0.0_f64;
    for (i, a) in evaluated.iter().enumerate() {
        var_uncorr += a.sigma_eff * a.sigma_eff;
        for (j, b) in evaluated.iter().enumerate() {
            let rho = if i == j {
                1.0
            } else if !a.f.cluster.is_empty() && a.f.cluster == b.f.cluster {
                0.85
            } else {
                0.0
            };
            var_corr += rho * a.sigma_eff * b.sigma_eff;
        }
    }

    let sigma_s = var_corr.max(1e-9).sqrt();
    let sigma_uncorrelated = var_uncorr.max(1e-9).sqrt();

    let threshold_level = threshold.map(|t| t.level).unwrap_or(-3.0);
    // Signed directional distance: positive means margin before crossing `threshold_level`,
    // negative or zero means threshold crossed (works whether threshold is negative downside or positive upside).
    let threshold_distance_d = if threshold_level < 0.0 {
        (running_sum - threshold_level) / sigma_s
    } else {
        (threshold_level - running_sum) / sigma_s
    };

    let velocity_ds_dt_per_day = ds_dt_per_sec * 86_400.0;
    let crossed = threshold_distance_d <= 0.0;

    let crossing_prob_1h = estimate_crossing_prob(running_sum, sigma_s, threshold_level, ds_dt_per_sec * 3_600.0, 0.15);
    let crossing_prob_24h = estimate_crossing_prob(running_sum, sigma_s, threshold_level, ds_dt_per_sec * 86_400.0, 0.35);
    let crossing_prob_72h = estimate_crossing_prob(running_sum, sigma_s, threshold_level, ds_dt_per_sec * 259_200.0, 0.55);

    let (alert_status, alert_reason) = if crossed {
        (
            "THRESHOLD_CROSSED".into(),
            format!("Running sum S(t)={running_sum:.3} breached threshold {threshold_level:.2} (d={threshold_distance_d:.2} sigma)"),
        )
    } else if threshold_distance_d < 1.0 {
        (
            "CRITICAL_PROXIMITY".into(),
            format!("Threshold distance compressed to d={threshold_distance_d:.2} sigma (< 1.0 sigma warning)"),
        )
    } else if threshold_distance_d < 2.0 {
        (
            "ELEVATED_PRESSURE".into(),
            format!("Active forces approaching threshold (d={threshold_distance_d:.2} sigma)"),
        )
    } else {
        (
            "NOMINAL".into(),
            format!("Sum S(t)={running_sum:.3} safely clear of threshold {threshold_level:.2} (d={threshold_distance_d:.2} sigma)"),
        )
    };

    let mut contributions: Vec<ForceContribution> = evaluated
        .into_iter()
        .map(|t| ForceContribution {
            id: t.f.id.clone(),
            cluster: t.f.cluster.clone(),
            cause_key: t.cause_key,
            mechanism: t.f.mechanism.clone(),
            raw_signed: (if t.f.sign >= 0.0 { 1.0 } else { -1.0 }) * t.f.confidence_weight * t.f.magnitude,
            decay_factor: t.decay,
            dedup_weight: t.dedup_w,
            decayed_contribution: t.contrib,
            share_pct: if total_abs > 1e-12 {
                (t.contrib.abs() / total_abs) * 100.0
            } else {
                0.0
            },
        })
        .collect();
    contributions.sort_by(|a, b| {
        b.decayed_contribution
            .abs()
            .partial_cmp(&a.decayed_contribution.abs())
            .unwrap_or(core::cmp::Ordering::Equal)
    });

    RunningSumState {
        target: target.into(),
        eval_time_s,
        running_sum_s: running_sum,
        sigma_s,
        sigma_uncorrelated,
        threshold_level,
        threshold_distance_d,
        velocity_ds_dt_per_day,
        crossing_prob_1h,
        crossing_prob_24h,
        crossing_prob_72h,
        alert_status,
        alert_reason,
        active_force_count: active.len(),
        deduplicated_cause_count: cause_counts.len(),
        contributions,
    }
}

fn estimate_crossing_prob(s: f64, sigma: f64, threshold: f64, drift: f64, horizon_diff: f64) -> f64 {
    let eff_sigma = (sigma * sigma + horizon_diff * horizon_diff).sqrt().max(1e-6);
    let projected = s + drift;
    let z = if threshold < 0.0 {
        (threshold - projected) / eff_sigma
    } else {
        (projected - threshold) / eff_sigma
    };
    normal_cdf(z).clamp(0.01, 0.99)
}

pub fn normal_cdf(x: f64) -> f64 {
    0.5 * (1.0 + erf_approx(x / core::f64::consts::SQRT_2))
}

fn erf_approx(x: f64) -> f64 {
    // Abramowitz & Stegun 7.1.26 (max error 1.5e-7)
    let sign = if x < 0.0 { -1.0 } else { 1.0 };
    let x = x.abs();
    let t = 1.0 / (1.0 + 0.3275911 * x);
    let y = 1.0
        - (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t + 0.254829592)
            * t
            * (-x * x).exp();
    sign * y
}
