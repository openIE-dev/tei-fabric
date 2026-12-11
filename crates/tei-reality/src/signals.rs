#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

use crate::ledger::{NodeSigner, Observation, verify_canonical_signature};

/// All 7 Class A physical signal families from ThermoEdge Financial Edge Blueprint.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SignalFamily {
    FreightPorts,
    EnergyGrid,
    IndustrialOutput,
    AgricultureWeather,
    RetailMobility,
    ConstructionRealEstate,
    CommoditiesStorage,
}

impl SignalFamily {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::FreightPorts => "freight_ports",
            Self::EnergyGrid => "energy_grid",
            Self::IndustrialOutput => "industrial_output",
            Self::AgricultureWeather => "agriculture_weather",
            Self::RetailMobility => "retail_mobility",
            Self::ConstructionRealEstate => "construction_real_estate",
            Self::CommoditiesStorage => "commodities_storage",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::FreightPorts => "Freight & Ports",
            Self::EnergyGrid => "Energy & Grid",
            Self::IndustrialOutput => "Industrial Output",
            Self::AgricultureWeather => "Agriculture & Weather",
            Self::RetailMobility => "Retail & Mobility",
            Self::ConstructionRealEstate => "Construction & Real Estate",
            Self::CommoditiesStorage => "Commodities Storage",
        }
    }

    pub fn all() -> [Self; 7] {
        [
            Self::FreightPorts,
            Self::EnergyGrid,
            Self::IndustrialOutput,
            Self::AgricultureWeather,
            Self::RetailMobility,
            Self::ConstructionRealEstate,
            Self::CommoditiesStorage,
        ]
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FamilySpec {
    pub id: String,
    pub label: String,
    pub modalities: Vec<String>,
    pub example_assets: Vec<String>,
    pub lead_time_vs_official: String,
    pub stp_normalization: String,
    pub linked_markets: Vec<String>,
}

pub fn all_signal_families_catalog() -> Vec<FamilySpec> {
    vec![
        FamilySpec {
            id: "freight_ports".into(),
            label: "Freight & Ports".into(),
            modalities: vec!["RF AIS/UWB".into(), "Acoustic".into(), "Optical".into()],
            example_assets: vec!["Houston Ship Channel".into(), "Los Angeles / Long Beach".into(), "Suez / Red Sea Gate".into()],
            lead_time_vs_official: "4 to 14 days ahead of official customs/freight stats".into(),
            stp_normalization: "Tidal stage + berth wind-load correction on draft & dwell".into(),
            linked_markets: vec!["Dry Bulk".into(), "Container Rates".into(), "WTI / Brent".into()],
        },
        FamilySpec {
            id: "energy_grid".into(),
            label: "Energy & Grid".into(),
            modalities: vec!["Power-Line Frequency".into(), "Thermal".into(), "Acoustic Transformer".into()],
            example_assets: vec!["ERCOT Permian Bus".into(), "PJM Transmission Corridor".into(), "CAISO Solar Feeder".into()],
            lead_time_vs_official: "< 60 s vs 15-min/hourly settlement ISO posts".into(),
            stp_normalization: "Ambient dry-bulb & humidity derating on conductor ampacity".into(),
            linked_markets: vec!["Natural Gas".into(), "Power Forwards".into(), "Compute Loads".into()],
        },
        FamilySpec {
            id: "industrial_output".into(),
            label: "Industrial Output".into(),
            modalities: vec!["LWIR Thermal".into(), "Vibration".into(), "Power-Line Harmonics".into()],
            example_assets: vec!["Gulf Coast Ethylene Cracker".into(), "Midwest Blast Furnace".into(), "Cement Kiln".into()],
            lead_time_vs_official: "14 to 45 days ahead of ISM / Fed Industrial Production".into(),
            stp_normalization: "Thermal emissivity & windchill compensation to core kiln flux".into(),
            linked_markets: vec!["Industrial Equities".into(), "Base Metals".into(), "Refined Crack Spread".into()],
        },
        FamilySpec {
            id: "agriculture_weather".into(),
            label: "Agriculture & Weather".into(),
            modalities: vec!["Soil Dielectric".into(), "Optical NDVI".into(), "Environmental Barometry".into()],
            example_assets: vec!["Iowa Corn Belt".into(), "Kansas Winter Wheat".into(), "Mato Grosso Soy Belt".into()],
            lead_time_vs_official: "21 to 40 days ahead of USDA WASDE monthly release".into(),
            stp_normalization: "Temperature-compensated dielectric permittivity & vapor pressure deficit".into(),
            linked_markets: vec!["CBOT Corn".into(), "Hard Red Wheat".into(), "Soybean Crush".into()],
        },
        FamilySpec {
            id: "retail_mobility".into(),
            label: "Retail & Mobility".into(),
            modalities: vec!["Acoustic Axle".into(), "Passive RF Probe".into(), "Seismic Loop".into()],
            example_assets: vec!["Interstate Distribution Gate".into(), "Regional Rail Yard".into(), "Hub Depot".into()],
            lead_time_vs_official: "10 to 30 days ahead of Census Retail Sales / ATA Tonnage".into(),
            stp_normalization: "Axle-class thermal expansion & precipitation damping filter".into(),
            linked_markets: vec!["Consumer Discretionary".into(), "Diesel Rack".into(), "Railroads".into()],
        },
        FamilySpec {
            id: "construction_real_estate".into(),
            label: "Construction & Real Estate".into(),
            modalities: vec!["Vibration".into(), "Optical Crane Swing".into(), "Power-Line Draw".into()],
            example_assets: vec!["Data Center Campus Pad".into(), "Sunbelt Industrial Park".into(), "Quarry Crushing Line".into()],
            lead_time_vs_official: "15 to 45 days ahead of Census Housing Starts / Put-in-Place".into(),
            stp_normalization: "Subsurface ground resonance calibration against wind load".into(),
            linked_markets: vec!["Copper".into(), "Lumber".into(), "REITs & Cement".into()],
        },
        FamilySpec {
            id: "commodities_storage".into(),
            label: "Commodities Storage".into(),
            modalities: vec!["Thermal IR Level".into(), "Radar Ullage".into(), "Pressure / Temp".into()],
            example_assets: vec!["Cushing Crude Farm".into(), "Henry Hub Cavern".into(), "Rotterdam Gasoil Terminals".into()],
            lead_time_vs_official: "3 to 7 days ahead of EIA Weekly Petroleum Status Report".into(),
            stp_normalization: "API gravity & thermal expansion correction to 15.6 C / 101.325 kPa STP barrels".into(),
            linked_markets: vec!["WTI Front Spread".into(), "RBOB Gasoline".into(), "ULSD Heating Oil".into()],
        },
    ]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IngestRequest {
    pub entity_id: String,
    pub signal_family: String,
    pub modality: Option<String>,
    pub measure: String,
    pub raw_value: f64,
    pub raw_unit: Option<String>,
    pub temp_c: Option<f64>,
    pub pressure_kpa: Option<f64>,
    pub valid_time_s: i64,
    pub known_time_s: i64,
    pub source: String,
    pub tier: Option<u8>,
    pub gnss_skew_ns: Option<i64>,
    pub oscillator_drift_ns: Option<i64>,
    pub corrupt_signature: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IngestResult {
    pub accepted: bool,
    pub quarantined: bool,
    pub observation: Option<Observation>,
    pub error: Option<String>,
    pub compliance: ComplianceCheck,
    pub stp_formula: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComplianceCheck {
    pub mifid_ii_rts25_limit_ns: u64,
    pub observed_clock_accuracy_ns: u64,
    pub mifid_headroom_x: f64,
    pub finra_cat_limit_ns: u64,
    pub finra_cat_headroom_x: f64,
    pub spoof_defense_status: String,
}

/// Normalize raw reading to STP / calibrated SI equivalent while retaining the raw measurement.
pub fn normalize_to_stp(
    family: &str,
    measure: &str,
    raw_value: f64,
    temp_c: f64,
    pressure_kpa: f64,
) -> (f64, String, String, String) {
    match family {
        "commodities_storage" => {
            // Ideal gas / volumetric thermal expansion correction relative to 15.0 C / 101.325 kPa STP.
            let beta = 0.00085; // crude/hydrocarbon thermal expansion coefficient / C
            let stp = raw_value * (pressure_kpa / 101.325) / (1.0 + beta * (temp_c - 15.0));
            (
                stp,
                "stp_k_bbl".into(),
                format!("T={temp_c:.1}C P={pressure_kpa:.2}kPa -> STP 15C/101.325kPa"),
                format!("V_stp = V_raw * (P / 101.325) / (1 + 0.00085*(T - 15.0))"),
            )
        }
        "energy_grid" => {
            let ampacity_factor = (1.0 - 0.004 * (temp_c - 25.0)).clamp(0.72, 1.15);
            let stp = raw_value * ampacity_factor;
            (
                stp,
                "stp_mw_eq".into(),
                format!("Ambient={temp_c:.1}C derating={ampacity_factor:.4}"),
                "P_stp = P_raw * clamp(1 - 0.004*(T - 25.0), 0.72, 1.15)".into(),
            )
        }
        "industrial_output" => {
            let ambient_offset = 0.0025 * (temp_c - 20.0);
            let stp = (raw_value - ambient_offset).clamp(0.0, 1.25);
            (
                stp,
                "stp_util_ratio".into(),
                format!("Emissivity/ambient T={temp_c:.1}C compensated"),
                "U_stp = U_raw - 0.0025*(T - 20.0)".into(),
            )
        }
        "agriculture_weather" => {
            let vpd_adj = 1.0 + 0.012 * (temp_c - 22.0);
            let stp = (raw_value * vpd_adj).clamp(0.0, 100.0);
            (
                stp,
                "stp_moisture_idx".into(),
                format!("Soil T={temp_c:.1}C dielectric normalized"),
                "M_stp = M_raw * (1 + 0.012*(T - 22.0))".into(),
            )
        }
        _ => {
            // Default calibration normalization for freight, retail/mobility, construction.
            let env_adj = 1.0 + 0.0005 * (pressure_kpa - 101.325);
            let stp = raw_value * env_adj;
            (
                stp,
                format!("stp_{measure}"),
                format!("Standardized T={temp_c:.1}C P={pressure_kpa:.2}kPa"),
                "X_stp = X_raw * (1 + 0.0005*(P - 101.325))".into(),
            )
        }
    }
}

pub fn ingest_and_sign(req: &IngestRequest, signer: &NodeSigner) -> IngestResult {
    let tier = req.tier.unwrap_or(1).clamp(1, 4);
    let nominal_clock_ns = if tier == 1 { 1_000 } else { 100 };
    let gnss_skew_ns = req.gnss_skew_ns.unwrap_or(0);
    let osc_drift_ns = req.oscillator_drift_ns.unwrap_or(0);
    let delta_skew = (gnss_skew_ns - osc_drift_ns).abs();

    let (corrected_value, corrected_unit, conditions, stp_formula) = normalize_to_stp(
        &req.signal_family,
        &req.measure,
        req.raw_value,
        req.temp_c.unwrap_or(15.0),
        req.pressure_kpa.unwrap_or(101.325),
    );

    let mut obs = Observation {
        id: format!("obs-{}-{}", req.entity_id, req.known_time_s),
        entity_id: req.entity_id.clone(),
        signal_family: req.signal_family.clone(),
        modality: req.modality.clone().unwrap_or_else(|| "thermal".into()),
        measure: req.measure.clone(),
        raw_value: req.raw_value,
        raw_unit: req.raw_unit.clone().unwrap_or_else(|| "raw".into()),
        corrected_value,
        corrected_unit,
        conditions,
        valid_time_s: req.valid_time_s,
        known_time_s: req.known_time_s,
        source: req.source.clone(),
        tier,
        clock_accuracy_ns: nominal_clock_ns,
        gnss_skew_ns,
        pubkey_hex: signer.pubkey_hex.clone(),
        signature_hex: String::new(),
        verified: true,
        quarantined: false,
        quarantine_reason: None,
    };

    let msg = obs.canonical_message();
    let mut sig = signer.sign_canonical(&msg);
    if req.corrupt_signature.unwrap_or(false) {
        // Flip the final nibble deterministically to test cryptographic rejection.
        let mut chars: Vec<char> = sig.chars().collect();
        if let Some(last) = chars.last_mut() {
            *last = if *last == '0' { '1' } else { '0' };
        }
        sig = chars.into_iter().collect();
    }
    obs.signature_hex = sig.clone();

    let verified = verify_canonical_signature(&obs.pubkey_hex, &msg, &obs.signature_hex);
    let compliance = ComplianceCheck {
        mifid_ii_rts25_limit_ns: 100_000,
        observed_clock_accuracy_ns: nominal_clock_ns,
        mifid_headroom_x: 100_000.0 / nominal_clock_ns as f64,
        finra_cat_limit_ns: 50_000_000,
        finra_cat_headroom_x: 50_000_000.0 / nominal_clock_ns as f64,
        spoof_defense_status: if !verified {
            "REJECTED_BAD_SIGNATURE".into()
        } else if delta_skew > 1_000 {
            "QUARANTINED_GNSS_ANOMALY".into()
        } else {
            "PASS_WITH_OCXO_HOLDOVER".into()
        },
    };

    if !verified {
        obs.verified = false;
        return IngestResult {
            accepted: false,
            quarantined: false,
            observation: Some(obs),
            error: Some("ECDSA P-256 hardware signature verification failed; packet dropped before ledger insert".into()),
            compliance,
            stp_formula,
        };
    }

    if delta_skew > 1_000 {
        obs.quarantined = true;
        obs.quarantine_reason = Some(format!(
            "GNSS skew ({gnss_skew_ns} ns) diverged from local oscillator holdover ({osc_drift_ns} ns) by {delta_skew} ns (> 1000 ns limit); quarantined from market forces"
        ));
        return IngestResult {
            accepted: true,
            quarantined: true,
            observation: Some(obs),
            error: None,
            compliance,
            stp_formula,
        };
    }

    IngestResult {
        accepted: true,
        quarantined: false,
        observation: Some(obs),
        error: None,
        compliance,
        stp_formula,
    }
}
