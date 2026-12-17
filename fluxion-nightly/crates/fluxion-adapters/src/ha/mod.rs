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

pub mod actuation;
pub mod adapters;
pub mod backtest_history;
pub mod client;
pub mod control_path_entity;
pub mod dashboard_entities;
pub mod errors;
pub mod hot_standby;
pub mod levers;
pub mod plugin;
pub mod pv_forecast_correction;
pub mod solar_forecast_accuracy;
pub mod solar_forecast_fetcher;
pub mod transport;
pub mod types;
pub mod vpp;
pub mod vpp_entities;
pub mod ws;

pub use adapters::{
    ConfigurablePriceDataSource, CzSpotPriceAdapter, HaConsumptionHistoryAdapter,
    HomeAssistantInverterAdapter,
};
pub use backtest_history::HaBacktestHistory;
pub use client::HomeAssistantClient;
pub use errors::{HaError, HaResult};
pub use plugin::{HaClientResource, HaPlugin, PriceAdapterTimezoneHandle};
pub use types::{HaEntityState, HaHistoryState, HistoryDataPoint};
