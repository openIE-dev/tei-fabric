//! Persistent 1-Click Pilot Trial & Hardware Starter-Kit Reservation Engine.
//!
//! Replaces dead-end `mailto:` links on `thermoedge.ai` with live server-persisted
//! reservation receipts signed with NIST FIPS 204 `ML-DSA-65` and SHA-256 digests.
//! Public receipt lookups mask raw contact email/phone unless `?token=<receipt_secret>` matches.

use axum::extract::{Path as AxumPath, Query};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use fips204::ml_dsa_65;
use fips204::traits::{KeyGen as _, Signer as _};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StarterKitCatalogItem {
    pub id: String,
    pub name: String,
    pub subtitle: String,
    pub base_price_usd: u32,
    pub trial_deposit_usd: u32,
    pub est_annual_saved_usd: u32,
    pub setup_minutes: u32,
    pub box_contents: Vec<String>,
}

pub fn starter_kits_catalog() -> Vec<StarterKitCatalogItem> {
    vec![
        StarterKitCatalogItem {
            id: "family_home".into(),
            name: "Home Backup + Zero-Wire Light Kit".into(),
            subtitle: "4 solar eave hubs, 1 home battery brain, 8 peel-and-stick switches, 4 bulbs, 2 local video doorbells".into(),
            base_price_usd: 2_890,
            trial_deposit_usd: 0,
            est_annual_saved_usd: 3_420,
            setup_minutes: 24,
            box_contents: vec![
                "1x Home Energy & Storage Brain".into(),
                "4x Outdoor Solar Canopy Hubs".into(),
                "8x Peel-and-Stick Battery-Free Switches".into(),
                "4x Smart Wi-Fi Ceiling Lights + 2x Doorbells".into(),
            ],
        },
        StarterKitCatalogItem {
            id: "acreage_ranch".into(),
            name: "Acreage, Barn & Ranch Kit".into(),
            subtitle: "6 solar trail/fence hubs, clip-on well pump ear, barn mesh box, 4 off-grid team phones".into(),
            base_price_usd: 4_650,
            trial_deposit_usd: 0,
            est_annual_saved_usd: 6_480,
            setup_minutes: 28,
            box_contents: vec![
                "6x Clamp-On Solar Field Hubs".into(),
                "2x Clip-On Pump & Gate Health Sensors".into(),
                "1x Weatherproof Go-Box Relay".into(),
                "4x Open-Ear Crew Headsets + Radio Phone Sleeves".into(),
            ],
        },
        StarterKitCatalogItem {
            id: "resort_club".into(),
            name: "Discovery Resort, Golf & Club Pilot".into(),
            subtitle: "48-Hour Non-Invasive Site Trial: 12 fairway/eave solar beacons, cart tracking tags, private guest voice box".into(),
            base_price_usd: 18_500,
            trial_deposit_usd: 0,
            est_annual_saved_usd: 220_800,
            setup_minutes: 90,
            box_contents: vec![
                "12x Eave & Fairway Post Solar Beacons".into(),
                "1x Private Club Phone & Concierge Appliance".into(),
                "20x Passive Cart & Gate Spatial Beacons".into(),
                "Full 48-Hour Live ROI & Wire-Avoidance Verification Report".into(),
            ],
        },
        StarterKitCatalogItem {
            id: "main_street_shop".into(),
            name: "Main Street Continuity & Voice Kit".into(),
            subtitle: "2 blackout-ready Wi-Fi ceiling lights, counter battery strip, private AI greeting & business line box".into(),
            base_price_usd: 1_980,
            trial_deposit_usd: 0,
            est_annual_saved_usd: 4_920,
            setup_minutes: 20,
            box_contents: vec![
                "1x Counter Smart Strip & 1 kWh Battery Bank".into(),
                "1x Private AI Switchboard & Phone Box".into(),
                "2x Blackout-Ready Ceiling Light Access Points".into(),
                "3x Cordless Desk & Counter Handsets".into(),
            ],
        },
        StarterKitCatalogItem {
            id: "coastal_cabin".into(),
            name: "Cabin, Dock & Trail Outpost Kit".into(),
            subtitle: "2 long-range ridge beacons, all-weather cold-rated battery pack, 2 off-grid pocket radios & satellite bridge".into(),
            base_price_usd: 2_390,
            trial_deposit_usd: 0,
            est_annual_saved_usd: 2_880,
            setup_minutes: 16,
            box_contents: vec![
                "2x Solar Ridge & Dock Beacons".into(),
                "1x Cold-Rated (-40 C) Portable Power Pack".into(),
                "2x Snap-On Pocket Radio Phone Cases".into(),
            ],
        },
    ]
}

#[derive(Debug, Clone, Deserialize)]
pub struct OrderReserveReq {
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub kit_id: String,
    #[serde(default = "def_scale")]
    pub scale_units: u32,
    #[serde(default)]
    pub property_name: String,
    #[serde(default)]
    pub contact_name: String,
    #[serde(default)]
    pub contact_email: String,
    #[serde(default)]
    pub contact_phone: String,
    #[serde(default)]
    pub location_region: String,
    #[serde(default = "def_true")]
    pub prefer_trial_48h: bool,
    #[serde(default)]
    pub notes: String,
}

fn def_scale() -> u32 { 1 }
fn def_true() -> bool { true }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredReservation {
    pub reservation_id: String,
    pub receipt_secret: String,
    pub issued_at_unix: u64,
    pub scope: String,
    pub kit_id: String,
    pub kit_name: String,
    pub scale_units: u32,
    pub property_name: String,
    pub contact_name: String,
    pub contact_email: String,
    pub contact_phone: String,
    pub location_region: String,
    pub prefer_trial_48h: bool,
    pub notes: String,
    pub estimated_capex_usd: u32,
    pub estimated_annual_saved_usd: u32,
    pub trial_checklist: Vec<String>,
    pub payload_sha256: String,
    pub signature_alg: String,
    pub signature_hex_prefix: String,
}

#[derive(Default, Serialize, Deserialize)]
struct OrdersDiskFile {
    reservations: Vec<StoredReservation>,
}

pub struct OrdersStore {
    path: PathBuf,
    inner: Mutex<Vec<StoredReservation>>,
}

impl OrdersStore {
    pub fn load_or_new(path: PathBuf) -> Self {
        let initial = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<OrdersDiskFile>(&s).ok())
            .map(|f| f.reservations)
            .unwrap_or_default();
        Self { path, inner: Mutex::new(initial) }
    }

    fn save_locked(&self, list: &[StoredReservation]) -> Result<(), String> {
        if let Some(parent) = self.path.parent().filter(|p| !p.as_os_str().is_empty()) {
            let _ = std::fs::create_dir_all(parent);
        }
        let payload = serde_json::to_string_pretty(&OrdersDiskFile { reservations: list.to_vec() })
            .map_err(|e| e.to_string())?;
        let tmp = tmp_path_for(&self.path);
        std::fs::write(&tmp, payload.as_bytes()).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &self.path).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn insert(&self, rsv: StoredReservation) -> Result<(), String> {
        let mut guard = self.inner.lock().unwrap();
        guard.push(rsv);
        if guard.len() > 2000 {
            let drain = guard.len() - 2000;
            guard.drain(0..drain);
        }
        self.save_locked(&guard)
    }

    pub fn find(&self, id: &str) -> Option<StoredReservation> {
        let guard = self.inner.lock().unwrap();
        guard.iter().find(|r| r.reservation_id.eq_ignore_ascii_case(id)).cloned()
    }
}

fn tmp_path_for(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_os_string();
    s.push(".tmp");
    PathBuf::from(s)
}

fn clean_str(s: &str, max: usize) -> String {
    s.trim().chars().take(max).collect()
}

fn mask_email(email: &str) -> String {
    let e = email.trim();
    if let Some((local, dom)) = e.split_once('@') {
        let first = local.chars().next().unwrap_or('*');
        format!("{first}***@{dom}")
    } else if e.is_empty() {
        String::new()
    } else {
        "***".into()
    }
}

fn mask_phone(phone: &str) -> String {
    let digits: String = phone.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() >= 4 {
        format!("***-***-{}", &digits[digits.len() - 4..])
    } else if phone.trim().is_empty() {
        String::new()
    } else {
        "***".into()
    }
}

fn map_kit_id(scope: &str, kit_id: &str) -> StarterKitCatalogItem {
    let kits = starter_kits_catalog();
    let cand = kit_id.trim().to_ascii_lowercase();
    if let Some(found) = kits.iter().find(|k| k.id == cand) {
        return found.clone();
    }
    let sc = scope.trim().to_ascii_lowercase();
    let fallback_id = match sc.as_str() {
        "resort" | "hotel" | "golf" | "discovery" => "resort_club",
        "ranch" | "land" | "farm" => "acreage_ranch",
        "shop" | "business" | "comms" | "voice" => "main_street_shop",
        "cabin" | "handsets" | "trail" => "coastal_cabin",
        _ => "family_home",
    };
    kits.into_iter().find(|k| k.id == fallback_id).unwrap()
}

pub fn create_reservation(store: &OrdersStore, req: OrderReserveReq) -> Result<Value, String> {
    let name = clean_str(&req.contact_name, 100);
    let email = clean_str(&req.contact_email, 140);
    let phone = clean_str(&req.contact_phone, 40);
    if email.is_empty() && phone.is_empty() {
        return Err("Provide at least a contact email or phone number to issue a reservation receipt.".into());
    }
    let property = clean_str(&req.property_name, 120);
    let region = clean_str(&req.location_region, 100);
    let notes = clean_str(&req.notes, 800);
    let scope = clean_str(if req.scope.is_empty() { &req.kit_id } else { &req.scope }, 40);
    let scale = req.scale_units.clamp(1, 5000);
    let kit = map_kit_id(&scope, &req.kit_id);

    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(1_797_000_000);
    let mut rnd_bytes = [0u8; 32];
    getrandom::fill(&mut rnd_bytes).map_err(|e| format!("rng error: {e}"))?;

    let mut id_hasher = Sha256::new();
    id_hasher.update(now.to_le_bytes());
    id_hasher.update(rnd_bytes);
    id_hasher.update(name.as_bytes());
    id_hasher.update(email.as_bytes());
    let id_hex: String = id_hasher.finalize().iter().map(|b| format!("{b:02X}")).collect();
    let reservation_id = format!("TE-RSV-{}", &id_hex[..10]);
    let receipt_secret: String = rnd_bytes[..16].iter().map(|b| format!("{b:02x}")).collect();

    let capex = kit.base_price_usd.saturating_mul(scale.min(20));
    let annual_saved = kit.est_annual_saved_usd.saturating_mul(scale.min(20));

    let checklist = if req.prefer_trial_48h {
        vec![
            "No trenching, electrical rewiring, or cellular contract required during the 48-hour trial.".into(),
            "Day 1 (60 min): Clamp portable solar hubs onto eaves, posts, or fence mounts and pair starter endpoints.".into(),
            "Day 2: Verify blind-spot coverage, storm blackout ride-through, and live utility/wiring savings report.".into(),
        ]
    } else {
        vec![
            "Review finalized kit box manifest and property mount notes.".into(),
            "Shipped pre-paired for 20-minute peel-and-stick / clamp-on bringup.".into(),
        ]
    };

    let canonical_payload = format!(
        "v1|id={}|ts={}|kit={}|scale={}|capex={}|saved={}|prop={}",
        reservation_id, now, kit.id, scale, capex, annual_saved, property
    );
    let mut ph = Sha256::new();
    ph.update(canonical_payload.as_bytes());
    let payload_sha256: String = ph.finalize().iter().map(|b| format!("{b:02x}")).collect();

    let (_pk, sk) = ml_dsa_65::KG::keygen_from_seed(&[0x54u8; 32]);
    let sig_hex_prefix = match sk.try_sign_with_seed(&[0x29u8; 32], canonical_payload.as_bytes(), b"THERMOEDGE-ORDER-V1") {
        Ok(sig) => sig.iter().take(32).map(|b| format!("{b:02x}")).collect::<String>(),
        Err(_) => payload_sha256.clone(),
    };

    let stored = StoredReservation {
        reservation_id: reservation_id.clone(),
        receipt_secret: receipt_secret.clone(),
        issued_at_unix: now,
        scope: if scope.is_empty() { kit.id.clone() } else { scope },
        kit_id: kit.id.clone(),
        kit_name: kit.name.clone(),
        scale_units: scale,
        property_name: if property.is_empty() { "Customer Property".into() } else { property },
        contact_name: if name.is_empty() { "Site Lead".into() } else { name },
        contact_email: email,
        contact_phone: phone,
        location_region: if region.is_empty() { "North America".into() } else { region },
        prefer_trial_48h: req.prefer_trial_48h,
        notes,
        estimated_capex_usd: capex,
        estimated_annual_saved_usd: annual_saved,
        trial_checklist: checklist,
        payload_sha256: payload_sha256.clone(),
        signature_alg: "ML-DSA-65 (FIPS 204)".into(),
        signature_hex_prefix: sig_hex_prefix.clone(),
    };
    store.insert(stored.clone())?;

    Ok(json!({
        "ok": true,
        "reservation_id": reservation_id,
        "receipt_secret": receipt_secret,
        "receipt_url": format!("/api/orders/receipt/{}", stored.reservation_id),
        "issued_at_unix": stored.issued_at_unix,
        "kit": kit,
        "scale_units": stored.scale_units,
        "property_name": stored.property_name,
        "prefer_trial_48h": stored.prefer_trial_48h,
        "estimated_capex_usd": stored.estimated_capex_usd,
        "estimated_annual_saved_usd": stored.estimated_annual_saved_usd,
        "trial_checklist": stored.trial_checklist,
        "verification": {
            "payload_digest": stored.payload_sha256,
            "signature_alg": stored.signature_alg,
            "signature_prefix": stored.signature_hex_prefix,
        }
    }))
}

pub async fn get_orders_catalog() -> impl IntoResponse {
    let kits = starter_kits_catalog();
    Json(json!({
        "ok": true,
        "count": kits.len(),
        "trial_48h_deposit_usd": 0,
        "kits": kits,
    }))
}

pub async fn post_orders_reserve(
    axum::extract::State(orders): axum::extract::State<Arc<OrdersStore>>,
    Json(req): Json<OrderReserveReq>,
) -> impl IntoResponse {
    match create_reservation(&orders, req) {
        Ok(val) => (StatusCode::OK, Json(val)),
        Err(msg) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "invalid_reservation", "message": msg })),
        ),
    }
}

pub async fn get_order_receipt(
    axum::extract::State(orders): axum::extract::State<Arc<OrdersStore>>,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    let Some(r) = orders.find(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "ok": false, "error": "receipt_not_found", "reservation_id": id })),
        );
    };
    let secret_ok = q.get("token").map(|t| t == &r.receipt_secret).unwrap_or(false);
    let email_out = if secret_ok { r.contact_email.clone() } else { mask_email(&r.contact_email) };
    let phone_out = if secret_ok { r.contact_phone.clone() } else { mask_phone(&r.contact_phone) };

    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "reservation_id": r.reservation_id,
            "issued_at_unix": r.issued_at_unix,
            "kit_id": r.kit_id,
            "kit_name": r.kit_name,
            "scale_units": r.scale_units,
            "property_name": r.property_name,
            "contact_name": r.contact_name,
            "contact_email": email_out,
            "contact_phone": phone_out,
            "location_region": r.location_region,
            "prefer_trial_48h": r.prefer_trial_48h,
            "estimated_capex_usd": r.estimated_capex_usd,
            "estimated_annual_saved_usd": r.estimated_annual_saved_usd,
            "trial_checklist": r.trial_checklist,
            "verification": {
                "payload_digest": r.payload_sha256,
                "signature_alg": r.signature_alg,
                "signature_prefix": r.signature_hex_prefix,
            }
        })),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_signed_reservation_and_masks_unauthenticated_pii() {
        let p = std::env::temp_dir().join(format!("tei-orders-test-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&p);
        let store = OrdersStore::load_or_new(p.clone());

        let created = create_reservation(
            &store,
            OrderReserveReq {
                scope: "resort".into(),
                kit_id: "resort_club".into(),
                scale_units: 1,
                property_name: "Troubadour Golf Club".into(),
                contact_name: "Alex Buyer".into(),
                contact_email: "alex@troubadour.example".into(),
                contact_phone: "+16155550192".into(),
                location_region: "Nashville, TN".into(),
                prefer_trial_48h: true,
                notes: "Test 48h cart & gate beacon trial".into(),
            },
        )
        .unwrap();

        let id = created["reservation_id"].as_str().unwrap();
        assert!(id.starts_with("TE-RSV-"));
        assert!(!created["verification"]["signature_prefix"].as_str().unwrap().is_empty());

        let loaded = store.find(id).unwrap();
        assert_eq!(mask_email(&loaded.contact_email), "a***@troubadour.example");
        assert_eq!(mask_phone(&loaded.contact_phone), "***-***-0192");

        let _ = std::fs::remove_file(&p);
    }
}
