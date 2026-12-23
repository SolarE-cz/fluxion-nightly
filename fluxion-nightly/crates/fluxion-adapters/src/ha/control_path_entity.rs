// Copyright (c) 2025 SOLARE S.R.O.
//
// This file is part of FluxION.
//
// Licensed under the Creative Commons Attribution-NonCommercial-NoDerivatives 4.0 International
// (CC BY-NC-ND 4.0). You may use and share this file for non-commercial purposes only and you may not
// create derivatives. See <https://creativecommons.org/licenses/by-nc-nd/4.0/>.
//
// This software is provided "AS IS", without warranty of any kind.
//
// For commercial licensing, please contact: info@solare.cz

//! `sensor.fluxion_control_path`: whether FluxION drives the inverter with direct VPP
//! (`direct_vpp`), with the EEPROM mode writes (`eeprom`) or not at all (`off`), and how many
//! EEPROM writes it sent, and whether the inverters can be read. The fleet reporter reads it for the CRM.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use bevy_ecs::prelude::*;
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use tracing::warn;

use crate::ha::dashboard_entities::{payload_hash, should_publish};
use crate::ha::plugin::HaClientResource;
use fluxion_core::control_writes::{
    ControlPathReport, ControlWriteLog, InverterReadHealth, WriteCounts, control_path_report,
};
use fluxion_core::vpp::VppPathState;
use fluxion_core::{DebugModeConfig, SystemConfig};

pub const CONTROL_PATH_ENTITY: &str = "sensor.fluxion_control_path";
const CONTROL_PATH_FRIENDLY_NAME: &str = "FluxION control path";

/// How often the payload is rebuilt
const EVALUATE_INTERVAL: Duration = Duration::from_secs(60);

/// The state and attributes of [`CONTROL_PATH_ENTITY`]
#[must_use]
pub fn control_path_payload(
    report: &ControlPathReport,
    counts: &WriteCounts,
    health: &InverterReadHealth,
    debug: bool,
) -> (String, Value) {
    let time = |t: Option<DateTime<Utc>>| t.map(|t| t.to_rfc3339());
    (
        report.path.as_str().to_owned(),
        json!({
            "path_description": report.description,
            "vpp_modes": report.vpp_modes,
            "no_mode8": report.no_mode8,
            "reason": report.reason,
            "debug_mode": debug,
            "eeprom_writes_24h": counts.eeprom_writes_24h,
            "eeprom_writes_24h_capped": counts.eeprom_writes_24h_capped,
            "counting_since": time(counts.counting_since),
            "eeprom_writes_total": counts.eeprom_writes_total,
            "last_eeprom_write": time(counts.last_eeprom_write),
            "last_vpp_write": time(counts.last_vpp_write),
            "inverters_live": health.live,
            "inverters_not_live_since": time(health.not_live_since),
        }),
    )
}

/// Hash of the payload without `last_vpp_write`: a VPP keep-alive every minute does not
/// republish the entity on its own (the forced 15 min refresh carries it)
#[must_use]
pub fn change_hash(state: &str, attributes: &Value) -> u64 {
    let mut attributes = attributes.clone();
    if let Value::Object(map) = &mut attributes {
        map.remove("last_vpp_write");
    }
    payload_hash(state, &attributes)
}

/// What HA has acknowledged: the hash and time of the last successful publish
#[derive(Debug, Default, Clone, Copy)]
struct Acked {
    hash: Option<u64>,
    sent: Option<Instant>,
}

/// Mutable state of [`publish_control_path_system`]
#[derive(Resource, Default)]
pub struct ControlPathPublishState {
    last_evaluate: Option<Instant>,
    /// Updated by the publish task only when HA accepted the payload, so a failed publish is
    /// sent again at the next evaluation
    acked: Arc<Mutex<Acked>>,
    in_flight: Arc<AtomicBool>,
}

/// Update system: publish [`CONTROL_PATH_ENTITY`] when it changed, or every 15 minutes
pub fn publish_control_path_system(
    mut state: ResMut<ControlPathPublishState>,
    ha_client: Option<Res<HaClientResource>>,
    system_config: Option<Res<SystemConfig>>,
    debug_mode: Option<Res<DebugModeConfig>>,
    vpp_path: Option<Res<VppPathState>>,
    write_log: Option<Res<ControlWriteLog>>,
    read_health: Option<Res<InverterReadHealth>>,
) {
    let (Some(client), Some(system_config), Some(write_log)) =
        (ha_client, system_config, write_log)
    else {
        return;
    };
    let now_instant = Instant::now();
    if state
        .last_evaluate
        .is_some_and(|t| now_instant.duration_since(t) < EVALUATE_INTERVAL)
    {
        return;
    }
    state.last_evaluate = Some(now_instant);

    let path = vpp_path.as_deref().map(VppPathState::get);
    let report = control_path_report(&system_config.control_config, path.as_ref());
    let counts = write_log.counts(Utc::now());
    let debug = debug_mode.as_ref().is_some_and(|d| d.enabled);
    let health = read_health.as_deref().copied().unwrap_or_default();
    let (value, mut attributes) = control_path_payload(&report, &counts, &health, debug);
    let hash = change_hash(&value, &attributes);
    if state.in_flight.load(Ordering::Acquire) {
        return;
    }
    let mut acked = *state.acked.lock();
    if !should_publish(&mut acked.hash, &mut acked.sent, hash, now_instant) {
        return;
    }
    if let Value::Object(map) = &mut attributes {
        map.insert(
            "friendly_name".to_owned(),
            json!(CONTROL_PATH_FRIENDLY_NAME),
        );
        map.insert("icon".to_owned(), json!("mdi:memory"));
    }
    let client = client.0.clone();
    let shared = Arc::clone(&state.acked);
    let in_flight = Arc::clone(&state.in_flight);
    in_flight.store(true, Ordering::Release);
    tokio::spawn(async move {
        match client
            .set_state(CONTROL_PATH_ENTITY, &value, attributes)
            .await
        {
            Ok(()) => *shared.lock() = acked,
            Err(e) => warn!(
                "⚠️ Failed to publish {} (retried in {} s): {}",
                CONTROL_PATH_ENTITY,
                EVALUATE_INTERVAL.as_secs(),
                e
            ),
        }
        in_flight.store(false, Ordering::Release);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use fluxion_core::control_writes::ControlPath;

    fn direct() -> ControlPathReport {
        ControlPathReport {
            path: ControlPath::DirectVpp,
            description: "direct VPP (modes 1-7, no mode 8: ultra)".to_owned(),
            vpp_modes: Some("modes_1_7"),
            no_mode8: vec!["ultra".to_owned()],
            reason: None,
        }
    }

    fn counts(vpp: &str) -> WriteCounts {
        WriteCounts {
            eeprom_writes_24h: 1,
            eeprom_writes_24h_capped: false,
            counting_since: Some("2026-12-01T00:00:00Z".parse().unwrap()),
            eeprom_writes_total: 42,
            last_eeprom_write: Some("2026-12-16T10:00:00Z".parse().unwrap()),
            last_vpp_write: Some(vpp.parse().unwrap()),
        }
    }

    #[test]
    fn payload_carries_path_and_counts() {
        let (state, attrs) = control_path_payload(
            &direct(),
            &counts("2026-12-16T11:00:00Z"),
            &InverterReadHealth::default(),
            false,
        );
        assert_eq!(state, "direct_vpp");
        assert_eq!(attrs["vpp_modes"], "modes_1_7");
        assert_eq!(attrs["no_mode8"], json!(["ultra"]));
        assert_eq!(attrs["reason"], Value::Null);
        assert_eq!(attrs["eeprom_writes_24h"], 1);
        assert_eq!(attrs["eeprom_writes_total"], 42);
        assert_eq!(attrs["last_eeprom_write"], "2026-12-16T10:00:00+00:00");
        assert_eq!(attrs["last_vpp_write"], "2026-12-16T11:00:00+00:00");
        assert_eq!(
            attrs["path_description"],
            "direct VPP (modes 1-7, no mode 8: ultra)"
        );
    }

    #[test]
    fn eeprom_payload_carries_the_reason() {
        let report = ControlPathReport {
            path: ControlPath::Eeprom,
            description: "EEPROM mode writes (old integration)".to_owned(),
            vpp_modes: None,
            no_mode8: vec![],
            reason: Some("old integration".to_owned()),
        };
        let (state, attrs) = control_path_payload(
            &report,
            &counts("2026-12-16T11:00:00Z"),
            &InverterReadHealth::default(),
            true,
        );
        assert_eq!(state, "eeprom");
        assert_eq!(attrs["reason"], "old integration");
        assert_eq!(attrs["vpp_modes"], Value::Null);
        assert_eq!(attrs["debug_mode"], true);
    }

    #[test]
    fn a_vpp_keep_alive_alone_does_not_change_the_hash() {
        let (s1, a1) = control_path_payload(
            &direct(),
            &counts("2026-12-16T11:00:00Z"),
            &InverterReadHealth::default(),
            false,
        );
        let (s2, a2) = control_path_payload(
            &direct(),
            &counts("2026-12-16T11:01:00Z"),
            &InverterReadHealth::default(),
            false,
        );
        assert_eq!(change_hash(&s1, &a1), change_hash(&s2, &a2));

        let mut more = counts("2026-12-16T11:01:00Z");
        more.eeprom_writes_total += 1;
        let (s3, a3) =
            control_path_payload(&direct(), &more, &InverterReadHealth::default(), false);
        assert_ne!(change_hash(&s1, &a1), change_hash(&s3, &a3));
    }

    #[test]
    fn payload_carries_inverter_liveness_with_json_types() {
        let c = counts("2026-12-16T11:00:00Z");
        let (_, attrs) = control_path_payload(&direct(), &c, &InverterReadHealth::default(), false);
        assert_eq!(attrs["inverters_live"], Value::Null);
        assert_eq!(attrs["inverters_not_live_since"], Value::Null);

        let mut health = InverterReadHealth::default();
        health.record(false, "2026-12-19T10:00:05Z".parse().unwrap());
        let (s2, a2) = control_path_payload(&direct(), &c, &health, false);
        assert_eq!(a2["inverters_live"], json!(false));
        assert_eq!(a2["inverters_not_live_since"], "2026-12-19T10:00:05+00:00");

        // A further failure changes nothing, so nothing is republished
        health.record(false, "2026-12-19T10:00:10Z".parse().unwrap());
        let (s3, a3) = control_path_payload(&direct(), &c, &health, false);
        assert_eq!(change_hash(&s2, &a2), change_hash(&s3, &a3));

        health.record(true, "2026-12-19T10:00:15Z".parse().unwrap());
        let (s4, a4) = control_path_payload(&direct(), &c, &health, false);
        assert_eq!(a4["inverters_live"], json!(true));
        assert_eq!(a4["inverters_not_live_since"], Value::Null);
        assert_ne!(change_hash(&s3, &a3), change_hash(&s4, &a4));
    }
}
