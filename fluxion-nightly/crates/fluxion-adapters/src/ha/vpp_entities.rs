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

//! Direct VPP entities of one inverter, resolved by the solax-modbus entity key.
//!
//! solax-modbus 2026.12.01 moved the direct VPP entities to a "Remote Control Direct"
//! sub-device, so a new entity's id is no longer `<prefix>_<key>`: it follows the device and
//! entity names (`number.solax_remote_control_direct_timeout_mode_8`). An entity that already
//! existed keeps its id. The stable identity is the entity registry `unique_id`,
//! `"<hub name>_<key>"` on platform `solax_modbus`. Entities are resolved through the registry
//! (websocket `config/entity_registry/list`), scoped to the config entry of the inverter's
//! anchor entity, so parallel units and other hubs never mix. Without a readable registry the
//! ids are today's `<prefix>_<key>`.
//!
//! The same release took modes 8/9 off the modes 1–7 select (`modbus_power_control_direct`,
//! 0x7C): they are only on `remote_control_power_control_mode_direct` (0xA0), and the mode 8
//! duration and NextMotion became `remotecontrol_timeout_8_direct` and the select
//! `remotecontrol_next_motion_8_direct`. [`Layout`] tells the two apart per inverter.

use crate::ha::client::HomeAssistantClient;
use crate::ha::errors::{HaError, HaResult};
use crate::ha::types::HaEntityState;
use fluxion_core::vpp::VppCommand;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tracing::{debug, info, warn};

/// The integration's platform in the entity registry
pub const PLATFORM: &str = "solax_modbus";
/// Modes 0–7 select (holding 0x7C); offers modes 8/9 too before 2026.12.01
pub const KEY_MODE_1_7: &str = "modbus_power_control_direct";
/// Modes 0/8/9 select (holding 0xA0)
pub const KEY_MODE_8_9: &str = "remote_control_power_control_mode_direct";
/// Read-back sensor of the active mode (input 0x100), on the main device in every release
pub const KEY_READBACK: &str = "modbus_power_control";
/// 2026.12.01: mode 8 duration (s)
pub const KEY_TIMEOUT_8: &str = "remotecontrol_timeout_8_direct";
/// 2026.12.01: mode 8 NextMotion select (0xA0 "VPP Off", 0xA1 "Mode 6")
pub const KEY_NEXT_MOTION_8: &str = "remotecontrol_next_motion_8_direct";
/// Target-set-type selects (modes 1–7, modes 8/9)
pub const KEY_TARGET_SET_TYPE_1_7: &str = "remote_control_target_set_type_direct";
pub const KEY_TARGET_SET_TYPE_8_9: &str = "power_control_mode_target_set_type_direct";
/// The mode 8 option FluxION selects
pub const MODE8_OPTION: &str = "Individual Setting - Duration Mode";
/// NextMotion 0xA0: exit VPP to the basic work mode when the duration ends
pub const NEXT_MOTION_VPP_OFF: &str = "VPP Off";
/// NextMotion 0xA1: continue in mode 6
pub const NEXT_MOTION_MODE_6: &str = "Mode 6";

/// Keys whose entity is a select (every other direct key but the read-back is a number)
const SELECT_KEYS: [&str; 5] = [
    KEY_MODE_1_7,
    KEY_MODE_8_9,
    KEY_TARGET_SET_TYPE_1_7,
    KEY_TARGET_SET_TYPE_8_9,
    KEY_NEXT_MOTION_8,
];

/// Anchor entities tried in order to find the inverter's hub name and config entry: their
/// entity ids are the same in every release (the read-back stays on the main device; an
/// existing select keeps its id).
const ANCHOR_KEYS: [&str; 3] = [KEY_READBACK, KEY_MODE_1_7, KEY_TARGET_SET_TYPE_1_7];

/// A resolution is used for this long, then read again (an integration upgraded under a running
/// FluxION leaves its old entities as unavailable orphans that still take service calls).
const RESOLVED_TTL: Duration = Duration::from_secs(600);
/// A resolution without a readable select option list is retried after this
const UNSURE_TTL: Duration = Duration::from_secs(60);

/// How an inverter's direct VPP entities are laid out
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// solax-modbus 2026.10.01–2026.11.x: every mode on the modes 1–7 select; mode 8 duration
    /// `remotecontrol_duration_8_direct`, NextMotion number `remotecontrol_timeout_8_9_direct`
    Legacy,
    /// solax-modbus 2026.12.01+: modes 8/9 only on the 0xA0 select; mode 8 duration
    /// `remotecontrol_timeout_8_direct`, NextMotion select `remotecontrol_next_motion_8_direct`
    Split,
}

impl std::fmt::Display for Layout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Legacy => "legacy (solax-modbus 2026.10-2026.11: modes 0-9 on one select)",
            Self::Split => {
                "split (solax-modbus 2026.12+: mode 8 on the 0xA0 select, modes 0-7 on 0x7C)"
            }
        })
    }
}

/// One mode 8 (or modes 4–7) parameter write
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParamWrite {
    Number { entity_id: String, value: i64 },
    Select { entity_id: String, option: String },
}

impl ParamWrite {
    #[must_use]
    pub fn entity_id(&self) -> &str {
        match self {
            Self::Number { entity_id, .. } | Self::Select { entity_id, .. } => entity_id,
        }
    }
}

/// Where the entity ids came from
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// The registry, scoped to this config entry and hub name
    Registry { config_entry: String, hub: String },
    /// `<prefix>_<key>` (registry unreadable or the anchor not in it): the reason
    Fallback(String),
}

/// The direct VPP entities of one inverter
#[derive(Debug, Clone)]
pub struct VppEntities {
    sensor_prefix: String,
    control_prefix: String,
    /// key -> entity ids with that unique id (one per domain at most)
    ids: HashMap<String, Vec<String>>,
    pub source: Source,
    pub layout: Layout,
    /// Options of the modes 1–7 and modes 8/9 selects (empty when unknown or missing)
    options_1_7: Vec<String>,
    options_8_9: Vec<String>,
    /// The option lists were read (else the layout is a guess, retried sooner)
    sure: bool,
}

/// Lower case letters and digits only: "Push Power-Positive/Negative Mode" (2026.10) and
/// "Push Power - Positive/Negative Mode" (2026.12) compare equal.
fn normalized(label: &str) -> String {
    label
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn offers(options: &[String], label: &str) -> bool {
    let wanted = normalized(label);
    options.iter().any(|o| normalized(o) == wanted)
}

/// The option of `options` that spells `label` (spacing and dashes aside); `label` itself when
/// none does or the list is unknown
fn pick_option(options: &[String], label: &str) -> String {
    let wanted = normalized(label);
    options
        .iter()
        .find(|o| normalized(o) == wanted)
        .cloned()
        .unwrap_or_else(|| label.to_owned())
}

fn domain_of(key: &str) -> &'static str {
    if key == KEY_READBACK {
        "sensor"
    } else if SELECT_KEYS.contains(&key) {
        "select"
    } else {
        "number"
    }
}

/// The select's `options` attribute, if it has one
fn options_of(state: Option<&HaEntityState>) -> Option<Vec<String>> {
    let options = state?.attributes.get("options")?.as_array()?;
    Some(
        options
            .iter()
            .filter_map(|o| o.as_str().map(str::to_owned))
            .collect(),
    )
}

/// Layout from the two selects' options: split when the modes 1–7 select does not offer mode 8.
/// The 0xA0 select must offer it to run mode 8; without it the inverter runs modes 1–7 (its
/// mode 8 entities are reported missing). An unknown option list keeps today's layout.
fn detect_layout(options_1_7: Option<&[String]>) -> Layout {
    match options_1_7 {
        Some(options) if !options.is_empty() && !offers(options, MODE8_OPTION) => Layout::Split,
        _ => Layout::Legacy,
    }
}

impl VppEntities {
    /// Today's `<prefix>_<key>` ids, legacy layout (no registry, no option lists)
    #[must_use]
    pub fn fallback(sensor_prefix: &str, control_prefix: &str, reason: &str) -> Self {
        Self {
            sensor_prefix: sensor_prefix.to_owned(),
            control_prefix: control_prefix.to_owned(),
            ids: HashMap::new(),
            source: Source::Fallback(reason.to_owned()),
            layout: Layout::Legacy,
            options_1_7: Vec::new(),
            options_8_9: Vec::new(),
            sure: false,
        }
    }

    /// Entity id of `key`: the registry's when it has one in the right domain, else
    /// `<domain>.<prefix>_<key>` (sensor prefix for the read-back, control prefix otherwise)
    #[must_use]
    pub fn id(&self, key: &str) -> String {
        let domain = domain_of(key);
        let dotted = format!("{domain}.");
        if let Some(id) = self
            .ids
            .get(key)
            .and_then(|ids| ids.iter().find(|id| id.starts_with(&dotted)))
        {
            return id.clone();
        }
        let prefix = if domain == "sensor" {
            &self.sensor_prefix
        } else {
            &self.control_prefix
        };
        format!("{domain}.{}_{key}", prefix.replace('.', "_"))
    }

    /// Whether the registry resolved `key` (in its domain)
    #[must_use]
    pub fn resolved(&self, key: &str) -> bool {
        let dotted = format!("{}.", domain_of(key));
        self.ids
            .get(key)
            .is_some_and(|ids| ids.iter().any(|id| id.starts_with(&dotted)))
    }

    /// The read-back sensor (input 0x100)
    #[must_use]
    pub fn readback(&self) -> String {
        self.id(KEY_READBACK)
    }

    /// The target-set-type selects (modes 1–7, modes 8/9)
    #[must_use]
    pub fn target_set_type_selects(&self) -> [String; 2] {
        [
            self.id(KEY_TARGET_SET_TYPE_1_7),
            self.id(KEY_TARGET_SET_TYPE_8_9),
        ]
    }

    /// The write of one FluxION parameter (`VppCommand::parameters` key and value). Split
    /// layout: the mode 8 duration goes to `remotecontrol_timeout_8_direct` and the NextMotion
    /// (160 = 0xA0, exit VPP) to the `remotecontrol_next_motion_8_direct` select.
    #[must_use]
    pub fn parameter(&self, key: &str, value: i64) -> ParamWrite {
        match (self.layout, key) {
            (Layout::Split, "duration_8") => ParamWrite::Number {
                entity_id: self.id(KEY_TIMEOUT_8),
                value,
            },
            (Layout::Split, "timeout_8_9") => ParamWrite::Select {
                entity_id: self.id(KEY_NEXT_MOTION_8),
                option: if value == 0xA1 {
                    NEXT_MOTION_MODE_6
                } else {
                    NEXT_MOTION_VPP_OFF
                }
                .to_owned(),
            },
            _ => ParamWrite::Number {
                entity_id: self.id(&format!("remotecontrol_{key}_direct")),
                value,
            },
        }
    }

    /// The select and option that activate `command`: mode 8 on the 0xA0 select in the split
    /// layout, every other mode (and mode 8 in the legacy layout) on the modes 1–7 select. The
    /// option is spelled as the entity offers it (2026.12.01 renamed mode 4's).
    #[must_use]
    pub fn mode_select(&self, command: VppCommand) -> (String, String) {
        if self.layout == Layout::Split && matches!(command, VppCommand::PvAndBattery { .. }) {
            (
                self.id(KEY_MODE_8_9),
                pick_option(&self.options_8_9, MODE8_OPTION),
            )
        } else {
            (
                self.id(KEY_MODE_1_7),
                pick_option(&self.options_1_7, command.select_option()),
            )
        }
    }

    fn parameter_ids(&self, commands: &[VppCommand]) -> Vec<String> {
        let mut ids: Vec<String> = commands
            .iter()
            .flat_map(|c| c.parameters())
            .map(|(key, value)| self.parameter(key, value).entity_id().to_owned())
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// The entities of modes 1–7 every direct VPP inverter needs: the mode select, the modes
    /// 1–7 target-set-type select, the numbers of modes 4, 6 and 7, and the read-back sensor
    #[must_use]
    pub fn base_entities(&self) -> Vec<String> {
        let mut entities = vec![self.id(KEY_MODE_1_7), self.id(KEY_TARGET_SET_TYPE_1_7)];
        entities
            .extend(self.parameter_ids(&[VppCommand::ChargeOnly, VppCommand::Push { push_w: 0 }]));
        entities.push(self.readback());
        entities
    }

    /// The mode 8 entities of this layout: the modes 8/9 target-set-type select and the
    /// parameters (PV limit, push, duration, NextMotion), and in the split layout the 0xA0
    /// mode select
    #[must_use]
    pub fn mode8_entities(&self) -> Vec<String> {
        let mut entities = vec![self.id(KEY_TARGET_SET_TYPE_8_9)];
        entities.extend(self.parameter_ids(&[VppCommand::PvAndBattery {
            pv_limit_w: 0,
            push_w: 0,
        }]));
        if self.layout == Layout::Split {
            entities.push(self.id(KEY_MODE_8_9));
        }
        entities
    }

    /// Every entity direct VPP uses on an inverter with mode 8
    #[must_use]
    pub fn required_entities(&self) -> Vec<String> {
        let mut entities = self.base_entities();
        entities.extend(self.mode8_entities());
        entities
    }

    /// Split layout without mode 8 on the 0xA0 select (missing or not offering it): a problem
    /// for mode 8 even when its parameter entities exist
    #[must_use]
    pub fn mode8_select_missing(&self) -> bool {
        self.layout == Layout::Split && self.sure && !offers(&self.options_8_9, MODE8_OPTION)
    }

    /// The mode select option lists were read
    #[must_use]
    pub fn sure(&self) -> bool {
        self.sure
    }
}

/// An entity registry entry, as far as resolution needs it
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryEntry {
    pub entity_id: String,
    pub unique_id: String,
    pub platform: String,
    pub config_entry_id: Option<String>,
    pub disabled: bool,
}

/// Parse `config/entity_registry/list`; entries without an entity id, unique id or platform
/// are skipped (never a reason to drop the whole list)
#[must_use]
pub fn parse_registry(result: &Value) -> Vec<RegistryEntry> {
    let Some(entries) = result.as_array() else {
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(|e| {
            let text = |field: &str| e.get(field).and_then(Value::as_str).map(str::to_owned);
            Some(RegistryEntry {
                entity_id: text("entity_id")?,
                unique_id: text("unique_id")?,
                platform: text("platform")?,
                config_entry_id: text("config_entry_id"),
                disabled: e.get("disabled_by").is_some_and(|d| !d.is_null()),
            })
        })
        .collect()
}

/// The inverter's entities in `registry`: the hub name and config entry from the first anchor
/// whose (today's) entity id is in it, then every enabled `solax_modbus` entity of that config
/// entry whose unique id is `<hub>_<key>`. `None` when no anchor is found.
#[must_use]
pub fn scope_registry(
    registry: &[RegistryEntry],
    sensor_prefix: &str,
    control_prefix: &str,
) -> Option<(String, String, HashMap<String, Vec<String>>)> {
    let probe = VppEntities::fallback(sensor_prefix, control_prefix, "");
    let (config_entry, hub) = ANCHOR_KEYS.iter().find_map(|key| {
        let anchor_id = probe.id(key);
        let entry = registry
            .iter()
            .find(|e| e.platform == PLATFORM && e.entity_id == anchor_id)?;
        let hub = entry.unique_id.strip_suffix(&format!("_{key}"))?;
        Some((entry.config_entry_id.clone()?, hub.to_owned()))
    })?;
    let hub_prefix = format!("{hub}_");
    let mut ids: HashMap<String, Vec<String>> = HashMap::new();
    for entry in registry {
        if entry.platform != PLATFORM
            || entry.disabled
            || entry.config_entry_id.as_deref() != Some(config_entry.as_str())
        {
            continue;
        }
        if let Some(key) = entry.unique_id.strip_prefix(&hub_prefix) {
            ids.entry(key.to_owned())
                .or_default()
                .push(entry.entity_id.clone());
        }
    }
    Some((config_entry, hub, ids))
}

/// Read the entity registry over the websocket (one call)
async fn read_registry(url: &str, token: &str) -> HaResult<Vec<RegistryEntry>> {
    let mut session = crate::ha::ws::HaWsSession::connect(url, token).await?;
    let result = session
        .call(json!({ "type": "config/entity_registry/list" }))
        .await?;
    if !result.is_array() {
        return Err(HaError::InvalidResponse(
            "config/entity_registry/list did not return a list".to_owned(),
        ));
    }
    Ok(parse_registry(&result))
}

struct Cached {
    entities: Arc<VppEntities>,
    at: Instant,
}

/// Resolved direct VPP entities per inverter, shared by the startup check and the adapter
pub struct VppEntityCache {
    /// Websocket URL of the registry; `None`: never read (today's ids)
    registry_url: Option<String>,
    entries: Mutex<HashMap<String, Cached>>,
    /// Layout and source last logged per inverter (logged once, and again on a change)
    logged: Mutex<HashMap<String, (Layout, bool)>>,
    /// Registry-only lookups per sensor prefix (any key of the inverter's config entry)
    by_prefix: Mutex<HashMap<String, RegistryIds>>,
}

/// One registry-only lookup: the inverter's `key -> entity ids` (`None`: no anchor or no
/// readable registry), and when it was read
struct RegistryIds {
    ids: Option<HashMap<String, Vec<String>>>,
    at: Instant,
}

impl std::fmt::Debug for VppEntityCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VppEntityCache")
            .field("registry_url", &self.registry_url)
            .finish_non_exhaustive()
    }
}

fn cache_key(sensor_prefix: &str, control_prefix: &str) -> String {
    format!("{sensor_prefix}\u{1f}{control_prefix}")
}

impl VppEntityCache {
    /// A cache reading the registry at `registry_url` (`None`: today's ids only)
    #[must_use]
    pub fn new(registry_url: Option<String>) -> Self {
        Self {
            registry_url,
            entries: Mutex::new(HashMap::new()),
            logged: Mutex::new(HashMap::new()),
            by_prefix: Mutex::new(HashMap::new()),
        }
    }

    /// A cache reading the registry of `client`'s Home Assistant (plain `ws://` only, like the
    /// helper setup; an https base keeps today's ids)
    #[must_use]
    pub fn for_client(client: &HomeAssistantClient) -> Self {
        Self::new(crate::ha::ws::websocket_url(client.base_url()))
    }

    /// The cached entities of an inverter, if any (no Home Assistant read)
    #[must_use]
    pub fn cached(&self, sensor_prefix: &str, control_prefix: &str) -> Option<Arc<VppEntities>> {
        self.entries
            .lock()
            .get(&cache_key(sensor_prefix, control_prefix))
            .map(|c| c.entities.clone())
    }

    /// The registry's entity id of `key` in `domain` for the inverter with sensor prefix
    /// `prefix` (registry only, no state read; read again after `RESOLVED_TTL`, or after
    /// `UNSURE_TTL` when it had no answer). `None` without a registry, an anchor or that key.
    pub async fn registry_entity(
        &self,
        client: &HomeAssistantClient,
        prefix: &str,
        key: &str,
        domain: &str,
    ) -> Option<String> {
        let fresh = |r: &RegistryIds| {
            let ttl = if r.ids.is_some() {
                RESOLVED_TTL
            } else {
                UNSURE_TTL
            };
            r.at.elapsed() < ttl
        };
        let cached = self
            .by_prefix
            .lock()
            .get(prefix)
            .filter(|r| fresh(r))
            .map(|r| r.ids.clone());
        let ids = match cached {
            Some(ids) => ids,
            None => {
                let ids = match &self.registry_url {
                    None => None,
                    Some(url) => match read_registry(url, client.token()).await {
                        Ok(registry) => {
                            scope_registry(&registry, prefix, prefix).map(|(_, _, ids)| ids)
                        }
                        Err(e) => {
                            debug!("Entity registry unreadable for {prefix}: {e}");
                            None
                        }
                    },
                };
                self.by_prefix.lock().insert(
                    prefix.to_owned(),
                    RegistryIds {
                        ids: ids.clone(),
                        at: Instant::now(),
                    },
                );
                ids
            }
        }?;
        let dotted = format!("{domain}.");
        ids.get(key)?
            .iter()
            .find(|id| id.starts_with(&dotted))
            .cloned()
    }

    /// Test seam: the registry lookup of `prefix` answers these `key -> entity ids`
    #[cfg(test)]
    pub fn seed_registry(&self, prefix: &str, ids: &[(&str, &str)]) {
        let mut map: HashMap<String, Vec<String>> = HashMap::new();
        for (key, id) in ids {
            map.entry((*key).to_owned())
                .or_default()
                .push((*id).to_owned());
        }
        self.by_prefix.lock().insert(
            prefix.to_owned(),
            RegistryIds {
                ids: Some(map),
                at: Instant::now(),
            },
        );
    }

    /// Forget an inverter's entities: the next use resolves them again (an entity went
    /// missing, a write failed, the read-back disagrees)
    pub fn invalidate(&self, sensor_prefix: &str, control_prefix: &str) {
        if self
            .entries
            .lock()
            .remove(&cache_key(sensor_prefix, control_prefix))
            .is_some()
        {
            debug!("Direct VPP entities of {sensor_prefix} dropped: resolved again on next use");
        }
    }

    /// The inverter's entities: cached, or resolved (registry, then the mode selects' options
    /// from `states` when given, else read one by one). Errors only when Home Assistant cannot
    /// answer a state read; an unreadable registry falls back to today's ids.
    pub async fn get(
        &self,
        client: &HomeAssistantClient,
        sensor_prefix: &str,
        control_prefix: &str,
        states: Option<&[HaEntityState]>,
    ) -> HaResult<Arc<VppEntities>> {
        let key = cache_key(sensor_prefix, control_prefix);
        if let Some(cached) = self.entries.lock().get(&key) {
            let ttl = if cached.entities.sure {
                RESOLVED_TTL
            } else {
                UNSURE_TTL
            };
            if cached.at.elapsed() < ttl {
                return Ok(cached.entities.clone());
            }
        }
        let entities = Arc::new(
            self.resolve(client, sensor_prefix, control_prefix, states)
                .await?,
        );
        self.log_once(sensor_prefix, &entities);
        self.entries.lock().insert(
            key,
            Cached {
                entities: entities.clone(),
                at: Instant::now(),
            },
        );
        Ok(entities)
    }

    async fn resolve(
        &self,
        client: &HomeAssistantClient,
        sensor_prefix: &str,
        control_prefix: &str,
        states: Option<&[HaEntityState]>,
    ) -> HaResult<VppEntities> {
        let mut entities = match &self.registry_url {
            None => {
                VppEntities::fallback(sensor_prefix, control_prefix, "no plain ws:// registry URL")
            }
            Some(url) => match read_registry(url, client.token()).await {
                Ok(registry) => match scope_registry(&registry, sensor_prefix, control_prefix) {
                    Some((config_entry, hub, ids)) => VppEntities {
                        ids,
                        source: Source::Registry { config_entry, hub },
                        ..VppEntities::fallback(sensor_prefix, control_prefix, "")
                    },
                    None => VppEntities::fallback(
                        sensor_prefix,
                        control_prefix,
                        "no anchor entity of this inverter in the registry",
                    ),
                },
                Err(e) => VppEntities::fallback(
                    sensor_prefix,
                    control_prefix,
                    &format!("entity registry unreadable: {e}"),
                ),
            },
        };
        let mode_1_7 = entities.id(KEY_MODE_1_7);
        let mode_8_9 = entities.id(KEY_MODE_8_9);
        let (state_1_7, state_8_9, read) = match states {
            Some(states) => {
                let find = |id: &str| states.iter().find(|s| s.entity_id == id).cloned();
                (find(&mode_1_7), find(&mode_8_9), true)
            }
            None => {
                // An unreadable select (HA error other than 404) keeps today's layout, retried
                // after `UNSURE_TTL`; a write that does not fit drops the cache anyway
                let one = client.get_state_optional(&mode_1_7).await;
                match one {
                    Ok(one) => {
                        let two = client.get_state_optional(&mode_8_9).await?;
                        (one, two, true)
                    }
                    Err(e) => {
                        debug!("Direct VPP: {mode_1_7} unreadable ({e}): layout unknown");
                        (None, None, false)
                    }
                }
            }
        };
        let options_1_7 = options_of(state_1_7.as_ref());
        entities.layout = detect_layout(options_1_7.as_deref());
        entities.sure = read && options_1_7.is_some();
        entities.options_1_7 = options_1_7.unwrap_or_default();
        entities.options_8_9 = options_of(state_8_9.as_ref()).unwrap_or_default();
        Ok(entities)
    }

    fn log_once(&self, sensor_prefix: &str, entities: &VppEntities) {
        let registry = matches!(entities.source, Source::Registry { .. });
        let now = (entities.layout, registry);
        let mut logged = self.logged.lock();
        if logged.get(sensor_prefix) == Some(&now) {
            return;
        }
        logged.insert(sensor_prefix.to_owned(), now);
        match &entities.source {
            Source::Registry { hub, .. } => info!(
                "Direct VPP on {sensor_prefix}: entity layout {}; entities from the registry (hub {hub:?}): mode select {}, mode 8 select {}",
                entities.layout,
                entities.id(KEY_MODE_1_7),
                entities.id(KEY_MODE_8_9)
            ),
            Source::Fallback(reason) => warn!(
                "⚠️ Direct VPP on {sensor_prefix}: entity layout {}; entity ids by prefix and key ({reason})",
                entities.layout
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(entity_id: &str, unique_id: &str, config_entry: &str) -> Value {
        json!({
            "entity_id": entity_id,
            "unique_id": unique_id,
            "platform": PLATFORM,
            "config_entry_id": config_entry,
            "disabled_by": null,
        })
    }

    /// The owner's site after the 2026.12.01 upgrade: old entities kept their ids, new ones are
    /// named after the sub-device; a second hub (parallel unit) has the same keys
    fn split_registry() -> Vec<RegistryEntry> {
        parse_registry(&json!([
            entry(
                "sensor.solax_modbus_power_control",
                "SolaX_modbus_power_control",
                "e1"
            ),
            entry(
                "select.solax_modbus_power_control_direct",
                "SolaX_modbus_power_control_direct",
                "e1"
            ),
            entry(
                "select.solax_remote_control_power_control_mode_direct",
                "SolaX_remote_control_power_control_mode_direct",
                "e1"
            ),
            entry(
                "number.solax_remote_control_direct_timeout_mode_8",
                "SolaX_remotecontrol_timeout_8_direct",
                "e1"
            ),
            entry(
                "select.solax_remote_control_direct_next_motion_mode_8",
                "SolaX_remotecontrol_next_motion_8_direct",
                "e1"
            ),
            // orphan of the old key, unavailable
            entry(
                "number.solax_remotecontrol_duration_8_direct",
                "SolaX_remotecontrol_duration_8_direct",
                "e1"
            ),
            // another hub with the same keys
            entry(
                "sensor.solax_2_modbus_power_control",
                "SolaX 2_modbus_power_control",
                "e2"
            ),
            entry(
                "number.solax_2_remote_control_direct_timeout_mode_8",
                "SolaX 2_remotecontrol_timeout_8_direct",
                "e2"
            ),
            // another integration
            json!({"entity_id": "number.other_remotecontrol_timeout_8_direct", "unique_id": "SolaX_remotecontrol_timeout_8_direct", "platform": "other", "config_entry_id": "e1"}),
            // disabled
            json!({"entity_id": "select.solax_disabled", "unique_id": "SolaX_remote_control_target_set_type_direct", "platform": PLATFORM, "config_entry_id": "e1", "disabled_by": "user"}),
            json!({"broken": true}),
        ]))
    }

    #[test]
    fn registry_resolves_name_and_key_named_ids_within_one_hub() {
        let (entry, hub, ids) = scope_registry(&split_registry(), "solax", "solax").unwrap();
        assert_eq!((entry.as_str(), hub.as_str()), ("e1", "SolaX"));
        let entities = VppEntities {
            ids,
            source: Source::Registry {
                config_entry: entry,
                hub,
            },
            layout: Layout::Split,
            ..VppEntities::fallback("solax", "solax", "")
        };
        assert_eq!(
            entities.id(KEY_TIMEOUT_8),
            "number.solax_remote_control_direct_timeout_mode_8"
        );
        assert_eq!(
            entities.id(KEY_MODE_8_9),
            "select.solax_remote_control_power_control_mode_direct"
        );
        // Not in the registry (disabled): today's id, reported missing by the check
        assert!(!entities.resolved(KEY_TARGET_SET_TYPE_1_7));
        assert_eq!(
            entities.id(KEY_TARGET_SET_TYPE_1_7),
            "select.solax_remote_control_target_set_type_direct"
        );
        assert_eq!(entities.readback(), "sensor.solax_modbus_power_control");
    }

    #[test]
    fn the_second_hub_resolves_its_own_entities() {
        let (entry, hub, ids) = scope_registry(&split_registry(), "solax_2", "solax_2").unwrap();
        assert_eq!((entry.as_str(), hub.as_str()), ("e2", "SolaX 2"));
        assert_eq!(
            ids.get(KEY_TIMEOUT_8).unwrap(),
            &vec!["number.solax_2_remote_control_direct_timeout_mode_8".to_owned()]
        );
    }

    #[test]
    fn no_anchor_no_scope() {
        assert!(scope_registry(&split_registry(), "nope", "nope").is_none());
    }

    #[test]
    fn layout_follows_the_mode_select_options() {
        let old: Vec<String> = [
            "Disabled",
            "Push Power-Positive/Negative Mode",
            "Individual Setting - Duration Mode",
        ]
        .map(str::to_owned)
        .to_vec();
        let new: Vec<String> = ["Disabled", "Push Power - Positive/Negative Mode"]
            .map(str::to_owned)
            .to_vec();
        assert_eq!(detect_layout(Some(&old)), Layout::Legacy);
        assert_eq!(detect_layout(Some(&new)), Layout::Split);
        assert_eq!(detect_layout(None), Layout::Legacy);
        assert_eq!(detect_layout(Some(&[])), Layout::Legacy);
        // The mode 4 option is spelled as the entity offers it
        assert_eq!(
            pick_option(&new, "Push Power-Positive/Negative Mode"),
            "Push Power - Positive/Negative Mode"
        );
        assert_eq!(
            pick_option(&old, "Push Power-Positive/Negative Mode"),
            "Push Power-Positive/Negative Mode"
        );
        assert_eq!(pick_option(&[], "Disabled"), "Disabled");
    }

    #[test]
    fn split_parameters_and_entity_sets() {
        let mut entities = VppEntities::fallback("solax", "solax_inverter", "");
        assert_eq!(
            entities.mode8_entities(),
            vec![
                "select.solax_inverter_power_control_mode_target_set_type_direct",
                "number.solax_inverter_remotecontrol_duration_8_direct",
                "number.solax_inverter_remotecontrol_push_mode_power_8_9_direct",
                "number.solax_inverter_remotecontrol_pv_power_limit_direct",
                "number.solax_inverter_remotecontrol_timeout_8_9_direct",
            ]
        );
        entities.layout = Layout::Split;
        assert_eq!(
            entities.parameter("timeout_8_9", 160),
            ParamWrite::Select {
                entity_id: "select.solax_inverter_remotecontrol_next_motion_8_direct".to_owned(),
                option: "VPP Off".to_owned()
            }
        );
        assert_eq!(
            entities.parameter("duration_8", 180),
            ParamWrite::Number {
                entity_id: "number.solax_inverter_remotecontrol_timeout_8_direct".to_owned(),
                value: 180
            }
        );
        assert_eq!(
            entities.mode8_entities(),
            vec![
                "select.solax_inverter_power_control_mode_target_set_type_direct",
                "number.solax_inverter_remotecontrol_push_mode_power_8_9_direct",
                "number.solax_inverter_remotecontrol_pv_power_limit_direct",
                "number.solax_inverter_remotecontrol_timeout_8_direct",
                "select.solax_inverter_remotecontrol_next_motion_8_direct",
                "select.solax_inverter_remote_control_power_control_mode_direct",
            ]
        );
        let m8 = VppCommand::PvAndBattery {
            pv_limit_w: 1,
            push_w: 1,
        };
        assert_eq!(
            entities.mode_select(m8).0,
            "select.solax_inverter_remote_control_power_control_mode_direct"
        );
        assert_eq!(
            entities.mode_select(VppCommand::Exit),
            (
                "select.solax_inverter_modbus_power_control_direct".to_owned(),
                "Disabled".to_owned()
            )
        );
    }
}
