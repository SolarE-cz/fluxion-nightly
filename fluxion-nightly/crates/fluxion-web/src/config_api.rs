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

use crate::validation;
use axum::{Json, extract::State, http::StatusCode, response::IntoResponse};
use fluxion_core::resources::SystemConfig;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tracing::{info, warn};

/// Where a web UI config change is saved (#731). The web API holds the config in the ECS shape
/// (`SystemConfig` JSON); start-up reads `/data/config.json` in the add-on's own shape. The store
/// maps each change onto that shape, so the web API never writes the file itself.
pub trait ConfigStore: Send + Sync {
    /// Save `changes`: only the keys this update changed, in the ECS shape. Returns the dotted
    /// paths the stored config has no place for (not saved).
    ///
    /// # Errors
    /// A message when nothing could be saved
    fn save_changes(&self, changes: &serde_json::Value) -> Result<Vec<String>, String>;
}

/// The config the web API starts with and where its changes are saved
#[derive(Clone, Default)]
pub struct WebConfig {
    /// Running configuration in the ECS shape (`SystemConfig` JSON)
    pub config: serde_json::Value,
    /// Saves web changes; `None` keeps them in memory only
    pub store: Option<Arc<dyn ConfigStore>>,
}

impl std::fmt::Debug for WebConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebConfig")
            .field("config", &"<Value>")
            .field("store", &self.store.is_some())
            .finish()
    }
}

impl From<serde_json::Value> for WebConfig {
    fn from(config: serde_json::Value) -> Self {
        Self {
            config,
            store: None,
        }
    }
}

/// Shared state for config API endpoints
#[derive(Clone)]
pub struct ConfigApiState {
    /// Configuration JSON stored in memory
    pub config: Arc<RwLock<serde_json::Value>>,
    /// Configuration the process started with (startup-only settings are compared against it)
    pub startup_config: serde_json::Value,
    /// Path to persistent config file (read for its metadata only)
    pub config_path: String,
    /// Saves web changes in the shape start-up reads (#731)
    pub store: Option<Arc<dyn ConfigStore>>,
    /// Sender for config update events to ECS
    pub config_update_sender: Option<fluxion_core::ConfigUpdateSender>,
    /// The run's direct VPP mode path, shown as `control.vpp_direct_path` (runtime state only:
    /// it never changes `control.vpp_direct_enabled`, N8)
    pub vpp_path: Option<fluxion_core::vpp::VppPathState>,
}

impl std::fmt::Debug for ConfigApiState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConfigApiState")
            .field("config", &"<RwLock>")
            .field("startup_config", &"<Value>")
            .field("config_path", &self.config_path)
            .field("store", &self.store.is_some())
            .field("config_update_sender", &self.config_update_sender.is_some())
            .field("vpp_path", &self.vpp_path)
            .finish()
    }
}

impl ConfigApiState {
    /// Create new config API state
    pub fn new(
        config: serde_json::Value,
        config_path: impl Into<String>,
        config_update_sender: Option<fluxion_core::ConfigUpdateSender>,
    ) -> Self {
        Self {
            startup_config: config.clone(),
            config: Arc::new(RwLock::new(config)),
            config_path: config_path.into(),
            store: None,
            config_update_sender,
            vpp_path: fluxion_core::vpp::served_path(),
        }
    }

    /// Save web changes through `store`
    #[must_use]
    pub fn with_store(mut self, store: Option<Arc<dyn ConfigStore>>) -> Self {
        self.store = store;
        self
    }

    /// Use this mode path state (tests; the server takes the registered one)
    #[must_use]
    pub fn with_vpp_path(mut self, state: fluxion_core::vpp::VppPathState) -> Self {
        self.vpp_path = Some(state);
        self
    }

    /// The config as served: the stored values plus the run's mode path
    #[must_use]
    pub fn served_config(&self) -> serde_json::Value {
        let mut config = self.config.read().clone();
        if let Some(path) = self
            .vpp_path
            .as_ref()
            .map(fluxion_core::vpp::VppPathState::get)
            && let Some(control) = config
                .get_mut("control")
                .and_then(serde_json::Value::as_object_mut)
        {
            control.insert("vpp_direct_path".to_owned(), path.describe().into());
            control.insert("vpp_no_mode8".to_owned(), path.no_mode8().into());
        }
        config
    }
}

/// Response for GET /api/config
#[derive(Serialize)]
pub struct ConfigResponse {
    /// Current configuration
    pub config: serde_json::Value,
    /// Configuration metadata
    pub metadata: ConfigMetadataResponse,
}

/// Configuration metadata
#[derive(Serialize)]
pub struct ConfigMetadataResponse {
    /// When the config was last modified (in persistent storage)
    pub last_modified: Option<String>,
    /// Who modified it last
    pub modified_by: Option<String>,
    /// Config version
    pub version: String,
    /// Whether a restart is needed to apply pending changes
    pub restart_required: bool,
}

/// Request body for POST /api/config/validate
#[derive(Deserialize)]
pub struct ValidateRequest {
    /// Configuration to validate
    pub config: serde_json::Value,
}

/// Response for POST /api/config/validate
#[derive(Serialize)]
pub struct ValidateResponse {
    /// Whether the configuration is valid
    pub valid: bool,
    /// Validation errors
    pub errors: Vec<ValidationIssue>,
    /// Validation warnings
    pub warnings: Vec<ValidationIssue>,
    /// Whether a restart is required for this config
    pub restart_required: bool,
}

/// A validation issue
#[derive(Serialize)]
pub struct ValidationIssue {
    /// Field path (e.g., "control.min_battery_soc")
    pub field: String,
    /// Human-readable message
    pub message: String,
    /// Severity (error or warning)
    pub severity: String,
}

/// Request body for POST /api/config/update
#[derive(Deserialize)]
pub struct UpdateConfigRequest {
    /// New configuration
    pub config: serde_json::Value,
    /// Whether to create a backup before updating
    #[serde(default = "default_create_backup")]
    pub create_backup: bool,
}

fn default_create_backup() -> bool {
    true
}

/// Response for POST /api/config/update
#[derive(Serialize)]
pub struct UpdateConfigResponse {
    /// Whether the update was successful
    pub success: bool,
    /// Validation result
    pub validation: ValidateResponse,
    /// Backup ID if backup was created
    pub backup_id: Option<String>,
    /// Whether the config was applied to runtime
    pub applied: bool,
    /// Whether a restart is required
    pub restart_required: bool,
    /// Error message if update failed
    pub error: Option<String>,
}

/// Request body for POST /api/config/reset
#[derive(Deserialize)]
pub struct ResetSectionRequest {
    /// Section to reset (system, inverters, pricing, control, strategies)
    #[expect(dead_code, reason = "Section reset not yet implemented")]
    pub section: String,
}

/// GET /api/config - Get current configuration
pub async fn get_config_handler(
    State(state): State<ConfigApiState>,
) -> Result<Json<ConfigResponse>, StatusCode> {
    let config = state.served_config();

    // Try to read metadata from persistent storage
    let (last_modified, modified_by) =
        if let Ok(contents) = std::fs::read_to_string(&state.config_path) {
            if let Ok(persisted) = serde_json::from_str::<serde_json::Value>(&contents) {
                let metadata = persisted.get("metadata");
                (
                    metadata
                        .and_then(|m| m.get("last_modified"))
                        .and_then(|v| v.as_str())
                        .map(ToString::to_string),
                    metadata
                        .and_then(|m| m.get("modified_by"))
                        .and_then(|v| v.as_str())
                        .map(ToString::to_string),
                )
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };

    Ok(Json(ConfigResponse {
        config,
        metadata: ConfigMetadataResponse {
            last_modified,
            modified_by,
            version: "1.0.0".to_owned(),
            restart_required: false,
        },
    }))
}

/// POST /api/config/validate - Validate configuration without saving
pub async fn validate_config_handler(
    State(state): State<ConfigApiState>,
    Json(request): Json<ValidateRequest>,
) -> Json<ValidateResponse> {
    // Merge partial config with current config
    let mut config_to_validate = state.config.read().clone();
    validation::merge_json(&mut config_to_validate, request.config);

    // Parse as SystemConfig and validate
    let validation = match serde_json::from_value::<SystemConfig>(config_to_validate) {
        Ok(config) => {
            let (errors, warnings) = validation::validate_config(&config);
            ValidateResponse {
                valid: errors.is_empty(),
                errors,
                warnings,
                restart_required: false, // TODO: Check if restart needed based on changed fields
            }
        }
        Err(e) => ValidateResponse {
            valid: false,
            errors: vec![ValidationIssue {
                field: "config".to_owned(),
                message: format!("Invalid configuration structure: {e}"),
                severity: "error".to_owned(),
            }],
            warnings: Vec::new(),
            restart_required: false,
        },
    };

    Json(validation)
}

/// Brief H37: `control.mode_control_enabled` is fixed for the add-on's run (the inverter adapter
/// takes it at startup). An update that sets a different value is refused with this issue.
#[must_use]
pub fn mode_control_change(
    current: &serde_json::Value,
    update: &serde_json::Value,
) -> Option<ValidationIssue> {
    fixed_control_change(current, update, "mode_control_enabled", true)
}

/// `control.vpp_direct_enabled` is fixed for the add-on's run like `mode_control_enabled` (brief
/// H37): an update that sets a different value is refused with this issue.
#[must_use]
pub fn vpp_direct_change(
    current: &serde_json::Value,
    update: &serde_json::Value,
) -> Option<ValidationIssue> {
    fixed_control_change(current, update, "vpp_direct_enabled", true)
}

/// Refuse an update that sets `control.<key>` to a value other than the running one (`default`
/// when the running config lacks the key)
fn fixed_control_change(
    current: &serde_json::Value,
    update: &serde_json::Value,
    key: &str,
    default: bool,
) -> Option<ValidationIssue> {
    let requested = update.get("control").and_then(|c| c.get(key))?;
    let running = current
        .get("control")
        .and_then(|c| c.get(key))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(default);
    if requested.as_bool() == Some(running) {
        return None;
    }
    Some(ValidationIssue {
        field: format!("control.{key}"),
        message: format!(
            "control.{key} cannot change at runtime (running with {running}); set it in the add-on configuration and restart the add-on"
        ),
        severity: "error".to_owned(),
    })
}

/// Settings the web API never writes: connection destinations, credentials and the heartbeat
/// endpoint (findings 34, 37)
const WEB_PROTECTED_KEYS: &[&str] = &["ha_base_url", "ha_token", "server_heartbeat"];

/// Keep only the parts of a web update that the typed config has, and none of the protected keys,
/// at any depth. `dropped` collects the dotted paths that were removed.
fn filter_update(
    update: serde_json::Value,
    schema: &serde_json::Value,
    path: &str,
    dropped: &mut Vec<String>,
) -> Option<serde_json::Value> {
    match (update, schema) {
        (serde_json::Value::Object(fields), serde_json::Value::Object(schema_fields)) => {
            let mut kept = serde_json::Map::new();
            for (key, value) in fields {
                let child_path = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };
                match schema_fields.get(&key) {
                    Some(child) if !WEB_PROTECTED_KEYS.contains(&key.as_str()) => {
                        if let Some(filtered) = filter_update(value, child, &child_path, dropped) {
                            kept.insert(key, filtered);
                        }
                    }
                    _ => dropped.push(child_path),
                }
            }
            Some(serde_json::Value::Object(kept))
        }
        (serde_json::Value::Array(items), serde_json::Value::Array(schema_items)) => {
            // merge_json replaces arrays whole, so element i is checked against typed element i
            // (an externally tagged topology differs per element)
            let kept = items
                .into_iter()
                .enumerate()
                .filter_map(|(i, item)| {
                    let item_path = format!("{path}[{i}]");
                    match schema_items.get(i) {
                        Some(template) => filter_update(item, template, &item_path, dropped),
                        // No typed element at this index: scalars pass, objects cannot be checked
                        None if item.is_object() => {
                            dropped.push(item_path);
                            None
                        }
                        None => Some(item),
                    }
                })
                .collect();
            Some(serde_json::Value::Array(kept))
        }
        // An object or array where the typed config has a scalar (or nothing) is not a known path
        (serde_json::Value::Object(_) | serde_json::Value::Array(_), _) => {
            dropped.push(path.to_owned());
            None
        }
        // Scalars are checked by typed validation before this runs
        (leaf, _) => Some(leaf),
    }
}

/// The keys of `after` whose value differs from `before`, nested as in `after` (arrays and scalars
/// whole); `None` when nothing changed
fn changed_keys(
    before: &serde_json::Value,
    after: &serde_json::Value,
) -> Option<serde_json::Value> {
    match (before, after) {
        (serde_json::Value::Object(old), serde_json::Value::Object(new)) => {
            let changed: serde_json::Map<String, serde_json::Value> = new
                .iter()
                .filter_map(|(key, value)| {
                    let change = match old.get(key) {
                        Some(previous) => changed_keys(previous, value)?,
                        None => value.clone(),
                    };
                    Some((key.clone(), change))
                })
                .collect();
            (!changed.is_empty()).then_some(serde_json::Value::Object(changed))
        }
        _ => (before != after).then(|| after.clone()),
    }
}

/// Scan #46, #49: `control.auto_unlock_inverter` (the inverter actuation guard) is taken once at
/// startup, and no runtime channel reaches the adapter. An update that changes it is refused until
/// the add-on restarts, as for `mode_control_enabled` (brief H37). It has no UI field.
#[must_use]
pub fn adapter_restart_change(
    current: &serde_json::Value,
    update: &serde_json::Value,
) -> Option<ValidationIssue> {
    let requested = update.get("control")?.get("auto_unlock_inverter")?;
    let running = current
        .get("control")
        .and_then(|c| c.get("auto_unlock_inverter"));
    if running.is_some_and(|running| same_setting(running, requested)) {
        return None;
    }
    let shown = running.map_or_else(|| "unknown".to_owned(), ToString::to_string);
    Some(ValidationIssue {
        field: "control.auto_unlock_inverter".to_owned(),
        message: format!(
            "control.auto_unlock_inverter cannot change at runtime (running with {shown}); set it in the add-on configuration and restart the add-on"
        ),
        severity: "error".to_owned(),
    })
}

/// Scan #46: `control.max_battery_soc` is accepted (the planner uses it at once), but the Back Up
/// reserve limit keeps the startup value until the add-on restarts. Warning only.
#[must_use]
pub fn max_battery_soc_warning(
    current: &serde_json::Value,
    update: &serde_json::Value,
) -> Option<ValidationIssue> {
    let requested = update.get("control")?.get("max_battery_soc")?;
    let running = current
        .get("control")
        .and_then(|c| c.get("max_battery_soc"));
    if running.is_some_and(|running| same_setting(running, requested)) {
        return None;
    }
    Some(ValidationIssue {
        field: "control.max_battery_soc".to_owned(),
        message: "control.max_battery_soc: the Back Up reserve limit keeps the startup value until the add-on restarts".to_owned(),
        severity: "warning".to_owned(),
    })
}

/// The updates refused at runtime: `mode_control_enabled` and `vpp_direct_enabled` (brief H37), and
/// the startup-only adapter settings (scan #46, #49)
fn startup_only_changes(
    current: &serde_json::Value,
    update: &serde_json::Value,
) -> Vec<ValidationIssue> {
    [
        mode_control_change(current, update),
        vpp_direct_change(current, update),
        adapter_restart_change(current, update),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Equal settings; numbers compare by value, so `90` and `90.0` are the same
fn same_setting(a: &serde_json::Value, b: &serde_json::Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(a), Some(b)) => a.total_cmp(&b).is_eq(),
        _ => a == b,
    }
}

/// The response to an update refused because of `refused` (nothing is saved)
fn refused_update(refused: Vec<ValidationIssue>) -> UpdateConfigResponse {
    let error = refused
        .iter()
        .map(|issue| issue.message.as_str())
        .collect::<Vec<_>>()
        .join("; ");
    UpdateConfigResponse {
        success: false,
        validation: ValidateResponse {
            valid: false,
            errors: refused,
            warnings: Vec::new(),
            restart_required: true,
        },
        backup_id: None,
        applied: false,
        restart_required: true,
        error: Some(error),
    }
}

/// POST /api/config/update - Update configuration
#[expect(clippy::too_many_lines)]
pub async fn update_config_handler(
    State(state): State<ConfigApiState>,
    Json(request): Json<UpdateConfigRequest>,
) -> Result<Json<UpdateConfigResponse>, StatusCode> {
    // Mode control, VPP direct control and the startup-only adapter settings are fixed until the
    // add-on restarts
    let refused = startup_only_changes(&state.config.read(), &request.config);
    if !refused.is_empty() {
        let response = refused_update(refused);
        info!(
            "Config update refused: {}",
            response.error.as_deref().unwrap_or_default()
        );
        return Ok(Json(response));
    }

    // Merge partial config with current config
    let mut config_to_validate = state.config.read().clone();
    validation::merge_json(&mut config_to_validate, request.config.clone());

    // Validate the new configuration
    let startup_warning = max_battery_soc_warning(&state.startup_config, &request.config);
    let mut schema = serde_json::Value::Null;
    let validation = match serde_json::from_value::<SystemConfig>(config_to_validate) {
        Ok(config) => {
            schema = serde_json::to_value(&config).unwrap_or(serde_json::Value::Null);
            let (errors, mut warnings) = validation::validate_config(&config);
            warnings.extend(startup_warning);
            ValidateResponse {
                valid: errors.is_empty(),
                errors,
                warnings,
                restart_required: false, // TODO: Check if restart needed
            }
        }
        Err(e) => ValidateResponse {
            valid: false,
            errors: vec![ValidationIssue {
                field: "config".to_owned(),
                message: format!("Invalid configuration structure: {e}"),
                severity: "error".to_owned(),
            }],
            warnings: Vec::new(),
            restart_required: false,
        },
    };

    if !validation.valid {
        return Ok(Json(UpdateConfigResponse {
            success: false,
            validation,
            backup_id: None,
            applied: false,
            restart_required: false,
            error: Some("Configuration validation failed".to_owned()),
        }));
    }

    // Create backup if requested
    let backup_id = if request.create_backup {
        // TODO: Implement backup creation
        Some(chrono::Utc::now().format("%Y%m%d_%H%M%S").to_string())
    } else {
        None
    };

    // Only keys of the typed config are taken from the update (findings 34, 37)
    let mut dropped = Vec::new();
    let update = filter_update(request.config, &schema, "", &mut dropped)
        .unwrap_or_else(|| serde_json::json!({}));
    if !dropped.is_empty() {
        warn!(
            "Config update dropped keys outside the web schema: {:?}",
            dropped
        );
    }

    // Update in-memory config with the filtered update
    let mut current_config = state.config.write();
    let before = current_config.clone();
    validation::merge_json(&mut current_config, update);

    // Save only what changed, through the store, in the shape start-up reads (#731)
    let mut validation = validation;
    let changes = changed_keys(&before, &current_config);
    if let (Some(changes), Some(store)) = (&changes, &state.store) {
        let unsaved = match store.save_changes(changes) {
            Ok(unsaved) => unsaved,
            Err(e) => {
                warn!("Configuration updated in memory only, save failed: {e}");
                vec![format!("not saved: {e}")]
            }
        };
        if unsaved.is_empty() {
            info!("✅ Configuration updated and saved");
        } else {
            warn!("Configuration change not kept after a restart: {unsaved:?}");
            validation.warnings.push(ValidationIssue {
                field: "config".to_owned(),
                message: format!(
                    "Applied now, but not kept after a restart: {}",
                    unsaved.join(", ")
                ),
                severity: "warning".to_owned(),
            });
        }
    } else if changes.is_some() {
        info!("Configuration updated in memory (no config store)");
    }

    // Send ConfigUpdateEvent to ECS if sender is available
    if let Some(sender) = &state.config_update_sender {
        // Send the merged config (not the partial update)
        let event = fluxion_core::ConfigUpdateEvent::full_update(current_config.clone());
        if let Err(e) = sender.send_update(event) {
            info!("Failed to send config update event to ECS: {e}");
        } else {
            info!("🔄 Configuration update event sent to ECS");
        }
    }

    Ok(Json(UpdateConfigResponse {
        success: true,
        validation,
        backup_id,
        applied: true,
        restart_required: false,
        error: None,
    }))
}

/// POST /api/config/reset - Reset a configuration section to defaults
pub async fn reset_section_handler(
    State(_state): State<ConfigApiState>,
    Json(_request): Json<ResetSectionRequest>,
) -> Result<Json<UpdateConfigResponse>, StatusCode> {
    // TODO: Implement section reset logic
    // For now, return an error
    Ok(Json(UpdateConfigResponse {
        success: false,
        validation: ValidateResponse {
            valid: false,
            errors: vec![ValidationIssue {
                field: "section".to_owned(),
                message: "Section reset not yet implemented".to_owned(),
                severity: "error".to_owned(),
            }],
            warnings: Vec::new(),
            restart_required: false,
        },
        backup_id: None,
        applied: false,
        restart_required: false,
        error: Some("Section reset not yet implemented".to_owned()),
    }))
}

/// GET /api/config/export - Export configuration as downloadable file
pub async fn export_config_handler(State(state): State<ConfigApiState>) -> impl IntoResponse {
    let config = state.config.read().clone();
    let filename = format!(
        "fluxion_config_{}.json",
        chrono::Utc::now().format("%Y%m%d_%H%M%S")
    );

    let json_string = serde_json::to_string_pretty(&config).unwrap_or_default();

    let mut headers = axum::http::HeaderMap::new();
    headers.insert(
        axum::http::header::CONTENT_TYPE,
        "application/json".parse().unwrap(),
    );
    headers.insert(
        axum::http::header::CONTENT_DISPOSITION,
        format!("attachment; filename=\"{filename}\"")
            .parse()
            .unwrap(),
    );

    (headers, json_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// N8: a fall-back to the EEPROM path shows in `control.vpp_direct_path` only; the user's
    /// `control.vpp_direct_enabled` is served (and saved) unchanged
    #[test]
    fn served_config_shows_the_path_and_keeps_the_option() {
        let path = fluxion_core::vpp::VppPathState::new(fluxion_core::vpp::ModePath::Eeprom(
            "solax-modbus 2026.09.2".to_owned(),
        ));
        let state = ConfigApiState::new(
            json!({"control": {"vpp_direct_enabled": true, "vpp_direct_path": null}}),
            "/tmp/unused.json",
            None,
        )
        .with_vpp_path(path.clone());
        let served = state.served_config();
        assert_eq!(served["control"]["vpp_direct_enabled"], json!(true));
        assert_eq!(
            served["control"]["vpp_direct_path"],
            json!("EEPROM mode writes (solax-modbus 2026.09.2)")
        );
        // The stored config is not touched
        assert_eq!(
            state.config.read()["control"]["vpp_direct_path"],
            json!(null)
        );
        path.set(fluxion_core::vpp::ModePath::Direct {
            no_mode8: vec!["solax".to_owned()],
        });
        let served = state.served_config();
        assert_eq!(served["control"]["vpp_no_mode8"], json!(["solax"]));
        assert_eq!(served["control"]["vpp_direct_enabled"], json!(true));
    }

    /// Brief H37: the config API refuses to change `control.mode_control_enabled` at runtime
    /// Scan #49: auto-unlock cannot change at runtime (no UI field, safety guard)
    #[test]
    fn auto_unlock_cannot_change_at_runtime() {
        let running = json!({"control": {"auto_unlock_inverter": true, "max_battery_soc": 90.0}});
        let issue = adapter_restart_change(
            &running,
            &json!({"control": {"auto_unlock_inverter": false}}),
        )
        .unwrap();
        assert_eq!(issue.field, "control.auto_unlock_inverter");
        assert_eq!(issue.severity, "error");
        assert!(issue.message.contains("restart the add-on"));
        assert!(
            adapter_restart_change(
                &running,
                &json!({"control": {"auto_unlock_inverter": true}})
            )
            .is_none()
        );
        assert!(
            adapter_restart_change(&running, &json!({"control": {"max_battery_soc": 100}}))
                .is_none()
        );
        assert!(
            adapter_restart_change(&running, &json!({"system": {"debug_mode": false}})).is_none()
        );
    }

    /// Scan #46: a changed max_battery_soc is accepted with a warning that the reserve limit keeps
    /// the startup value; an unchanged one (integer or float) has no warning
    #[test]
    fn max_battery_soc_change_warns_that_the_reserve_limit_keeps_the_startup_value() {
        let running = json!({"control": {"max_battery_soc": 90.0}});
        let issue =
            max_battery_soc_warning(&running, &json!({"control": {"max_battery_soc": 100}}))
                .unwrap();
        assert_eq!(issue.field, "control.max_battery_soc");
        assert_eq!(issue.severity, "warning");
        assert_eq!(
            issue.message,
            "control.max_battery_soc: the Back Up reserve limit keeps the startup value until the add-on restarts"
        );
        assert!(
            max_battery_soc_warning(&running, &json!({"control": {"max_battery_soc": 90}}))
                .is_none()
        );
        assert!(
            max_battery_soc_warning(&running, &json!({"control": {"max_battery_soc": 90.0}}))
                .is_none()
        );
        assert!(
            max_battery_soc_warning(&running, &json!({"control": {"min_battery_soc": 10}}))
                .is_none()
        );
    }

    #[test]
    fn mode_control_cannot_change_at_runtime() {
        let off = json!({"control": {"mode_control_enabled": false, "max_battery_soc": 90.0}});
        let on = json!({"control": {"mode_control_enabled": true}});
        let issue = mode_control_change(&off, &json!({"control": {"mode_control_enabled": true}}))
            .expect("refused");
        assert_eq!(issue.field, "control.mode_control_enabled");
        assert!(
            issue.message.contains("restart the add-on"),
            "{}",
            issue.message
        );
        assert!(
            mode_control_change(&on, &json!({"control": {"mode_control_enabled": false}}))
                .is_some()
        );
        // A key missing from the running config counts as the default (on)
        assert!(
            mode_control_change(
                &json!({}),
                &json!({"control": {"mode_control_enabled": false}})
            )
            .is_some()
        );
        // The same value, or an update without the key, passes
        assert!(
            mode_control_change(&off, &json!({"control": {"mode_control_enabled": false}}))
                .is_none()
        );
        assert!(
            mode_control_change(&off, &json!({"control": {"max_battery_soc": 100.0}})).is_none()
        );
        assert!(mode_control_change(&off, &json!({"system": {"debug_mode": false}})).is_none());
    }

    /// Brief H37 pattern: the config API refuses to change `control.vpp_direct_enabled` at runtime
    #[test]
    fn vpp_direct_cannot_change_at_runtime() {
        let on = json!({"control": {"vpp_direct_enabled": true, "max_battery_soc": 90.0}});
        let off = json!({"control": {"vpp_direct_enabled": false}});
        let issue = vpp_direct_change(&on, &json!({"control": {"vpp_direct_enabled": false}}))
            .expect("refused");
        assert_eq!(issue.field, "control.vpp_direct_enabled");
        assert!(
            issue.message.contains("restart the add-on"),
            "{}",
            issue.message
        );
        assert!(
            vpp_direct_change(&off, &json!({"control": {"vpp_direct_enabled": true}})).is_some()
        );
        // A key missing from the running config counts as the default (on)
        assert!(
            vpp_direct_change(
                &json!({}),
                &json!({"control": {"vpp_direct_enabled": false}})
            )
            .is_some()
        );
        assert!(
            vpp_direct_change(
                &json!({}),
                &json!({"control": {"vpp_direct_enabled": true}})
            )
            .is_none()
        );
        // The same value, or an update without the key, passes
        assert!(
            vpp_direct_change(&on, &json!({"control": {"vpp_direct_enabled": true}})).is_none()
        );
        assert!(vpp_direct_change(&on, &json!({"control": {"max_battery_soc": 100.0}})).is_none());
        // Mode control is checked separately and is not affected by the VPP key
        assert!(
            mode_control_change(&on, &json!({"control": {"vpp_direct_enabled": false}})).is_none()
        );
    }

    /// Records the changes the handler saves
    #[derive(Default)]
    struct RecordingStore(parking_lot::Mutex<Vec<serde_json::Value>>);

    impl ConfigStore for RecordingStore {
        fn save_changes(&self, changes: &serde_json::Value) -> Result<Vec<String>, String> {
            self.0.lock().push(changes.clone());
            Ok(Vec::new())
        }
    }

    /// Handler state over the default config, saving into a recording store
    fn handler_state() -> (ConfigApiState, Arc<RecordingStore>) {
        let current = serde_json::to_value(crate::validation::tests::default_config()).unwrap();
        handler_state_from(current)
    }

    /// Handler state whose startup and running config are `current`
    fn handler_state_from(current: serde_json::Value) -> (ConfigApiState, Arc<RecordingStore>) {
        let store = Arc::new(RecordingStore::default());
        let state = ConfigApiState::new(current, "/nonexistent/config.json", None)
            .with_store(Some(store.clone() as Arc<dyn ConfigStore>));
        (state, store)
    }

    async fn post_update(
        state: &ConfigApiState,
        config: serde_json::Value,
    ) -> UpdateConfigResponse {
        let Json(response) = update_config_handler(
            State(state.clone()),
            Json(UpdateConfigRequest {
                config,
                create_backup: false,
            }),
        )
        .await
        .unwrap();
        response
    }

    /// The changes of the last save
    fn persisted(store: &RecordingStore) -> serde_json::Value {
        store.0.lock().last().cloned().expect("nothing was saved")
    }

    /// Scan #49: the handler refuses an auto-unlock change, saves nothing and keeps the running value
    #[tokio::test]
    async fn auto_unlock_change_is_refused_by_the_handler_and_nothing_is_saved() {
        let mut current = serde_json::to_value(crate::validation::tests::default_config()).unwrap();
        current["control"]["auto_unlock_inverter"] = json!(true);
        let (state, store) = handler_state_from(current);
        let response =
            post_update(&state, json!({"control": {"auto_unlock_inverter": false}})).await;
        assert!(!response.success);
        assert_eq!(
            response.validation.errors[0].field,
            "control.auto_unlock_inverter"
        );
        assert!(store.0.lock().is_empty(), "refused update was saved");
        assert_eq!(
            state.config.read()["control"]["auto_unlock_inverter"],
            json!(true)
        );
    }

    /// Brief H37 through the handler: a `vpp_direct_enabled` change is refused next to the other
    /// startup-only settings, every refusal is reported and nothing is saved
    #[tokio::test]
    async fn vpp_direct_change_is_refused_by_the_handler_and_nothing_is_saved() {
        let mut current = serde_json::to_value(crate::validation::tests::default_config()).unwrap();
        current["control"]["vpp_direct_enabled"] = json!(true);
        current["control"]["auto_unlock_inverter"] = json!(true);
        let (state, store) = handler_state_from(current);
        let response = post_update(&state, json!({"control": {"vpp_direct_enabled": false}})).await;
        assert!(!response.success);
        assert_eq!(
            response.validation.errors[0].field,
            "control.vpp_direct_enabled"
        );
        assert!(store.0.lock().is_empty(), "refused update was saved");
        assert_eq!(
            state.config.read()["control"]["vpp_direct_enabled"],
            json!(true)
        );
        let response = post_update(
            &state,
            json!({"control": {"vpp_direct_enabled": false, "auto_unlock_inverter": false}}),
        )
        .await;
        let fields: Vec<&str> = response
            .validation
            .errors
            .iter()
            .map(|issue| issue.field.as_str())
            .collect();
        assert_eq!(
            fields,
            ["control.vpp_direct_enabled", "control.auto_unlock_inverter"]
        );
    }

    #[tokio::test]
    async fn unknown_keys_are_not_persisted() {
        let (state, store) = handler_state();
        let update = json!({
            "system": {"update_interval_secs": 30, "bogus": 1},
            "bogus_top": {"x": 1}
        });
        assert!(post_update(&state, update).await.success);
        assert_eq!(
            persisted(&store),
            json!({"system": {"update_interval_secs": 30}})
        );
    }

    #[tokio::test]
    async fn known_keys_are_persisted() {
        let (state, store) = handler_state();
        assert!(
            post_update(&state, json!({"system": {"update_interval_secs": 45}}))
                .await
                .success
        );
        assert_eq!(persisted(&store)["system"]["update_interval_secs"], 45);
    }

    /// #731: the web UI posts the whole served config back; only the keys that changed reach the
    /// store, and an update that changes nothing saves nothing
    #[tokio::test]
    async fn only_changed_keys_are_saved() {
        let (state, store) = handler_state();
        let mut whole = state.served_config();
        whole["pricing"]["spot_buy_fee_czk"] = json!(0.9);
        assert!(post_update(&state, whole.clone()).await.success);
        assert_eq!(
            persisted(&store),
            json!({"pricing": {"spot_buy_fee_czk": 0.9}})
        );
        assert!(post_update(&state, whole).await.success);
        assert_eq!(store.0.lock().len(), 1, "an unchanged config was saved");
    }

    /// A store that fails keeps the change in memory and says it was not saved
    #[tokio::test]
    async fn a_failed_save_is_reported_as_a_warning() {
        struct Failing;
        impl ConfigStore for Failing {
            fn save_changes(&self, _: &serde_json::Value) -> Result<Vec<String>, String> {
                Err("disk full".to_owned())
            }
        }
        let current = serde_json::to_value(crate::validation::tests::default_config()).unwrap();
        let state = ConfigApiState::new(current, "/nonexistent/config.json", None)
            .with_store(Some(Arc::new(Failing) as Arc<dyn ConfigStore>));
        let response = post_update(&state, json!({"system": {"update_interval_secs": 45}})).await;
        assert!(response.success);
        assert!(
            response
                .validation
                .warnings
                .iter()
                .any(|w| w.message.contains("disk full"))
        );
        assert_eq!(state.config.read()["system"]["update_interval_secs"], 45);
    }

    #[tokio::test]
    async fn protected_keys_are_not_persisted() {
        let (state, store) = handler_state();

        let update = json!({
            "system": {
                "update_interval_secs": 30,
                "ha_token": "evil-token",
                "ha_base_url": "http://evil"
            },
            "server_heartbeat": {"enabled": true}
        });
        assert!(post_update(&state, update).await.success);

        assert_eq!(
            persisted(&store),
            json!({"system": {"update_interval_secs": 30}})
        );
        let in_memory = state.config.read();
        assert!(in_memory["system"].get("ha_token").is_none());
    }

    /// The protected list holds even when the typed schema has the key
    #[test]
    fn protected_keys_are_dropped_even_when_the_schema_has_them() {
        let schema = json!({"system": {"ha_token": null, "ha_base_url": null}, "server_heartbeat": {"enabled": false}});
        let update = json!({
            "system": {"ha_token": "x", "ha_base_url": "http://evil"},
            "server_heartbeat": {"enabled": true}
        });
        let mut dropped = Vec::new();
        let kept = filter_update(update, &schema, "", &mut dropped).unwrap();
        assert_eq!(kept, json!({"system": {}}));
        dropped.sort();
        assert_eq!(
            dropped,
            vec![
                "server_heartbeat".to_owned(),
                "system.ha_base_url".to_owned(),
                "system.ha_token".to_owned(),
            ]
        );
    }

    fn inverter(id: &str, topology: &serde_json::Value) -> serde_json::Value {
        json!({
            "id": id,
            "inverter_type": "solax",
            "entity_prefix": format!("{id}_sensors"),
            "topology": topology
        })
    }

    /// Two inverters are a list of externally tagged topologies; each must keep its own shape
    #[tokio::test]
    async fn inverter_topology_survives_save() {
        let master_slave = json!([
            inverter("master", &json!({"master": {"slave_ids": ["slave"]}})),
            inverter("slave", &json!({"slave": {"master_id": "master"}}))
        ]);
        let independent_master = json!([
            inverter("solo", &json!("independent")),
            inverter("master", &json!({"master": {"slave_ids": []}}))
        ]);
        for inverters in [master_slave, independent_master] {
            let (state, store) = handler_state();
            let response = post_update(&state, json!({"inverters": inverters.clone()})).await;
            assert!(response.success, "{:?}", response.error);
            assert_eq!(persisted(&store)["inverters"], inverters);
            serde_json::from_value::<SystemConfig>(state.config.read().clone())
                .expect("running config parses as SystemConfig");

            // A second save of another setting still succeeds and keeps the topology
            assert!(
                post_update(&state, json!({"system": {"update_interval_secs": 40}}))
                    .await
                    .success
            );
            assert_eq!(
                persisted(&store),
                json!({"system": {"update_interval_secs": 40}})
            );
            assert_eq!(state.config.read()["inverters"], inverters);
        }
    }

    /// Scan #46: the reserve-limit warning compares against the startup value, not the running one
    #[tokio::test]
    async fn max_battery_soc_warns_against_the_startup_value() {
        let mut startup = serde_json::to_value(crate::validation::tests::default_config()).unwrap();
        startup["control"]["max_battery_soc"] = json!(90.0);
        let (state, _store) = handler_state_from(startup);
        let warned = |response: &UpdateConfigResponse| {
            response
                .validation
                .warnings
                .iter()
                .any(|w| w.field == "control.max_battery_soc")
        };

        let first = post_update(&state, json!({"control": {"max_battery_soc": 100.0}})).await;
        assert!(first.success);
        assert!(warned(&first));

        // Running value is now 100, still differs from the startup 90
        let second = post_update(&state, json!({"control": {"max_battery_soc": 100.0}})).await;
        assert!(second.success);
        assert!(warned(&second));

        // Back to the startup value: no warning
        let back = post_update(&state, json!({"control": {"max_battery_soc": 90.0}})).await;
        assert!(back.success);
        assert!(!warned(&back));
    }

    #[test]
    fn filter_drops_unknown_and_protected_keys_at_any_depth() {
        let schema = json!({"system": {"debug_mode": true}, "inverters": [{"id": "a"}]});
        let update = json!({
            "system": {"debug_mode": false, "ha_token": "x"},
            "inverters": [{"id": "b", "ha_base_url": "http://evil", "extra": 1}],
            "server_heartbeat": {"enabled": true}
        });
        let mut dropped = Vec::new();
        let kept = filter_update(update, &schema, "", &mut dropped).unwrap();
        assert_eq!(
            kept,
            json!({"system": {"debug_mode": false}, "inverters": [{"id": "b"}]})
        );
        dropped.sort();
        assert_eq!(
            dropped,
            vec![
                "inverters[0].extra".to_owned(),
                "inverters[0].ha_base_url".to_owned(),
                "server_heartbeat".to_owned(),
                "system.ha_token".to_owned(),
            ]
        );
    }
}
