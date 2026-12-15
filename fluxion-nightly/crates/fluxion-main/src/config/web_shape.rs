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

//! The two shapes of the configuration JSON and the explicit mapping between them (#731).
//!
//! `/data/config.json` holds the add-on shape ([`AppConfig`]), which start-up reads. The web API
//! holds and edits the ECS shape (`fluxion_core::SystemConfig` JSON, built by
//! `From<AppConfig>`). Most keys have the same path in both; the others are mapped here. Versions
//! before 0.2.72 saved the whole ECS shape to `/data/config.json`, and 0.2.72–0.2.82 merged ECS
//! keys into the stored file, so stored files can be in either shape or a mix of both.

use super::AppConfig;
use serde_json::{Map, Value};

/// ECS keys with another name in the add-on shape: (ECS path, add-on path). Applied after the keys
/// with the same name, so in a mixed file the ECS key (written by the later web save) wins.
const RENAMED: &[(&[&str], &[&str])] = &[
    (
        &["pricing", "spot_buy_fee_czk"],
        &["pricing", "spot_buy_fee"],
    ),
    (
        &["pricing", "spot_sell_fee_czk"],
        &["pricing", "spot_sell_fee"],
    ),
    (
        &["control", "evening_target_soc"],
        &["strategies", "winter_adaptive", "daily_charging_target_soc"],
    ),
];

/// ECS price schedules (a flat number or an hourly list) and the add-on price lists they map to
const PRICE_SCHEDULES: &[(&[&str], &[&str])] = &[
    (
        &["pricing", "fixed_buy_price_czk"],
        &["pricing", "fixed_buy_prices"],
    ),
    (
        &["pricing", "fixed_sell_price_czk"],
        &["pricing", "fixed_sell_prices"],
    ),
];

/// ECS keys that the add-on shape has no place for: fixed in `From<AppConfig>`, not settable
const NOT_STORED: &[&[&str]] = &[
    &["control", "grid_export_fee_czk_per_kwh"],
    &["control", "evening_peak_start_hour"],
];

/// The run's state, set at start-up and never read from a file: skipped in either shape
const RUN_STATE: &[&[&str]] = &[
    &["control", "vpp_direct_path"],
    &["control", "vpp_no_mode8"],
    &["system", "timezone"],
];

/// The inverter key that the two shapes store differently
const INVERTER_TOPOLOGY: &str = "topology";

/// Inverter keys of the add-on shape that are written only when set
const OPTIONAL_INVERTER_KEYS: &[&str] = &["battery_extras_dropped"];

/// What a mapping did, for the log
#[derive(Debug, Default, PartialEq)]
pub struct Mapped {
    /// Add-on paths that were set
    pub set: Vec<String>,
    /// ECS keys mapped to another add-on key (ECS path)
    pub renamed: Vec<String>,
    /// Keys with no place in the add-on shape (not stored)
    pub unknown: Vec<String>,
    /// Keys that only the ECS shape has, which have nothing to store (fixed or run state)
    pub not_stored: Vec<String>,
}

fn dotted(path: &[&str]) -> String {
    path.join(".")
}

fn get<'a>(value: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(value, |v, key| v.get(key))
}

fn get_mut<'a>(value: &'a mut Value, path: &[&str]) -> Option<&'a mut Value> {
    path.iter().try_fold(value, |v, key| v.get_mut(key))
}

fn is_special(path: &[&str]) -> bool {
    RENAMED.iter().any(|(ecs, _)| *ecs == path)
        || PRICE_SCHEDULES.iter().any(|(ecs, _)| *ecs == path)
        || NOT_STORED.contains(&path)
        || RUN_STATE.contains(&path)
}

/// Set the keys of `source` (either shape, or a mix) on `app` (add-on shape JSON with every key
/// present, e.g. a serialized [`AppConfig`]). Keys `app` has no place for go to `unknown`.
pub fn apply(app: &mut Value, source: &Value) -> Mapped {
    let mut mapped = Mapped::default();
    let mut path = Vec::new();
    apply_same_name(app, source, &mut path, &mut mapped);
    for (ecs, target) in RENAMED {
        if let Some(value) = get(source, ecs)
            && let Some(slot) = get_mut(app, target)
        {
            *slot = value.clone();
            mapped.renamed.push(dotted(ecs));
            mapped.set.push(dotted(target));
        }
    }
    for (ecs, target) in PRICE_SCHEDULES {
        let Some(value) = get(source, ecs) else {
            continue;
        };
        let list = match value {
            // A flat price is one value per hour (the add-on takes 24 or 96)
            Value::Number(_) => Value::Array(vec![value.clone(); 24]),
            Value::Array(_) => value.clone(),
            _ => {
                mapped.unknown.push(dotted(ecs));
                continue;
            }
        };
        if let Some(slot) = get_mut(app, target) {
            *slot = list;
            mapped.renamed.push(dotted(ecs));
            mapped.set.push(dotted(target));
        }
    }
    for key in NOT_STORED {
        if get(source, key).is_some() {
            mapped.not_stored.push(dotted(key));
        }
    }
    mapped
}

/// The keys with the same path in both shapes
fn apply_same_name<'a>(
    app: &mut Value,
    source: &'a Value,
    path: &mut Vec<&'a str>,
    mapped: &mut Mapped,
) {
    let (Some(app_fields), Value::Object(fields)) = (app.as_object_mut(), source) else {
        return;
    };
    for (key, value) in fields {
        path.push(key);
        if is_special(path) {
            path.pop();
            continue;
        }
        match app_fields.get_mut(key) {
            Some(slot) if path.len() == 1 && key == "inverters" => {
                apply_inverters(slot, value, mapped);
            }
            Some(slot) if slot.is_object() && value.is_object() => {
                apply_same_name(slot, value, path, mapped);
            }
            Some(slot) if !slot.is_object() => {
                *slot = value.clone();
                mapped.set.push(path.join("."));
            }
            _ => mapped.unknown.push(path.join(".")),
        }
        path.pop();
    }
}

/// The inverter list: each entry in either shape over the stored inverter with the same `id`
/// (so keys only the add-on shape has, like `battery_extra_prefixes`, keep their stored values)
fn apply_inverters(app: &mut Value, source: &Value, mapped: &mut Mapped) {
    let (Some(stored), Some(entries)) = (app.as_array(), source.as_array()) else {
        mapped.unknown.push("inverters".to_owned());
        return;
    };
    // A new inverter starts from the default one, with no topology links
    let mut template = AppConfig::default()
        .inverters
        .first()
        .and_then(|inv| serde_json::to_value(inv).ok())
        .unwrap_or_else(|| Value::Object(Map::new()));
    if let Some(fields) = template.as_object_mut() {
        fields.insert("slaves".to_owned(), Value::Null);
        fields.insert("master".to_owned(), Value::Null);
    }
    let mut result = Vec::with_capacity(entries.len());
    for (i, entry) in entries.iter().enumerate() {
        let Some(fields) = entry.as_object() else {
            mapped.unknown.push(format!("inverters[{i}]"));
            continue;
        };
        let id = fields.get("id").and_then(Value::as_str).map(str::trim);
        let same_id = |inv: &&Value| inv.get("id").and_then(Value::as_str).map(str::trim) == id;
        // The entry at the same place first, so repeated ids keep their own entries
        let mut inverter = stored
            .get(i)
            .filter(same_id)
            .or_else(|| stored.iter().rev().find(same_id))
            .cloned()
            .unwrap_or_else(|| template.clone());
        let Some(target) = inverter.as_object_mut() else {
            continue;
        };
        for (key, value) in fields {
            if key == INVERTER_TOPOLOGY {
                set_topology(target, value);
            } else if target.contains_key(key) || OPTIONAL_INVERTER_KEYS.contains(&key.as_str()) {
                target.insert(key.clone(), value.clone());
            } else {
                mapped.unknown.push(format!("inverters[{i}].{key}"));
            }
        }
        result.push(inverter);
    }
    mapped.set.push("inverters".to_owned());
    *app = Value::Array(result);
}

/// `topology` as the add-on stores it: a name, with `slaves` or `master`. The ECS shape is
/// `"independent"`, `{"master": {"slave_ids": [..]}}` or `{"slave": {"master_id": ..}}`.
fn set_topology(target: &mut Map<String, Value>, value: &Value) {
    let Some((kind, detail)) = value.as_object().and_then(|o| o.iter().next()) else {
        target.insert(INVERTER_TOPOLOGY.to_owned(), value.clone());
        return;
    };
    let kind = kind.to_lowercase();
    match kind.as_str() {
        "master" => {
            let slaves = detail
                .get("slave_ids")
                .cloned()
                .unwrap_or(Value::Array(Vec::new()));
            target.insert("slaves".to_owned(), slaves);
            target.insert("master".to_owned(), Value::Null);
        }
        "slave" => {
            let master = detail.get("master_id").cloned().unwrap_or(Value::Null);
            target.insert("master".to_owned(), master);
            target.insert("slaves".to_owned(), Value::Null);
        }
        _ => {}
    }
    target.insert(INVERTER_TOPOLOGY.to_owned(), Value::String(kind));
}

/// The leaf paths of `base` that `stored` (either shape) does not set: the keys a stored file of
/// an older version lacks. Objects are walked; lists and `inverters` count as one key.
pub fn missing_keys(base: &Value, stored: &Value) -> Vec<String> {
    let mut covered = base.clone();
    // Mark everything `stored` sets, then list what is left unmarked
    let marker = Value::String("\u{0}covered".to_owned());
    mark(&mut covered, stored, &marker);
    let mut missing = Vec::new();
    collect_unmarked(&covered, &marker, &mut Vec::new(), &mut missing);
    missing
}

fn mark(covered: &mut Value, stored: &Value, marker: &Value) {
    let mut probe = covered.clone();
    let mapped = apply(&mut probe, stored);
    for path in mapped.set {
        let keys: Vec<&str> = path.split('.').collect();
        if let Some(slot) = get_mut(covered, &keys) {
            *slot = marker.clone();
        }
    }
}

fn collect_unmarked(value: &Value, marker: &Value, path: &mut Vec<String>, out: &mut Vec<String>) {
    match value {
        Value::Object(fields) => {
            for (key, child) in fields {
                path.push(key.clone());
                collect_unmarked(child, marker, path, out);
                path.pop();
            }
        }
        v if v == marker => {}
        _ if RUN_STATE
            .iter()
            .any(|key| key.iter().copied().eq(path.iter().map(String::as_str))) => {}
        _ => out.push(path.join(".")),
    }
}

/// `stored` (either shape, possibly lacking keys) over `base`, as an [`AppConfig`]
///
/// # Errors
/// When the result is not a valid [`AppConfig`] (a value of the wrong type)
pub fn merge_over(base: &AppConfig, stored: &Value) -> anyhow::Result<(AppConfig, Mapped)> {
    let mut app = serde_json::to_value(base)?;
    let mapped = apply(&mut app, stored);
    let config = serde_json::from_value::<AppConfig>(app)?;
    Ok((config, mapped))
}
