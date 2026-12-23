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

pub mod async_systems;
pub mod async_tasks;
pub mod backtest;
pub mod battery_cost_basis;
pub mod breaker_limit;
pub mod components;
pub mod config_events;
pub mod continuous_systems;
pub mod control_writes;
pub mod day_profiling;
pub mod debug;
pub mod execution;
pub mod plugin_adapters;
pub mod price_feed;
pub mod pricing;
pub mod pv_correction;
pub mod resources;
pub mod savings;
pub mod scheduling;
pub mod strategy;
pub mod traits;
pub mod user_control_persistence;
pub mod utils;
pub mod vpp;
pub mod web_bridge;

pub use async_tasks::*;
use bevy_app::prelude::*;
use bevy_ecs::prelude::*;
use fluxion_plugins::PluginManager;
use parking_lot::RwLock;
use std::sync::Arc;

/// Shared plugin manager resource for ECS systems.
///
/// This resource holds the plugin manager that coordinates all strategy plugins
/// (both built-in Rust strategies and external HTTP plugins). It's shared between
/// the web API (for plugin registration) and the scheduling system (for evaluations).
#[derive(Resource, Clone)]
pub struct PluginManagerResource(pub Arc<RwLock<PluginManager>>);
pub use components::*;
pub use config_events::{
    ConfigSection, ConfigUpdateEvent, UserControlChangeType, UserControlUpdateEvent,
};
pub use continuous_systems::{
    ContinuousSystemsPlugin, InverterDataSourceResource, PriceDataSourceResource,
    schedule_execution_system,
};
pub use debug::*;
pub use execution::*;
pub use fluxion_types::inverter::InverterType;
pub use pricing::ote as ote_market_data;
pub use resources::TimezoneConfig;
pub use resources::*;
pub use traits::{
    EntityChange, GenericInverterState, InverterDataSource, ModeChangeRequest, PriceDataSource,
    VendorEntityMapper,
};
pub use user_control_persistence::{DEFAULT_USER_CONTROL_PATH, UserControlPersistence};
pub use utils::*;
pub use web_bridge::{
    ConfigUpdateChannel, ConfigUpdateSender, InverterData, PriceBlockData, PriceData,
    PvGenerationHistoryPoint, ScheduleData, SystemHealthData, UserControlUpdateChannel,
    UserControlUpdateSender, WebQueryChannel, WebQueryResponse, WebQuerySender, web_query_system,
};

/// Core plugin that registers fundamental ECS resources and systems
pub struct FluxionCorePlugin;

impl Plugin for FluxionCorePlugin {
    fn build(&self, app: &mut App) {
        app
            // Initialize debug mode (default: enabled for safety)
            .init_resource::<DebugModeConfig>()
            // Note: ExecutionConfig is now inserted by main.rs with configured values
            .add_systems(Startup, debug_mode_startup_system)
            // Add continuous systems plugin
            .add_plugins(ContinuousSystemsPlugin);
    }
}

/// Startup system to log debug mode status
fn debug_mode_startup_system(debug_config: Res<DebugModeConfig>) {
    if debug_config.is_enabled() {
        tracing::info!("🔍 DEBUG MODE: Enabled (safe mode - no real changes will be made)");
        tracing::info!("🔍 Set debug_mode: false in config to enable production mode");
    } else {
        DebugModeConfig::warn_production_mode();
    }
}
