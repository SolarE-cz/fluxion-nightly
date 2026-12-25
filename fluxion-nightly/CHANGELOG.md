# Changelog

All notable changes to FluxION will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/), and this project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

**Note:** When editing this changelog, reference the commit hash at the time of the previous edit to
track what changes have been documented. Last edit: commit `b091720` (2026-12-17).

## [Unreleased]

## [0.2.90] - 2026-12-25

### Fixed

- Parallel pairs: a night's planned grid charges were all refused ("forced mode not permitted";
  Jakub's Ultra pair, 0.2.89, 2026-12-25: the pair stayed at 10-12 % until the sun rose). With the
  SOC totals unavailable the SOC comes from the battery modules, and module values that do not change
  while the battery moves 2 kWh are an estimate, which blocks forced modes. The movement was counted
  from the pair's total, so the slave, empty and at rest at 10 %, was taken for frozen while the
  master alone discharged 2 kWh. It is now each unit's own movement, from its module powers
  (`battery_N_power_charge`, live under mode 8 too).
- Parallel pairs charging from their own PV: SolaX's `pm_battery_power_charge` is then the master's
  battery alone, not the pair's (8.5 kW shown, 16.4 kW real). The units' module powers are added when
  the total equals the master's modules and the PV covers the units' charge. Without PV the total is
  used as read, so the main breaker guard's night charge is unchanged.
- `pv_power_total` stuck at 0 in full sun (both of Jakub's units since 2026-12-22, 18.9 kW on the
  strings): the PV power is then the sum of the strings, with one WARN per start.

## [0.2.89] - 2026-12-24

### Fixed

- The main breaker guard (direct VPP Force Charge) cut too little when the battery took less than it
  allowed. On Jakub's pair (2026-12-24 03:25, 0.2.88) the guard allowed 29.3 kW, the BMS tapered the
  charge to 27.2 kW, and a 4.7 kW house load took the import to 35 kW; each cut was taken from the
  allowance (29.3 − 2.0 = 27.2 kW, what the battery already drew), so the import stayed over 33 kW for
  75 s and the site's own automation disabled FluxION. A force charge now cuts from the lower of the
  allowance and the batteries' measured charge (a pair's parallel total), 300 W under the limit; when a
  new read shows the cut in the battery and the import is still over, it cuts again at once instead of
  after 30 s; and while the battery takes over 1.5 kW less than allowed, the allowance follows it down
  (to 1 kW above it) and is not raised. A battery reading that has not moved for 60 s (a unit's own
  register under mode 8) is not used: the guard then works as before. The limit (3 × A × 220 V), the
  ramp and the stop without a grid read are unchanged.
- Parallel pairs on direct VPP mode 8: the planner measured the house load 14 kW too high while the
  pair charged from the grid (Jakub's Ultra pair, nightly 0.2.88: 16.7 kW instead of 2.7 kW, a
  load replan and less charge planned than the breaker allows). Under mode 8 each unit's own
  `battery_power_charge` stops updating (78 W and 191 W for over 10 minutes while the pair charged
  30 kW), and the #754 correction of the pair's house load used the slave's. The adapter now reads
  the parallel master's battery total (`pm_battery_power_charge`, solax_modbus option "read parallel
  mode") when the inverter has parallel units: it is the inverter's battery power, and the house
  load is the balance import − export + PV − that total. Without the total the house load is the sum
  of the units' own `house_load` (a unit without a meter reads its AC output, negative while it
  charges) and the battery power the balance import − export + PV − that house load; only then the
  old correction. The planner's measured load and the cost of charge no
  longer add a unit's own battery power when its master already counts it; the master's "not
  charging" test for a unit's standby and the frozen battery-module check use the total too.

## [0.2.88] - 2026-12-23

### Added

- The Winter Reserve planner knows the main breaker. Every site with a limit (`control.main_breaker_a`,
  else the inverter's `main_breaker_current_limit`) plans each grid charge block with at most
  3 × breaker A × 220 V less the block's expected load net of PV, never below 0, instead of the full
  `max_battery_charge_rate_kw`. In the current block the measured load of the site without the
  batteries (worst phase × 3 less the battery charge, cars included) replaces the forecast when it is
  higher; when it stays more than 1.5 kW from what the plan has for 30 s (at most one such replan a
  minute), the planner replans, so the energy the battery cannot take while a car charges moves to later
  cheap blocks instead of being lost. The car comes first; FluxION does not control wallboxes.

### Fixed

- Grid power in the web UI (dashboard, live data, compact export `grid_pwr`), the mobile app
  (`grid_w`) and the adapter's state log line: SolaX's `grid_power_w` is its `grid_import` sensor
  (positive = import, never negative), but it was stored as the export power and shown raw, so an
  export showed as 0 W. It is now the net grid power from the import and export sensors, positive =
  import ("power from the grid", the UI's and the app's convention), negative = export.

### Changed

- The main breaker limit read from the inverter's `main_breaker_current_limit` is logged at INFO,
  not WARN: it is set at commissioning and is the normal source. No limit at all still WARNs.

## [0.2.87] - 2026-12-23

### Added

- `sensor.fluxion_control_path` reports whether the inverters can be read: `inverters_live`
  (`true`, `false`, or `null` before the first read) and `inverters_not_live_since` (time of the
  first failed read of the current run of failures). A parallel unit (Ultra slave) whose SOC does
  not read counts as not live, though the master read still succeeds. The fleet CRM can tell a running add-on that
  cannot reach its inverters from a healthy one. Reporting only; no control change.

- Main breaker protection for direct VPP charge pushes. The inverter ignores its own
  `main_breaker_current_limit` under a direct VPP command, so a 30 kW Force Charge on top of car
  charging drew 60 kW and tripped a 3×50 A breaker (Jakub's site, 2026-12-22). Every direct VPP
  charge push (Force Charge on mode 8 or mode 4, and the battery charge of an export curtailment) now
  follows the free capacity at the grid meter, per phase, under 3 × breaker A × 220 V (50 A: 33 kW,
  32 A: 21.1 kW): a Force Charge starts at 3 kW, rises in steps and is cut at once over it; a
  curtailment charge is only cut; without a grid reading nothing is charged. The limit is
  `control.main_breaker_a` when set (new option, an override), else the inverter's own
  `number.<prefix>_main_breaker_current_limit` (WARN naming it), else none (WARN on a Force
  Charge). The closed loop was contributed by Jakub Havlíček.

### Fixed

- Direct VPP without a house load reading: the load balance took SolaX's grid power (read from
  `grid_import`, positive = import) as export, so the house load came out too low by twice the
  import (0 W during a night charge). It now uses the import and export sensors: PV − battery +
  import − export. Used by curtailment, the discharge export clamp and Feed-in.
- Parallel pairs (`pv_extra_prefixes` or `battery_extra_prefixes`): the house load counts what the
  other units put out. solax_modbus's `house_load` is the master's own inverter power less the
  meter, so while a pair charged it was too high by the slave's charge (about 15 kW on Jakub's
  Ultra pair) and in sun too low by the slave's PV. It is now the sensor plus each unit's PV less
  its battery charge (read-only). A site whose `house_load` is already the system total (an
  `external_house_load` override in solax_modbus) would be counted twice: none is known.

## [0.2.86] - 2026-12-17

### Fixed

- SolaX parallel pairs: a slave that idles at night is live again. An Ultra slave at its
  discharge cut-off goes to Idle Mode: it keeps answering Modbus, but its grid voltage and powers
  stay flat for hours, so no heartbeat sensor moved. 0.2.85 took it for dead, counted its battery
  empty and blocked every force charge, so the battery was not charged in the cheap night hours
  and the slave never woke (Jakub's site, 2026-12-16). The integration's own poll health
  (`communication_health`, solax_modbus 2026.11+, found in the entity registry because its entity
  id is not built from the prefix) now counts as a heartbeat while it reads `Healthy`. The
  integration also updates it after failed polls (`Degraded`, `Recovering`, `Offline`), so those
  states do not count: a slave that stops answering is still not live after 120 s.

## [0.2.85] - 2026-12-16

### Added

- `sensor.fluxion_control_path` shows how FluxION drives the inverter: `direct_vpp`, `eeprom`
  (the work mode writes, which land in the inverter flash) or `off` (mode control off, or the
  direct VPP startup check still deciding). Its attributes give the path description, mode 8 or
  modes 1-7, the reason when it is not direct VPP, the EEPROM writes of the last 24 hours and in
  total, and the times of the last EEPROM and direct VPP writes. Every work mode, manual mode,
  charger use mode, Back Up minimum SOC, export limit and HotStandBy write counts, including the
  one basic work mode switch on direct VPP. A request that may have reached Home Assistant
  without an answer (a timeout, a retried request) counts too: the count errs high, never low.
  The counts are kept in `/data/eeprom_writes.json` across restarts, saved in order by one
  background thread, with the previous save as `eeprom_writes.json.bak`; `counting_since` says
  since when the total counts, and `eeprom_writes_24h_capped` that the 24 h count hit its limit
  (4096). A wall clock that jumps by up to a few days drops no write. The fleet reporter sends them to the fleet register, so a site that falls
  back to the EEPROM writes, or writes them often, shows up there.

## [0.2.84] - 2026-12-16

### Fixed

- Support direct VPP with SolaX Modbus 2026.12.01, including the separate mode 8
  control and its duration and exit settings. Resolve renamed controls through
  the Home Assistant entity registry and keep supporting the previous layout.

## [0.2.83] - 2026-12-15

### Fixed

- SolaX Ultra: when `battery_total_capacity_charge` is unavailable (after an HA restart) and
  every battery module reads, the module SOC is a measured SOC again (#735). 0.2.82 took it for an
  estimate, so every planned force charge became Self-Use and the battery discharged in the
  cheapest hours. The SOC is the lowest module, with the highest as an upper bound; it is an
  estimate only when a module does not read, when the modules stay unchanged while the battery
  moved 2 kWh, or when the bounds straddle `max_battery_soc`.
- Settings saved in the web UI are kept after a restart again (#731). The web API saved its own
  config layout to `/data/config.json` (the whole layout before 0.2.72, its keys merged into the
  file since then), but start-up reads the add-on layout, so the file failed to load
  (`missing field fixed_buy_prices`) and every web UI change was lost at the next start. A web UI
  save now writes only the keys it changed, mapped to the add-on layout. Start-up takes the add-on
  options as the base and the stored values over them, logs the keys an older file lacks, and
  migrates a file in the old or a mixed layout once, keeping the original as
  `config.json.migrated-<time>`. A file that still cannot be used is kept as
  `config.json.bad-<time>` and written afresh, with a WARN.

## [0.2.82] - 2026-12-11

### Fixed

- While the SOC is an estimate, every forced read-back is ended with Self-Use, at most once a
  minute, also when an earlier stop seemed to take and when this add-on did not set the forced
  mode. Before, the one read right after the write ended the retries: Home Assistant shows a
  written option until its next poll, also when the inverter did not take it, so a rejected stop
  left the battery force discharging (found in the VM simulator). Such a stop writes the planned
  mode itself (Feed-in, Back Up with its minimum SOC, Self-Use), so the block keeps it.
- A ForceDischarge fixed slot blocked by an estimated SOC now logs that cause, not
  `control.force_discharge_enabled`.
- A stop on an estimated SOC is confirmed over a minute of read-backs.
- The VPP fallback runs in basic mode; a repeated stop is plain Self-Use.
- A stop the inverter actually took no longer escalates the handling of the next stop, and a
  resolved stop still rate-limits the next one.
- An unreadable web UI config is logged once, with its cause.

## [0.2.81] - 2026-12-11

### Fixed

- Review of 0.2.80 (PR #720): the SOC fallbacks never overstate the battery and never drive forced
  discharge. A SolaX Ultra without its total SOC uses the lowest battery module (was the mean). A
  pair with an unreadable unit counts that unit as empty (was the master's own SOC as the pair's).
  While the SOC is such an estimate, or held, forced discharge runs as Self-Use; every other mode
  is still sent. Battery modules that Home Assistant does not have are asked once, with no ERROR
  (0.2.80 logged four ERRORs every 5 s on a two-module Ultra).
- Second review of PR #720: a force discharge already running when the SOC becomes an estimate
  ends at once with the default mode, also inside a locked block, within the mode-change debounce
  and with no plan; direct VPP never renews it then. A planned force discharge that is not
  permitted is compared as Self-Use, so it is no longer rewritten after each debounce. A battery
  module that exists but does not read counts as empty; module reads that answered before the 10 s
  deadline are kept. Only a SOC from the units' own SOC sensors refreshes the 10-minute hold. The
  battery cost of charge skips estimated SOC samples. A parallel unit listed twice in
  `battery_extra_prefixes` is rejected.
- Third review of PR #720: no force charge either while the SOC is an estimate (it could pass
  `max_battery_soc`). The stop also runs before the first schedule, and is sent again as Self-Use
  when the inverter still reads the forced mode a minute later. Direct VPP: the end of a discharge
  is not held by the write gap, and a mode 0 drops queued pushes. Battery modules are read
  concurrently, so a stalled one never hides the others. Across an estimate the battery cost of
  charge resumes from the measured SOC instead of integrating. Parallel-unit settings dropped as
  invalid at start make that inverter's SOC an estimate.
- Fourth review of PR #720: a charge VPR with FluxION disabled runs as Self-Use on an estimated
  SOC. The minute-later retry writes the EEPROM Self-Use also on direct VPP, runs only while no
  other mode was set since the stop, and never takes an ambiguous Hold read-back for a force
  charge. Direct VPP no longer carries a forced charge's curtailment into the next mode, and ends
  a forced charge or discharge on an estimate without waiting for the write gap. A debug run no
  longer uses up the stale-state stop. An estimated poll is a cost-of-charge gap even with an
  unchanged read time. The dropped-settings flag is kept in the web UI config.
- Fifth review of PR #720: direct VPP sends no exact charge push at all on an estimated SOC
  (curtailment limits PV to the house load). The retry follows its own record of the stop, so a
  VPR or VPP target set since does not cancel it. Startup saves the dropped-settings flag to the
  web UI config.
- Sixth review of PR #720: an estimated-SOC stop stays pending until a read-back confirms the
  forced mode ended, also through a certain SOC in between. The saved dropped-settings flag also
  stays set while the pair's settings exist only in the add-on options. Debug mode logs the VPP
  command that live mode sends.
- Seventh review of PR #720: a work mode that does not decode (e.g. `unavailable`) is marked
  unknown and never confirms a pending stop. Only add-on options for the inverter clear the saved
  dropped-settings flag, not older valid extras in the web UI config. The fallback warnings name
  both blocked forced modes.

## [0.2.80] - 2026-12-11

### Fixed

- A parallel pair keeps running when a unit's SOC stays unreadable for over 10 minutes: FluxION
  uses the master's own SOC and keeps commanding the master (one WARN, one INFO when the unit reads
  again). Before, it took no new state, so a pair with an out-of-step slave got no commands.
- SolaX Ultra: when `battery_total_capacity_charge` is unavailable (seen after an HA restart), the
  SOC is the mean of the inverter's `battery_N_capacity_charge` module sensors. Before, every state
  read failed.
- The "HDO tariff data not available" WARN is one summary line at most every 15 minutes. Before, it
  was one line per block, thousands a second on a site without HDO data.

## [0.2.79] - 2026-11-17

### Added

- `solar_forecast.provider` takes several comma-separated platforms, for example
  `open_meteo_solar_forecast,forecast_solar`. FluxION averages their forecasts (day totals and the
  per-block shape) instead of summing them. A provider with several planes or entries is still
  summed. A named provider with no total-today sensor is skipped with a WARN. One name works as
  before.

### Changed

- Low-tariff fill (`strategies.winter_reserve.low_tariff_fill_months`): the battery now reaches max
  SOC by the end of each low-tariff run by charging in its cheapest blocks and holding (house from
  the grid) in the others, instead of charging in every low-tariff block. The battery still does not
  discharge in a filled block. The plan reason shows `HOLD (low tariff fill)` for a held block. The
  runtime guard holds a fill block that would charge at max SOC or at the solar headroom (it was
  SELF-USE). Known trade-off: the run-end target outweighs price spreads, so before a low-tariff run
  too short to refill the plan may hold the battery or even grid-charge in high-tariff blocks at or
  below the median price, which can cost more than with the option off. Keep the option off on spot
  sites unless the owner asks for it.
- `solar_forecast.provider` set in the add-on options now overrides a value saved through the web UI
  or `/api/config/update`; check the add-on option before updating a site that changed the provider
  there.

### Fixed

- The planner values a battery that starts below min SOC from its real energy. Before, it was planned
  as if it were at min SOC, so night charging looked worthless and was missed (Přelouč 2026-11-17: 21 %
  with min SOC 30 %).

## [0.2.78] - 2026-11-17

### Added

- `strategies.winter_reserve.low_tariff_fill_months` (default `[]`, off): in the listed local months
  every HDO low-tariff block charges the battery to max SOC and holds it there, so the house runs
  from the grid (owner 2026-11-17, Přelouč site with little winter PV). Blocks with an unknown HDO
  tariff are never filled. The plan reason shows `CHARGE (low tariff fill)`.

## [0.2.77] - 2026-11-11

### Fixed

- A runtime config update (`POST /api/config/update`) now reaches the planner. Before, each built-in
  strategy kept the control settings it copied at startup, so a changed battery capacity or force
  discharge flag was reported "applied" but ignored until the add-on restarted. Built-in strategies
  are now rebuilt from the new config before the replan; externally registered plugins are kept.
  Web-UI enable/priority overrides of built-in strategies reset to their config values on an update.
  The executor debounce, PV-correction limits and user-control max SOC still need a restart (#671).

## [0.2.76] - 2026-11-08

### Changed

- `control.battery_efficiency` is now the AC-to-AC round trip (default 0.875, measured 0.86–0.875 on
  the owner's site from the SolaX counters and the grid meter). Before, the planner applied it once
  on charge and the cost of charge squared it (0.95 → 0.9025). The planner now loses √round trip on
  charge and on discharge, and the energy left at the horizon end is valued at what it delivers. A
  saved 0.95 now means a 0.95 round trip, which overstates every margin: set 0.875.
- Winter Reserve night floor and the room kept for solar charging are counted in stored energy (AC
  deficit / √round trip, solar surplus × √round trip), so an evening export down to the floor still
  covers the night without grid import.

## [0.2.75] - 2026-11-06

### Added

- Winter Reserve discharge-window continuity:
  `strategies.winter_reserve.export_window_continuity_pct` (default 5.0 %, 0 = off). After the
  morning/evening discharge-hour lever picks its best-selling blocks, a left-out block in a
  one-block gap between two picked blocks may export when it sells at most 5 % below either picked
  neighbour; a two-block gap fills only when each block sells at most 5 % below the picked block it
  touches. Runs are never extended outward (owner 2026-11-05: at 4 h the owner's 18:15 and 18:45
  fell just below the cut-off and the evening read E H E H E E). Add-on-only: the add-on value
  applies over a saved web UI config.
- Winter Reserve export block selection, opt-in per site:
  `strategies.winter_reserve.export_selection` = `windows` (default, the morning/evening
  discharge-hour levers, unchanged) or `daily_top_n` (owner 2026-11-05): export is allowed in the
  best `strategies.winter_reserve.daily_export_hours` (default 6, range 1–24) of each local day
  00–24 by sell price, wherever they fall, the hours already passed included, plus the continuity
  gap fills. A future day the price feed has published only in part gets the same share of its known
  time: known × hours / 24 h, rounded up to a block, at most the full hours (a DST day of 23 or 25 h
  is complete). The discharge-hour levers are then ignored (INFO once); the max-discharge % lever
  still applies (with both lever entities unavailable, export runs down to the planner minimum SOC).
  The planner still decides by money within those blocks. Add-on-only: the add-on values apply over
  a saved web UI config.

### Changed

- Winter Reserve discharge-window levers count their hours by block duration: with hourly prices a 1
  h lever allows 1 block (0.2.74 allowed 4, since it assumed 15-minute blocks).
- Winter Reserve discharge-window levers rank the whole local day, the hours already passed
  included: the scheduler sends today's started blocks to the planner for ranking only, so the
  lever's export blocks no longer move as the day passes (0.2.74 ranked only from the current block,
  so after the morning peak the morning lever chose its remaining hours instead). A plan made at
  00:00 is unchanged.

### Fixed

- Dashboard price chart under fixed buy with spot sell: the bars show the market spot price again
  (they showed the fixed buy price), the HDO fee is no longer stacked on them, and the fixed buy
  price (energy + HDO) is a magenta stepped line, "Fixed buy (incl. HDO)", with its own tooltip
  breakdown. Spot-buy and fixed-sell sites render as before.

## [0.2.74] - 2026-11-05

### Added

- Direct VPP mode control for SolaX, **on by default** (`control.vpp_direct_enabled: true`): every
  block mode and export curtailment go through the volatile direct VPP remote control, re-sent every
  cycle and read back; the basic work mode (Self Use / Back Up) is the only EEPROM write. The EEPROM
  mode writes are the automatic fallback when the startup preconditions fail (solax-modbus older
  than 2026.10.01, direct entities missing, target set type not "Set", non-SolaX inverter), logged
  once as a WARN with the reason; `/api/config` shows the active path in `control.vpp_direct_path`.
  **To opt out**, set `control.vpp_direct_enabled: false` in the add-on configuration (restarts the
  add-on): FluxION then writes modes exactly as before.
- Direct VPP on parallel (master/slave) sites, no opt-in: commands go to the master only, the slaves
  follow it; push power is the system total (measured on an X3-Ultra pair).
- Direct VPP startup check (owner ruling 2026-10-28): one complete read decides, retried every 10 s
  for up to 120 s with no mode written meanwhile; without one the EEPROM mode writes run and a later
  good read switches to direct VPP once. The solax-modbus version comes from
  `update.solax_inverter_modbus_update` (or any update entity naming solax and modbus) and fails
  closed when missing, old or unparsable.
- Direct VPP Feed-in and Force Discharge in two regimes (mode 8): PV uncapped with the battery
  filling export up to the cap (push = cap + house load − PV from a noise-aware estimate: a
  significant PV rise is projected over the read-back lag, a decrease of 100 W or more over the cap
  is written at once, and a band keeps read noise from writing), and, once PV alone reaches cap +
  house load, PV capped there with push 0 (the curtailment controller). A command that lowers export
  is written at once, even within the 20 s write gap. A switch between the two regimes writes the PV
  limit before the push both ways. Without mode 8 the same push runs on mode 4.
- Direct VPP: a startup check that ran in debug mode (at start or while pending) leaves the target
  set type unverified; it is set to "Set" before the first VPP command once debug is off, or the
  EEPROM mode writes run (WARN). A transient error of that check, or an unreadable VPP read-back
  during it, is retried every 10 s; still unverified 120 s after the first check, the EEPROM mode
  writes run for the rest of the run (ERROR). A kill switch turned on while the check holds the
  inverter keeps its mode 0: sent before that fall-back, or with the default mode once the check
  passes. With several controlled masters each is verified on its own. The startup window is
  enforced by wall clock, and the 60 s retries read only the entities they need (an update entity
  matched by its title included).
- Kill switch already on at start: no basic work mode write on either path (direct VPP: mode 0 once
  for a live command, waiting for a known read-back and a pending target set type check; EEPROM
  path: no mode write until the switch is turned off).
- Winter Reserve direction-reversal cost: `strategies.winter_reserve.direction_reversal_cost_czk`
  (default 2.0 CZK, 0 = off). A grid Charge after an Export, or an Export after a grid Charge (with
  any Self-Use or Hold blocks between them), must gain at least this much more than a plan without
  the reversal, so charge and export run in contiguous blocks instead of alternating every 15
  minutes (owner 2026-11-05: 17 EEPROM mode writes in one evening on fixed buy 3.22 and sell
  7.9–8.9). It steers the plan only and is never counted in the plan cost or profit. A delta, not a
  price threshold. Add-on-only: the add-on value applies over a saved web UI config.
- Inverters without mode 8 (X3-Ultra) are detected at startup and run VPP modes 1–7: force modes and
  Feed-in as mode 4, Hold mode 7; an export curtailment that needs mode 8 uses the export limit
  instead. `control.vpp_direct_path` shows "direct VPP (modes 1-7, no mode 8: <inverter>)".

### Changed

- `control.hold_pv_to_battery` is ignored when the run uses direct VPP control, which runs HOLD as
  mode 7 (INFO once).
- Stale inverter state on the direct VPP path: the end is VPP mode 0, then the default work mode
  only when the inverter's work mode (last read) differs; no VPP command is renewed on stale data (a
  Feed-in or curtailment mode 8 lapses by its 3 min duration). The stale window, the direct VPP
  startup read window and the lever sync wait are one 120 s constant.

## [0.2.73] - 2026-11-03

### Security

- The dashboard price-feed banner is HTML-escaped; a CI check now flags a bare `|e` in the two
  `escape = "none"` templates (review r1 N1).
- Remote-access devices stored as read-only are migrated to full access when the device list loads,
  and the pairing pages no longer label a device read-only (review r1 N6).
- The add-on documentation for `system.trusted_peers` says that only containers on the Home
  Assistant add-on network can reach port 8099 (review r1 N7).
- The Home Assistant access token is sent over plaintext http only to LAN, loopback, overlay or
  Supervisor hosts, for the REST client as well as the websocket (review r1 N4).
- A Home Assistant URL with a user or password in it is refused, so the host check cannot be
  bypassed by userinfo such as `ws://ha.local:8123@evil.com/` (review r1 N5).
- External strategy plugin names are limited to 1-64 letters, digits, spaces, `.`, `_` or `-`, so a
  name can no longer carry a `guard:` reason marker into the schedule (scan #35).

## [0.2.72] - 2026-11-03

### Security

- Dashboard and remote-access pages no longer render slot notes, schedule reasons, strategy names or
  device names as HTML or JavaScript; chart JSON is escaped before embedding in a script element
  (scan #1, #3, #5, #6, #17, #18, #26, #33, #39, #43).
- Refuse web API calls from peers other than the HA ingress proxy and `FLUXION_TRUSTED_PEERS` in the
  add-on; loopback may only read `/api/upgrader/status` and `/health` and call `/mobile/*` (scan #4,
  #7, #19, #34, #36, #48).
- Register remote access (pairing and mobile API) only when `remote_access.enabled` is true (scan
  #20).
- Refuse read-only device pairing until mobile devices are authenticated (scan #2, #42).
- Standalone web listener binds to 127.0.0.1 unless `FLUXION_BIND_ADDR` is set.
- New add-on option `system.trusted_peers`: comma-separated IP addresses that may call FluxION
  besides the HA ingress proxy (exported as `FLUXION_TRUSTED_PEERS`). Default empty.
- Web config updates persist only keys of the typed config; `ha_base_url`, `ha_token` and
  `server_heartbeat` are never written from the web API, and stored values of them are kept (scan
  #37).
- External strategy plugins can no longer forge block identity, learning-warm-up or guard markers,
  and cannot register under a built-in strategy name (scan #9, #11, #16, #35)
- Server dashboard requires `auth.dashboard_token` as a bearer token and returns 404 when unset
  (scan #38)
- Server telemetry retention deletes snapshot child rows in the same transaction as the snapshot
  (scan #13)
- Server clamps stored telemetry timestamps to server time plus 5 minutes (scan #32)
- Server heartbeat recovery check looks up only the reporting instance instead of loading every
  client (scan #22, #27)
- Server logs escape instance IDs, versions and notification subjects supplied by reporters (scan
  #24, #41)
- Heartbeat client sends its shared secret only over HTTPS or to private-network/loopback addresses,
  and does not follow redirects (scan #21)
- `strategy_simulator` example: block aggregation jumps to the next record's block instead of
  stepping through every empty quarter-hour (scan #8).
- `fluxion-sim` batch: report file names are sanitized to `[A-Za-z0-9._-]` with no leading dot, so a
  scenario name cannot escape the output directory (scan #14).
- WinterReserve planner: SOC limits outside 0..=100 are an invalid battery config, and the SOC grid
  is capped at 1000 steps; finer resolutions are coarsened to the cap (scan #23, #30).
- Simulation engine: a prebuilt day must have 96 blocks, otherwise it is rejected (scan #40).
- Replay: a planning horizon of more than 768 records (4 per block over two days) is rejected
  instead of planned (scan #44).
- Price entity blocks whose end is before their start (over 48 h once wrapped) are dropped with a
  WARN before they reach the schedule or the fallback (scan #10).
- A plaintext `ws://` connection carrying the HA access token is refused for public hosts; loopback,
  LAN, `.local`, single-label, Supervisor, NetBird/Tailscale overlay (100.64.0.0/10,
  `.netbird.cloud`, `.ts.net`) addresses stay allowed, and the error says to use https (scan #12,
  #31).
- Two inverters with the same id (trimmed) are refused when saved through the web UI and logged at
  startup; the Supervisor overlay and the control map both use the last entry with that id (scan
  #15).
- HDO sensor state is logged escaped, so a newline in it cannot start a log line (scan #25).
- `control.auto_unlock_inverter` cannot change at runtime: the config API refuses the update, as for
  `mode_control_enabled` (scan #49). A changed `control.max_battery_soc` is accepted with a warning
  that the Back Up reserve limit keeps its startup value until the add-on restarts (scan #46).

## [0.2.71] - 2026-11-03

### Added

- `arbitrage_benchmark` example: replay fixture plus 6-day closed-loop synthetic runs (15-minute
  replans, tomorrow's prices at 13:00, missing on 1 day in 6) for an owner-like and a Jakub-like
  site, with and without force discharge. The planner sees the forecast while the battery runs on
  actual PV and load (lognormal error σ 0.25, fixed seeds); `--perfect-foresight` turns the error
  off, `--seed <n>` changes the noise and `--owner-replay <path>` adds a recorded replay.

### Fixed

- WinterReserve with `export_floor_until_cheap`: when tomorrow's morning is not in the horizon (for
  example tomorrow's prices are missing) and no cheap block is ahead (a flat low-tariff tail after
  the evening peak), the export reserve now ends at the first later block that buys at or below
  `cheap_ref` and nets `min_arbitrage_profit_czk` against this block's sell (losses and wear
  included). Before, the reserve stayed at the full battery and the evening peak did not export.

## [0.2.70] - 2026-11-02

### Added

- Cautious PV for Winter Reserve: once the over-forecast error of the corrected PV forecast reaches
  `strategies.winter_reserve.cautious_pv_mae_pct` (default 25 %) with at least 5 valid days, the
  plan uses the forecast PV times `pv_confidence`, not the forecast itself. It stays on until the
  error drops below `strategies.winter_reserve.cautious_pv_off_pct` (default 20 %), and the state
  survives a restart. The error is Σ max(f − a, 0) / Σ max(f, a) (0–100 %): only sun that was
  forecast but did not come counts. `f` is each day's forecast scaled by the H34 correction factor
  the planner applied that day (now kept with the day's forecast snapshot; days without one, rebuilt
  from HA history or recorded earlier, use the current factor), over the last 7 complete days, and
  the hours and days the correction skips (missing data, curtailed PV, dim days) are left out. It is
  shown as the `cautious_pv` and `cautious_pv_error_pct` attributes of
  `sensor.fluxion_solar_forecast_bias`. With fewer than 5 valid days, or the correction off, the
  local months in `strategies.winter_reserve.cautious_pv_fallback_months` (default
  `[10, 11, 12, 1, 2, 3]`) decide. The night reserve still uses `pv_confidence` in every month. The
  `WinterReserve horizon:` log line shows `cautious_pv=yes|no` with its reason (`mae=39.2%` or
  `fallback month`), and `pv_expected_kwh` is the PV the plan used. The replay example takes
  `--cautious-pv on|off|months`. Why: on 2026-11-02 Jakub's site produced about 30 kWh of a 132 kWh
  forecast, and the plan had skipped the 7.7 CZK night charge. `cautious_pv_mae_pct: 100` with an
  empty month list restores the old behaviour.

## [0.2.69] - 2026-11-02

### Changed

- WinterReserve: in a block where a later allowed export sells above the block's buy price, the
  house runs from the grid (Hold is the default mode instead of Self-Use) and the battery keeps its
  energy for that export; Self-Use must beat Hold by `min_mode_benefit_czk`. Lever blocks (force
  charge, no discharge) are unchanged (owner ruling 2026-11-02, rule 1b).

### Fixed

- Fixed buy prices (`pricing.use_spot_prices_to_buy: false`) keep the spot horizon: with spot sell,
  the price blocks follow the spot timeline for today and tomorrow (buy = fixed price at the block's
  local hour, sell = spot minus the fee); without spot data, fixed blocks cover today and tomorrow
  in local time. Before, only today's blocks (UTC date) were built, so the WinterReserve horizon
  ended at local midnight and the night floor held the whole battery.

## [0.2.68] - 2026-10-29

### Added

- Export floor until the next cheap block: `strategies.winter_reserve.export_floor_until_cheap`
  (default false). Export may go down to the reserve deficit until the next block whose buy is at or
  below the horizon median and below the midpoint of the horizon's cheapest and dearest buy, instead
  of until the next morning, when that block comes first (it also ends an open night). A dear
  majority at the median or a flat horizon keeps the full floor. Needs
  `control.force_discharge_enabled`.
- Capacity-weighted SOC of a parallel pair: per-inverter `battery_extra_prefixes` and
  `battery_extra_capacities_kwh` (each ≥ 0.1 kWh). The SOC an inverter reports is the
  capacity-weighted mean of its own battery and the read-only parallel units' batteries (own
  capacity = `control.battery_capacity_kwh` minus the extras, so that must be the pair's measured
  total). A unit whose SOC is unreadable or that is not live: the last combined SOC is held for up
  to 10 min, then the state read fails instead of using the master's own SOC (−7 to +6 kWh off on
  Jakub's pair).
- Replay example: `--hold-pv-to-battery`, `--plan-hold-to-house`, `--plan-capacity`,
  `--plan-efficiency`; `--param` takes 1/0 for boolean parameters.
- Learning house load: while a configured house-load or consumption history has fewer than 3 days of
  profile (or none), every planned block is the default mode (Self-Use) instead of the planner's
  moves, so a new site runs on its default until the profile is usable. Without a history source
  nothing changes.

### Changed

- HOLD means the house is not served from the battery: the planner models it as PV → house → battery
  → grid with no discharge (direct VPP mode 7), instead of an idle battery that exports the PV
  surplus. In a sunny block the planner now plans Export to sell PV, where it used to rely on HOLD
  exporting the surplus. Export runs as Force Discharge, so above the night floor it also discharges
  the battery. At the floor plus the guard margin it runs as Self-Use, both live and in the replay.
- `control.hold_pv_to_battery` (default false) describes an EEPROM HOLD ("Stop Charge and
  Discharge") that sends PV into the battery first while the house imports, as measured on Jakub's
  SolaX Ultra pair; the planner then models HOLD that way. To be ignored with direct VPP control
  (#648). Keep it false unless a replay on the site shows a gain: on Jakub's site it replayed about
  2 CZK/day worse. A negative PV forecast counts as no PV.
- The add-on options `control.hold_pv_to_battery`,
  `strategies.winter_reserve.export_floor_until_cheap` and `inverters[].battery_extra_*` apply over
  a configuration saved by the web UI.
- Replay `--pv-noise` also perturbs the current block's PV forecast. The replay applies the live
  Export head guard (Self-Use at the night floor plus margin).
- No planned inverter mode write (schedule, drift re-apply, VPR, fixed slots) after more than 120 s
  without new data: the state's time is the master's newest heartbeat `last_updated`, and a failed
  read keeps the previous state, so SOC and mode may be frozen. One good read in the window counts
  as fresh. A running ForceCharge, ForceDischarge or HOLD is ended once with the default mode
  (Self-Use, or Back Up in the Back Up default), because the EEPROM modes do not lapse. A forced
  mode is re-entered only after 60 s of good reads (at least two), and the 300 s mode-change
  debounce still applies, so reads recovering just past 120 s do not flap the inverter. After 2
  stale exits within 60 min the inverter stays in the default basic mode until its state has been
  fresh for 10 min (WARN once, INFO on the end), so reads that keep recovering between longer stalls
  do not cost EEPROM writes. Each exit decides the back-off afresh: an exit with no other in the
  last 60 min waits only the 60 s. WARN once on entry, INFO once on recovery; the kill switch and
  mode-control-off are not gated.
- Liveness per inverter (master or pair unit): live while any heartbeat sensor
  (`<prefix>_grid_voltage*`, `_grid_frequency*`, `_measured_power`, `_inverter_power`,
  `_house_load`, `_pv_power_total`, `_battery_power_charge`) was updated (`last_updated`) within 120
  s; found once from `/api/states` and logged, no age check without any. A master that is not live
  fails the state read; a unit that is not live makes its SOC unreadable, unless it is in standby
  (battery and PV power both within 50 W of 0, so its SOC cannot move: Jakub's slave at its 10 %
  floor at night) while the master shows at most 200 W of PV and is not charging. A failing
  `/api/states` fails the read (WARN once) instead of skipping the check. `last_reported` is not
  used: HA's REST API does not advance it while a value is flat. A unit outage outside standby
  changes modes at the latest 120 s + 10 min (SOC hold) + 120 s after its last heartbeat; a unit
  that fails in standby is found once the master shows over 200 W of PV or charges (by the next
  morning at the latest), then 10 min + 120 s.
- Invalid `inverters[].battery_extra_*` (lengths differ, capacity under 0.1 kWh, own prefix, no
  capacity left for the master) are ignored with a WARN instead of stopping the add-on.
- Replay on Jakub's site, 2026-10-16 03:15Z → end (10.69 days), 80 kWh, end-SOC adjusted: the live
  configuration 147.1 CZK/day (raw 1687.74 CZK against 1676.24 actual, +0.7 %); as released (EEPROM
  HOLD on the site, default HOLD model planned) 130.4; with `hold_pv_to_battery` 132.4; plus force
  discharge, `export_floor_until_cheap`, profit gap 0.5 and wear 0.03: 102.4 as released (102.6 with
  PV noise, 101.6 with a 20 % under-forecast), 104.6 with `hold_pv_to_battery`, 101.9 with
  direct-VPP HOLD. Variants spread a few CZK/day either way (PV noise and the under-forecast move
  these by −5.6 to +1.0), so these are estimates, not upper bounds.

### Fixed

- A matching initial sync (or one skipped for SOC) now records the hardware mode as the current
  mode. After a restart in the middle of ForceCharge, the kill switch compared Self-Use with
  Self-Use and wrote nothing.
- The kill switch sets the default basic mode: Back Up Mode with the user's minimum SOC in the Back
  Up default, not always Self-Use.
- Mode drift re-apply ignores read-backs from before a mode write and forgets earlier mismatches, so
  a resumed mode is not re-sent 5 s later.

## [0.2.67] - 2026-10-21

### Added

- Export-only mode (brief H37): add-on option `control.mode_control_enabled` (default true). When
  false, FluxION writes only the export limit (curtailment at or below
  `export_curtail_at_or_below_czk` and its restore, with the unlock-if-needed step): no work mode
  from any path (schedule, initial sync, drift re-apply, Back Up default, fixed slots, VPR, kill
  switch Self-Use), no Back Up minimum SOC, HotStandBy, battery awaken or pre-wake, and no unlock on
  a lock event. The adapter refuses mode writes as a second line of defence. Planning, prices,
  alerts and the dashboard keep running; the header shows "mode control off". The kill switch and
  the automation lever still stop curtailment. Applied over a saved web UI config like the H33-H36
  add-on-only options. Fixed for the add-on's run: a change needs an add-on restart, the config API
  refuses a different value and the ECS config update keeps the running one.
- Separate control entity prefix (brief H36): add-on option `inverters[].control_entity_prefix`
  (default empty = unchanged). When set, every `select.*`, `number.*`, `button.*`, `switch.*` and
  `time.*` entity FluxION reads or writes for that inverter (work mode, manual mode, export limit,
  lock state, Back Up minimum SOC, battery awaken, HotStandBy) uses it, while sensors keep
  `entity_prefix`; for SolaX Modbus installs with `sensor.solax_*` sensors and
  `select.solax_inverter_*` controls. Applied over a saved web UI config too. The startup log shows
  each inverter's entity and control prefix.

### Changed

- The "not curtailing" warning for an unknown or 0 W export limit now says to set the inverter's
  export limit above 0 W (brief H37).
- The add-on inverter "no match in the web UI config" warning is logged only when that add-on
  inverter sets a non-empty `control_entity_prefix` (H36 review).

## [0.2.66] - 2026-10-19

### Added

- Price feed check and OTE fallback: when the spot price entity lacks tomorrow's prices after 13:45
  Europe/Prague (option `pricing.tomorrow_prices_check_time`), or prices for the rest of today,
  FluxION warns once per hour, shows a dashboard banner, keeps one HA notification
  (`fluxion_prices_missing`, option `pricing.price_alert_notification`, default on) and fills only
  the missing slots from the OTE day-ahead market (option `pricing.ote_fallback_enabled`, default
  on), after checking OTE against the entity's prices of today (on the second day of an outage,
  against the last check, used for its own day and the next only). With a separate buy price entity,
  slots are filled only when buy = a × spot + b fits exactly. Add-on options of H33/H34/H35
  (`battery_wear_cost_czk_per_kwh`, `battery_efficiency`, `pv_forecast_correction_enabled`,
  `ote_fallback_enabled`, `price_alert_notification`, `tomorrow_prices_check_time`) now apply on
  installs with a web UI config (`/data/config.json`), which used to hide them. Filled blocks carry
  `price_source: "ote_fallback"` in the chart and export data.

## [0.2.65] - 2026-10-19

### Added

- Battery cost of charge: FluxION tracks what the energy in the battery cost — solar at the sale it
  replaced (0 when it could not have been sold), grid at the full buy price, both divided by the
  round-trip efficiency plus wear — as a weighted average over the usable energy, reset when the
  battery reaches its minimum. Shown on the dashboard battery card.
- Self-correcting solar forecast: the Open-Meteo forecast is scaled by measured ÷ forecast PV over
  the last 7 days (curtailed and incomplete hours excluded, clamped 0.5–1.5, at least 3 valid days).
  The chart shows the raw and corrected forecast. Option
  `solar_forecast.pv_forecast_correction_enabled` (default on).
- Add-on options `control.battery_wear_cost_czk_per_kwh` (default 0.1) and
  `control.battery_efficiency` (one-way, default 0.95).

### Changed

- The battery is planned as a buffer: while solar is still expected today, a grid charge stops short
  of full by the expected solar surplus; late in the day and at night it may fill to 100 % in the
  cheapest blocks.
- Battery export (only with `force_discharge_enabled`) requires sell − cost of charge ≥
  `min_arbitrage_profit_czk` (default now 2.0) and never goes below the night reserve. Energy left
  at the end of the plan is valued at the cost of charge, capped at the previous value.

## [0.2.64] - 2026-10-19

### Fixed

- Winter Reserve no longer plans tiny grid top-ups into an almost full battery (e.g. 98→100 %),
  which the SOC guard stopped within minutes and the next block repeated. A charge block must store
  at least one mode-change interval's worth of energy before the guard cutoff (max SOC − 1 %).
- After a guard write inside a block, the next block's planned mode change is applied at the
  boundary instead of being held by the 5-minute debounce.
- After a restart, the first plan waits (up to 90 s) for the house-load history, so it is no longer
  built on a flat default load.
- Backtest: yesterday (still incomplete) is cached for 15 minutes, a request queued behind another
  day's load gives up after 120 s with a clear message, and a failed HDO sensor lookup prices the
  day at the high tariff instead of failing.

## [0.2.63] - 2026-10-17

### Fixed

- After a restart, the first plan waits (up to 30 s) for the HDO tariff schedule, so it is no longer
  priced at the high grid fee for every block.

### Changed

- The backtest page (`/backtest`) works on the add-on again, on this site's own Home Assistant
  history: pick a past local day (as far back as the recorder keeps, ~10 days) and compare what
  actually happened, plain self-use and Winter Reserve with the live settings, block by block, with
  the live fees and HDO tariff. The old SQLite backtest (`FLUXION_BACKTEST_DB`) is retired.

## [0.2.62] - 2026-10-17

### Fixed

- HDO grid fees are now add-on options (`pricing.hdo_low_tariff_czk`,
  `pricing.hdo_high_tariff_czk`). The runtime already used them, but the add-on schema had no such
  keys, so every site ran on the 0.5 / 1.8 defaults.

## [0.2.61] - 2026-10-17

### Fixed

- Inverter mode changes now happen at 15-minute block boundaries. Inside a block the mode only
  changes for a user action (levers, VPR, kill switch, fixed slot, default mode, config change) or a
  safety stop; planner re-decisions wait for the next block. This ends the write at :00 being undone
  at :05 on every block.
- The planner no longer keeps Hold forever once applied: Self-Use/Hold hysteresis now compares
  keeping the mode for the whole run the plan would switch for, and the projection of later blocks
  uses the same rule as the current block.
- The `pricing.spot_buy_fee_czk` / `spot_sell_fee_czk` add-on options are now honoured (they were
  ignored and 0.5 was used).
- Dashboard labels planner Hold blocks as "Hold" instead of "Self-Use".
- The backtest page is opt-in (`FLUXION_BACKTEST_DB`); it no longer returns errors with developer
  file paths on the add-on.

## [0.2.60] - 2026-10-16

### Fixed

- Add-on start-up banner reports `system.debug_mode` (it always printed "Debug mode: true").
- Dashboard in the Backup default mode: the predicted SOC line stops at the Back Up minimum (the
  planner's floor) instead of draining to the hardware minimum; PV still charges above it, Force
  Charge/Discharge blocks are unchanged. Chart bars, tooltip and Upcoming Schedule show the blocks
  the executor runs as Back Up Mode as "Back Up Mode (25%)" in the Back Up colour. The chart refresh
  now updates the predicted SOC line, and the chart and schedule refresh right after the
  default-mode switch.
- `history.consumption_entity` and `history.solar_production_entity` are add-on options. When unset,
  the consumption entity is derived from the first inverter's prefix
  (`sensor.<prefix>_today_s_import_energy`), so sites whose prefix is not `solax` get daily
  summaries and the EMA.

## [0.2.59] - 2026-10-16

### Fixed

- Dashboard price chart: HDO tariff periods show as a strip when a block's grid fee is 0, and the
  chart's fee bars use the same pricing HDO fees the planner adds (they came from the
  WinterAdaptiveV3 settings).
- Avg Consumption works when there are no daily import summaries, and is drawn at the right hours
  (the profile is per UTC hour).
- PV history is averaged into 15-minute blocks, so the PV line fills in; new Solar Forecast line for
  the remaining blocks, on by default.

### Added

- `inverters[].pv_extra_prefixes`: read-only PV of parallel units (e.g. a SolaX Ultra slave) added
  to the inverter's PV power and solar energy for the dashboard and forecast accuracy. Nothing is
  ever written to these units, and their battery, grid, house-load and mode sensors are not read.

## [0.2.58] - 2026-10-16

### Added

- Default mode switch on the dashboard: Self-Use or Backup. In Backup the planner's Self-Use blocks
  run as SolaX Back Up Mode, the inverter's backup minimum SOC is set to the chosen target, and the
  planner never discharges below it. `PUT /api/user-control/default-mode`.

### Fixed

- The backup minimum SOC is re-written whenever the target changes, also while the inverter is
  already in Back Up Mode, and Back Up Mode is never entered with an unknown minimum.

## [0.2.57] - 2026-10-16

### Fixed

- The planner load comes from the 7-day house-load profile even when the consumption history entity
  is missing. Before, such a site planned on the inverter's live house-load reading, which on a
  parallel master includes the slave's charging (about 17 kW) and fed back into grid charging.
- Without load history the planner uses the configured average load, never the live reading.
- Winter Reserve re-plans as soon as the load profile or the PV forecast changes.

## [0.2.56] - 2026-10-16

### Fixed

- Winter Reserve plans and buys on the expected solar and load forecast. The conservative view (PV x
  pv_confidence, load x safety margin) now only sizes the night reserve and the export guard, so the
  planner no longer grid-charges energy the sun will deliver.
- Winter Reserve recognises the coming morning when the plan starts in the last hours of the night
  (before 08:00 local). It used to need a 4 h night inside the plan, so from about 05:15 the whole
  battery became the night reserve.

### Added

- One `WinterReserve horizon:` log line per replan and the planner input in
  `/data/winter_reserve_last_plan.json`, so a plan can be replayed offline.

## [0.2.55] - 2026-10-16

### Fixed

- **Add-on options can be saved again.** 0.2.52–0.2.54 declared
  `solar_forecast.actual_pv_power_entities` with an enum schema, so Supervisor rejected every
  options save. It is now a list of entity ids.

## [0.2.54] - 2026-10-16

### Fixed

- **Solar forecast accuracy check is more robust.**
  - If HA's entity registry is unreachable at startup, provider discovery retries every 5 minutes
    instead of staying on name-only matching.
  - A day is counted only when every roof plane's forecast and every PV sensor's statistics are
    complete.
  - Actual production is read after 22:00.
  - `sensor.fluxion_solar_forecast_bias` is republished every 15 minutes, so it survives an HA
    restart.

## [0.2.53] - 2026-10-16

### Fixed

- The add-on image builds again. 0.2.52 failed because the published workspace differs from the
  lockfile's. This version carries everything listed under 0.2.51 and 0.2.52.

## [0.2.52] - 2026-10-16

### Changed

- **Solar forecast uses Open-Meteo only.** Forecast sensors are picked by integration
  (`solar_forecast.provider`, default `open_meteo_solar_forecast`), so a second provider such as
  Forecast.Solar is no longer added on top. Several Open-Meteo entries (one per roof plane) are
  still summed.

### Added

- **Solar forecast accuracy check.** FluxION stores each morning's forecast for the day, compares it
  with the actual PV production in the evening (`solar_forecast.actual_pv_power_entities`, default
  each inverter's `pv_power_total`) and publishes `sensor.fluxion_solar_forecast_bias`. When the
  7-day bias exceeds 10 %, it posts a notification to fix the Open-Meteo setup.

### Fixed

- The add-on image is built from `Cargo.lock`; 0.2.51 failed to build after an upstream crate was
  yanked. 0.2.51's fix (keep Self-Use in solar blocks) ships in this version.

## [0.2.51] - 2026-10-16

### Fixed

- **No more Self-Use / Hold flipping in the morning.** The 1 CZK switch threshold from 0.2.50 now
  also keeps Self-Use in blocks with a solar forecast. A held Hold is still never kept while solar
  is expected, so it can't block solar charging.

## [0.2.50] - 2026-10-16

### Fixed

- **Winter Reserve no longer flips between Self-Use and battery Hold at night.** A switch between
  the two now needs at least `mode_switch_min_benefit_czk` (default 1.0 CZK) of expected gain over
  the mode currently planned. Only the live block is affected, and only in blocks without solar.
  Grid charging and export decisions are unchanged. Set it to 0 to switch it off.

## [0.2.49] - 2026-10-15

### Fixed

- **Wake the SolaX before a grid charge, not at it.** A SolaX in Idle Mode takes about 5 minutes to
  reach Normal. FluxION now presses `battery_awaken` up to 10 minutes before a planned Force Charge,
  so the cheap block isn't lost. It never presses while automation is disabled, a VPR window is
  active, user control is off, the battery is full, or in debug mode.
- **The "grid charging not running" check waits until the inverter reports Normal mode** (up to 15
  minutes), and stays silent if the charge run has already ended.

## [0.2.48] - 2026-10-15

### Added

- **Separate buy-price sensor** (`pricing.buy_price_entity`). Use it for sites whose buy price is a
  different HA sensor from the spot/sell price, for example spot × 1.21 with VAT. A failed read
  reuses the last good buy prices; blocks the sensor doesn't cover use spot × the observed buy/spot
  ratio. The sensor is read at most once a minute. If unset, nothing changes.

### Fixed

- **The dashboard entities, lock guard and night usage now use the configured inverter's prefix**
  instead of the `solax` default.
- **No more Hold ↔ Self-Use flapping at the SOC floor overnight.** When both modes leave the battery
  and grid the same, the applied mode is kept (only in blocks without PV, so PV charging is never
  blocked).

## [0.2.47] - 2026-10-15

### Added

- **SolaX / SolaX Ultra auto-detection.** At startup FluxION checks which battery-SOC sensor each
  configured SolaX inverter has (`_battery_capacity` = SolaX, `_battery_total_capacity_charge` =
  Ultra) and uses the matching entities, whatever `vendor` says. A mismatch is logged as a warning.

### Fixed

- **HotStandBy is resolved per inverter.** In an HA with several SolaX inverters, FluxION only uses
  the configured inverter's own HotStandBy entity (`switch.<id>_hotstandby`,
  `select.<id>_hotstandby`, or the registry entry from the same integration entry). It never uses
  another inverter's. The missing-candidate probe no longer logs an error.
- The charge-running check works on SolaX Ultra, which has no `inverter_bdc_status` sensor.

## [0.2.46] - 2026-10-15

### Added

- **SolaX readiness guards before every inverter write.**
  - **Unlock:** if `select.<id>_lock_state` is "Locked", FluxION selects "Unlocked" and waits for
    the read-back (up to 10 s) before writing. "Unlocked - Advanced" is left alone. If the inverter
    stays locked, the write is skipped and retried. `control.auto_unlock_inverter` now defaults to
    true.
  - **HotStandBy:** found by name or in the HA entity registry (`control.hot_standby_entity`
    overrides). Checked every 5 minutes and switched back on if off (at most once an hour, with a
    notification). Set `control.ensure_hot_standby: false` to disable.
  - **Wake:** before a grid charge, if the inverter is not in Normal mode, FluxION presses
    `button.<id>_battery_awaken`. If the battery is not charging 5 minutes after a charge starts,
    you get a notification.

## [0.2.45] - 2026-10-14

### Added

- **Node-RED dashboard entities.** FluxION publishes `sensor.fluxion_pv_work_mode_plan` (same
  attributes as Node-RED's `sensor.pv_work_mode_plan`: `date`, `blocks`, `prices`, `price_stats`),
  `sensor.fluxion_aktivni_pracovni_rezim` and `sensor.fluxion_prum_nocni_vyuziti_baterie`. Dashboard
  cards only need their entity ids changed. `prices` covers today.
- **Inverter lock guard (SolaX).** When `select.<id>_lock_state` reads "Locked", FluxION creates one
  persistent notification; with `control.auto_unlock_inverter: true` (default on) it selects
  "Unlocked" once, never in debug mode.
- **Daily plan notification** at 00:15 with `notifications.daily_plan: true` (default off).
- **SolaX readiness guards.** Every inverter write first checks the lock (unlock and read-back, or
  skip the write when `control.auto_unlock_inverter` is off; default on), wakes the inverter with
  `button.<id>_battery_awaken` before ForceCharge when the run mode is not Normal (at most every 10
  min), and warns once if the battery is not charging 5 minutes after ForceCharge. HotStandBy
  (`control.hot_standby_entity`, auto-detected, `control.ensure_hot_standby`, default on) is checked
  at startup and every 5 minutes and turned on at most once an hour.

### Fixed

- **House-load profile now actually loads.** The 7-day history request timed out after 10 s; it now
  uses a minimal response with a 60 s timeout. A fallback to the import profile logs a warning with
  the reason.
- **Profile robustness.** Hours with no data take their neighbours' average instead of 0; the 75th
  percentile is capped at 1.5× the mean so a few EV-charging days don't make the planner hold all
  day.
- A blocked Force Discharge fixed slot no longer resends Self Use every 5 minutes.
- Enabling force discharge no longer blocks saving the configuration (it is a warning).
- An export-limit restore is kept until confirmed, gives up after three rounds, and respects a lower
  limit set by the owner.
- Lever migration after an HA restart no longer skips untouched helpers.

## [0.2.44] - 2026-10-14

### Fixed

- **Evening battery planning.** The planner's load profile came from grid import, which is near zero
  at midday and low in the evening because the battery covers it, so it expected about half the real
  evening load and spent the battery before the most expensive hours. The profile now comes from the
  house-load power (`history.house_load_power_entity`, default the SolaX house load), time-weighted
  over 7 days, and the planner uses the higher of the mean and the 75th percentile times
  `control.planner_load_margin` (default 1.10). With a short battery it now holds charge in the
  mid-priced hours before the peak.
- **Lever migration** never overwrites a helper the user has changed.

### Safety

- **Export limit never exceeds the site cap.** Every export-limit write is clamped to the lowest of
  the inverter entity's maximum, `control.maximum_export_power_w` and the new optional
  `control.export_limit_hard_cap_w`. The adapter refuses a write above the entity maximum, or when
  the maximum cannot be read. A restore goes only to the exact value read back before curtailing;
  with an unknown previous limit FluxION does not curtail. Curtailment writes
  `control.export_limit_min_w` (default 0).
- **Export curtailment is off by default** (`control.export_curtailment_enabled: false`).
- **Battery force discharge is off by default** (`control.force_discharge_enabled: false`). SolaX
  Force Discharge runs at full battery power and is not yet capped to the export limit, so the
  planner does not schedule it, VPR "Vybíjení baterie" applies Self Use, and execution never sends
  it.

## [0.2.43] - 2026-10-14

### Added

- **FVE-Automatizace levers in FluxION.** FluxION creates its own HA helpers ("FluxION …") for the
  manual work mode (VPR) with start/stop, the automation kill switch, morning/evening discharge
  hours and minimum SOC, and the force-charge / no-discharge price thresholds. Values are copied
  once from the Node-RED entities (the VPR itself is not copied). Node-RED is no longer needed for
  inverter control.
- **VPR (manual work mode)** has the highest priority, also above the kill switch. It is a one-time
  window: it is applied once and reset to "Žádný" when it ends. A window across midnight survives an
  HA restart.
- **Kill switch.** With "FluxION Zakázat automatizaci" on, FluxION sets Self Use once and then
  leaves the inverter alone (VPR still applies). Turning it off re-reads the inverter's real mode.
- **Planner levers.** Price ≤ force-charge threshold → charge; price ≤ no-discharge threshold → Back
  Up (no discharge); morning/evening discharge limit export to the best N hours of each window and
  never below the set SOC. Lever changes re-plan immediately.
- **"Prodej do sítě"** maps to SolaX Feed-in Priority.
- **Export curtailment.** At sell price ≤ `control.export_curtail_at_or_below_czk` (default 0) the
  export limit is set to 0 W and the inverter's previous limit is restored afterwards.
- **Fixed buy price.** With `use_spot_prices_to_buy: false` the planner uses `fixed_buy_price_czk`
  at local time plus the HDO distribution fee.

### Fixed

- **Debug → live** switched at runtime now applies the planned mode immediately.
- **Mode drift.** If another controller changes the inverter mode, FluxION re-applies its mode (at
  most every 5 minutes; never while the kill switch is on). SolaX manual sub-modes are read exactly.
- **Chart battery forecast** uses the 7-day load profile, the PV forecast and a night window from
  yesterday's PV, so the SOC line falls through the evening and night.

### Changed

- The per-block "profit" is no longer shown; a daily saving against plain self-use follows.

## [0.2.42] - 2026-10-14

### Fixed

- **Price chart HDO times.** The dashboard matched local HDO windows against UTC block times, so
  high/low tariff colours and effective prices were drawn two hours late (CEST). Planning was not
  affected; it already priced blocks in local time.
- **Duplicate HDO sensors.** When two HDO sensors match (e.g. an old leftover set and the device's
  set), FluxION now picks the most recently updated one instead of the first by name.

## [0.2.41] - 2026-10-14

### Changed

- **HDO auto-detection.** FluxION finds the ČEZ HDO sensor by its content, not its name. It prefers
  a sensor with a `schedule` attribute (the "HDO schedule" sensor), then one with `raw_json`
  signals, then the configured name prefix. This works with site-specific suffixes (`_5946_evv1`)
  and renamed entities. The chosen entity is logged once.
- The `schedule` attribute (explicit NT/VT windows with UTC offsets) is parsed as an HDO source.

### Fixed

- The add-on no longer logs `ERROR Entity not found: sensor.cez_hdo_raw_data` on every HDO poll when
  the entity has a suffix.

## [0.2.40] - 2026-10-14

### Added

- **Winter Reserve strategy** (`strategies.winter_reserve`, enabled by default, priority 120). It
  plans the next 24–48 h every 15 minutes with dynamic programming over battery energy:
  - Charges in the cheapest blocks, from solar or grid. Grid charging only happens at or below the
    median buy price.
  - Sells only when `sell − cheap_ref / efficiency − wear ≥ min_arbitrage_profit_czk` (default 3
    CZK). `cheap_ref` is the average of the cheapest 20% of horizon buy prices.
  - Keeps a night reserve, so the battery covers the house until solar covers the load again. Night
    is detected from the PV and load forecasts, not clock hours. Reserve energy is only sold at
    `insane_price_multiplier × cheap_ref` (default 3×).
  - Re-plans when prices, SOC or the horizon change. Runtime guards stop exports near the reserve
    and stop charging near max SOC.
- Per-block solar forecasts (Open-Meteo `watts` / `wh_period`) are passed to strategies.
- Display timezone: the UI shows times in the Home Assistant timezone. When that is unknown, it
  shows them in a timezone chosen in the settings (`system.display_timezone`), with a banner
  prompting the choice. Every timestamp is converted on its own, so DST days are correct.
- History export and replay tools for backtesting strategies (`tools/winter_reserve`,
  `examples/winter_reserve_replay.rs`).

### Fixed

- The HDO tariff was never applied to scheduling, so every block used the high grid fee. HDO windows
  were also matched in UTC instead of local time.
- The operator buy fee was missing from effective buy prices when buying at spot.
- The hourly consumption profile lost the hour around the local-midnight sensor reset.
- The short force-run filter no longer overrides Winter Reserve's planned single-block actions.

### Changed

- `auto_update` (the `fluxion-upgrader` self-update mode) now defaults to `false`. The add-on starts
  FluxION directly, as in 0.2.37, until the upgrader has been field-tested.
- All internal time is UTC; local time is only used at ingest (HDO windows) and display.

## [0.2.38] - 2026-02-22

### Added

- **`fluxion-upgrader` crate** — New OTA self-updating binary that runs as PID 1 in Docker
  containers. Manages the FluxION binary lifecycle with automatic over-the-air updates via GitHub
  Releases:
  - Release detection via GitHub Releases API with configurable `release_branch` (nightly/stable)
  - SHA-256 verification of downloaded binaries for security
  - Atomic update operations with automatic rollback on failure
  - Calm-period detection before upgrades (waits for low-activity window to minimise disruption)
  - Backup/restore subsystem preserving the previous binary for rollback
  - Process supervisor managing the child `fluxion` process, forwarding signals, restarting on
    crash, and coordinating graceful shutdown during upgrades
  - Persistent state across restarts (`/data/upgrader-state.json`)
  - Upgrade event telemetry reporting
  - CLI flags: `--verbose`, `--dry-run`, `--check-update`
  - 30 unit tests covering core modules
- **Binary release CI workflow** (`.github/workflows/build-release-binaries.yml`) — Builds and
  publishes `fluxion` and `fluxion-upgrader` binaries for `x86_64` and `aarch64` on every GitHub
  release tag, using a self-hosted runner for the ARM target.
- **aarch64 cross-compilation support in Nix flake** — `flake.nix` updated to allow targeting
  `aarch64-unknown-linux-musl` for statically-linked ARM releases.

### Changed

- **CI pipeline** (`.github/workflows/ci.yml`) updated to integrate the new binary release jobs and
  self-hosted runner configuration.
- **GitLab CI** (`.gitlab-ci.yml`) extended with additional stages aligned with the multi-repo
  publish pipeline.
- **Dockerfile** updated to accommodate the upgrader-as-PID-1 model.

### Documentation

- **Major docs restructure** — All developer and operational documentation reorganised under a clear
  hierarchy:
  - `docs/architecture/` — ARCHITECTURE, ECONOMIC_OPTIMIZATION, SCHEDULING, REMOTE_ACCESS,
    BUILD_SYSTEM
  - `docs/guides/` — CONFIGURATION, DEPLOYMENT, TESTING, I18N, NIX_DOCKER, WEB_UI, CUSTOM_STRATEGIES
  - `docs/operations/` — CI_CD, DEPLOYMENT_FLOW, UPGRADER
  - `docs/reference/` — STRATEGIES, SCHEDULING_CONSTRAINTS, SIMULATION, COST_CALCULATION, TELEMETRY,
    SOLAX
  - `docs/vision/` — Premium subscription, tablet dashboard, AI automations specs
  - Stale root-level docs (DEPLOYMENT_FLOW.md, DEPLOYMENT_SETUP.md, README-Docker.md, etc.) removed
- **`docs/operations/UPGRADER.md`** — Comprehensive guide covering upgrader architecture, config
  options, deployment model, update flow, rollback behaviour, and troubleshooting.
- **Monorepo `CLAUDE.md`** — Created root-level development guide covering repository layout, Nix
  shells, common commands, CI/CD, and architecture overview.
- **`fluxion-mobile/CLAUDE.md`** — Added mobile app development guide.

## [0.2.37] - 2026-02-15

### Added

- **Telemetry pipeline** — Heartbeat client now collects full telemetry from `WebQueryResponse`
  (inverter state, schedule, prices, SOC predictions, consumption, solar, HDO) and sends it to
  `fluxion-server` every 5 minutes.
- **Schedule telemetry types** — `ScheduleBlockTelemetry`, `ScheduleTelemetry`, and
  `SocPredictionPoint` in `fluxion-shared` for tracking every strategy decision per block.
- **Server DB expanded** — New `schedule_blocks` and `soc_predictions` tables with foreign keys to
  `telemetry_snapshots`; 8 new columns on `telemetry_snapshots` for aggregated metrics.
- **Python analysis CLI** (`analysis/analyze_telemetry.py`) — 5 subcommands (summary, decisions,
  accuracy, prices, charts) for analyzing telemetry data from the server SQLite DB.
- **`fluxion-mobile-types` shared crate** — Compile-time API contract validation between server
  (`fluxion-web`) and mobile app (`fluxion-mobile`), replacing runtime JSON field parsing.
- **Parameter sweep analysis** — Script and comprehensive results CSV for strategy optimization.

### Changed

- Mobile API endpoints and credentials module refactored to use shared types from
  `fluxion-mobile-types`.
- Heartbeat handler extracts and stores schedule blocks and SOC predictions from telemetry.
- Telemetry cleanup tasks now include `schedule_blocks` and `soc_predictions` tables.

### Documentation

- **Mobile architecture documentation** — Comprehensive CLAUDE.md section covering:
  - QR-code-based pairing flow with x25519 key generation and Tor v3 client auth
  - Security model (Tor hidden service, device authentication, encrypted storage)
  - Connection architecture diagram showing full data flow from QR scan to authenticated requests
  - Mobile API endpoints (served over Tor) and server-side admin API
  - Shared API types (`fluxion-mobile-types`) with modification guide
  - Server-side file layout (`./data/tor/` structure, torrc generation, device registry)
  - Offline-first caching strategy (UI bundle versioning, state snapshots)
  - Build requirements and cross-compilation notes (Android SDK, NDK, bundled sqlite3)
- **Documentation maintenance rules** — Added to CLAUDE.md: guidelines for updating docs after
  implementing new features (Project Structure, data flows, types, usage instructions).
- **Project memory** — Created MEMORY.md with crate dependency map, key patterns, mobile API
  architecture notes, files modified per feature, and common pitfalls.

## [0.2.36] - 2026-02-15

### Added

- **Mobile remote access via Tor** — Full implementation of zero-cloud-dependency mobile monitoring
  and control over Tor hidden services:
  - Server-side Tor hidden service infrastructure with x25519 client authorization.
  - QR-code-based device pairing protocol.
  - REST API for remote status, pairing, device management, and mobile control.
  - Remote access management page in the HA dashboard.
  - Tauri 2.0 mobile app (Android) with offline-first architecture, PIN lock screen, dark theme UI,
    battery SOC gauge, energy flow display, and canvas price chart.
  - Real Arti Tor client replacing stub, with persistent credential storage.
  - Mobile UI bundle versioning and automatic update checks.
  - Android build support via `nix develop .#mobile` devShell (Android SDK 36, NDK 26, JDK 17).
  - English and Czech translations for mobile UI.
- **Winter Adaptive V10 strategy** — Dynamic battery budget allocation strategy with configurable
  overrides via TOML files in simulations.
- **Winter Adaptive V20 strategy** — Enhanced adaptive budgeting with DayMetrics-driven parameter
  resolution for market-aware behavior, configurable thresholds for solar availability, volatility,
  price levels, and tomorrow's outlook.
- **Fixed Price Arbitrage strategy** — New strategy for leveraging fixed-price energy contracts with
  spot market selling, including dynamic spot sell price computation.
- **Day profiling module** (`day_profiling.rs`) — Precise day metrics computation including price
  statistics (coefficient of variation, spread ratio, negative fraction), solar and consumption
  ratio estimations, and daily consumption forecasting.
- **NoChargeNoDischarge battery mode** — New inverter operation mode to hold battery charge while
  powering the house from grid, with full scheduling and simulation support.
- **HoldCharge action** — Preserve battery SOC using BackUpMode for upcoming expensive hours, with
  smart charge block calculation, consecutive charge grouping, gap bridging, and short self-use gap
  removal.
- **Solar forecasting enhancements** — New fields for remaining-today and tomorrow solar forecasts,
  sunrise/sunset estimation, and solar-weighted block cost estimation.
- **Heartbeat monitoring system** — `fluxion-shared` crate with centralized telemetry and heartbeat
  types; heartbeat client sends periodic status updates to `fluxion-server`.
- **`fluxion-server` binary** — Standalone monitoring server with dashboard, database, email alerts,
  and NixOS module, deployed via automated scripts.
- **`fluxion-version` binary** — Simple binary to print the package version.
- **Ralph Loop optimization framework** — Iterative AI-driven strategy optimization with benchmark
  tools, C10 parameter sweep analysis scripts and charts, and tracking prompts.
- **Strategy configuration overrides** — Support for `--strategy-config <path.toml>` in simulations
  for runtime parameter tuning.
- **Strategy registry** — Centralized registry for all strategies (V1-V10, V20, C10, C20) with
  listing, info, and dynamic configuration support.

### Changed

- **Profit calculation** improved to use effective price (spot + grid fee + buy fee) for import
  costs and subtract battery average charge cost basis from savings.
- **Default thresholds adjusted** — `min_export_spread_czk` lowered from 5.0 to 3.0 CZK,
  `min_soc_after_export` reduced from 35% to 25%, `expensive_level_threshold` decreased from 0.5 to
  0.3.
- **HDO entity resolution** enhanced with fallback prefix search for robustness.
- **CI pipeline** migrated to NixOS-based Docker runner image with simplified job configuration.
- **Dashboard UI** updated with solar-weighted cost estimation and savings visualization.
- **Simulation engine** updated with effective price calculation and improved block handling with
  hourly consumption profiles.

### Removed

- **Winter Adaptive V6 strategy** — Removed along with all associated configuration, modules, and
  references.
- **Deprecated logic** — Removed obsolete battery arbitrage fields, evaluation timeout from plugin
  manager, and deprecated economic calculation utilities.
- **Rust plugin adapter** — Removed `builtin/rust_adapter.rs` and unused plugin manager APIs.

### Fixed

- Clippy warnings resolved across remote access and config modules (derive Default, must_use
  annotations, idiomatic error handling, let-else patterns).

## [0.2.35] - 2026-01-27

### Fixed

- Fixed Docker build failure caused by cross-device link error (OS error 18) when
  `rust-toolchain.toml` triggered a rustup toolchain update inside Docker's overlay filesystem. The
  file is no longer copied into the Docker build context, as the stable toolchain installed by
  rustup is sufficient for release builds.

### Changed

- Reformatted documentation and scripts for consistency: `CLAUDE.md` table/paragraph line wrapping,
  `config.example.toml` alignment, and `week_simulation.sh` indentation.

## [0.2.34] - 2026-01-26

### Added

- **Winter Adaptive V8 strategy** — Top-N peak discharge optimizer targeting the absolute
  highest-priced blocks. Features predictive battery SOC simulation, configurable discharge block
  count (default 8 = 2 hours), 3 CZK minimum spread requirement, and smart export policy with SOC
  threshold protection.
- **Winter Adaptive V9 strategy** (now the default) — Solar-aware morning peak optimizer. On sunny
  days (>5 kWh solar forecast), performs minimal grid charging to cover only the morning peak (6-9
  AM) and lets solar charge the battery during the day. On low-solar days, falls back to full
  arbitrage mode like V8. Achieves ~40% savings on winter days with optimal solar utilization on
  sunny days.
- **Solar forecast integration** — Fetches solar production forecasts from Home Assistant sensors.
  Supports multiple PV arrays via sensor pattern matching. Passes today's total, remaining, and
  tomorrow's forecast through `EvaluationContext` so strategies can make solar-aware decisions.
- **User control persistence** — Manual override of battery charging/discharging with automatic
  timeout and state restoration. Includes `UserControlState`/`UserControlMode` types, file-based
  persistence, and REST API endpoints.
- **Web UI solar forecast display** — Dashboard now shows today's total solar forecast, remaining
  forecast, and tomorrow's forecast.
- **Week simulation script** (`scripts/week_simulation.sh`) — Multi-day simulation tool with SOC
  carry-over between days, cost aggregation, and savings comparison vs no-battery baseline.
- **Simulator solar forecast support** — Added `--solar none|moderate|high` CLI flag, synthetic
  solar profiles, and historical solar data loading from the database.

### Changed

- **V9 is now the default strategy** for new installations, replacing V7. Updated defaults in
  `fluxion-types`, HA addon `config.yaml`, and `config.example.toml`.
- **Existing strategies improved with solar awareness** — V7 now reduces grid charging when solar
  production is expected; V8 improved discharge timing and spread calculations.
- **EvaluationContext expanded** with `solar_forecast_total_today_kwh`,
  `solar_forecast_remaining_today_kwh`, `solar_forecast_tomorrow_kwh`, and
  `battery_avg_charge_price_czk_per_kwh` fields.

### Fixed

- **V8 config exposure** — `WinterAdaptiveV8Config` was missing from `StrategiesConfig`; V8 now
  properly receives user configuration instead of falling back to defaults.
- **Solar forecast enabled logic** — Was always evaluating to `true` regardless of config; now
  properly respects the configured default.

## [0.2.33] - 2026-01-19

### Added

- **Winter Adaptive V5, V6, and V7 strategies** — Three new arbitrage strategies with progressively
  better optimization. V7 is the new default strategy, featuring unconstrained multi-cycle arbitrage
  that achieves 22-87% cost reduction across all market scenarios (volatile, negative prices, usual
  day, elevated, HDO).
- **Winter Adaptive V4 strategy** — New strategy variant with full configuration pipeline and Home
  Assistant addon support.
- **Strategy Simulator web UI** — New "Simulation" tab in the web dashboard allowing interactive
  strategy comparison against synthetic price scenarios.
- **CLI strategy simulator (`fluxion-sim`)** — New command-line tool for running strategy
  simulations against historical SQLite data or synthetic scenarios, with CSV output support.
- **Synthetic price scenarios** — Five built-in market scenarios for strategy testing: `usual_day`,
  `volatile`, `elevated_day`, `negative_prices`, `hdo_optimized`.
- **Shared strategy modules** — Centralized pricing (`pricing.rs`), locking (`locking.rs`), and
  seasonal detection (`seasonal.rs`) modules extracted from strategies.
- **Strategy performance analysis documentation** — New docs covering strategy comparison results
  and cost calculation refactoring.
- **CLI simulator reference documentation** — Comprehensive guide for the `fluxion-sim` tool.

### Changed

- **Default strategy changed from V5 to V7** — V7 provides significantly better arbitrage
  performance: 62% better on volatile days, 87% better with negative prices, 48% better on usual
  days.
- **V3 strategy optimized** — Refactored V3 implementation with improved scheduling logic and HA
  plugin integration.
- **Web dashboard enhanced** — Added interactive schedule chart and dynamic route support.

### Fixed

- Clippy warnings resolved including range contains patterns, nested if statements, string
  conversion methods, missing `must_use` attributes, and Debug implementation improvements.

## [0.2.0] - 2025-11-30

### Code Quality & Architecture Improvements

This release focuses on code quality improvements based on comprehensive code review, eliminating
all Clippy warnings and simplifying the architecture.

### Changed

- **Fixed Clippy Warnings**: Refactored functions with 8+ parameters to use Bevy `SystemParam`
  structs

  - `poll_price_channel` now uses `PriceChannelParams` for cleaner function signatures
  - `config_event_handler` now uses `ConfigEventParams` for better maintainability
  - Result: Zero Clippy warnings across entire codebase

- **Improved Type Safety**: Replaced macro-based abstractions with typed generic functions

  - Converted `read_optional!` macro to `read_optional_sensor<F>()` async function
  - Better IDE support with full type inference
  - Enhanced debuggability and compile-time safety

- **Unified Type Definitions**: Consolidated duplicate component definitions

  - Removed duplicate components from `fluxion-core`
  - All components now defined in `fluxion-types` as single source of truth
  - Used re-exports to maintain API compatibility

- **Simplified Architecture**: Removed unnecessary abstraction layers

  - Eliminated `InverterModel` enum (redundant wrapper around `InverterType`)
  - Changed `Inverter.model` → `Inverter.inverter_type` for directness
  - Cleaner, more maintainable codebase with fewer indirection layers

### Technical Details

- **Code Quality Grade**: Improved from B+ to A- based on professional Rust review
- **Clippy Warnings**: 2 → 0 (100% clean)
- **Idiomatic Rust**: Enhanced use of Bevy ECS patterns and generic functions
- **Documentation**: Added comprehensive CODE_REVIEW.md with findings and improvements

### Documentation

- Added `CODE_REVIEW.md` with detailed analysis and implemented improvements
- Updated `ARCHITECTURE.md` to version 1.2 with code quality changelog
- Enhanced README.md with code quality badges and updated version info

## [0.1.0] - 2025-10-29

### MVP Release - Production Ready

FluxION v0.1.0 represents the Minimum Viable Product (MVP) release, ready for production use with
Home Assistant integration.

### Added

#### Core Features

- **ECS Architecture**: Built on Bevy Entity Component System for clean separation of data and logic
- **Vendor-Agnostic Design**: Generic sensor abstraction layer supporting multiple inverter brands
- **Home Assistant Integration**: Primary communication through HA API with existing vendor
  integrations
- **Economic Optimization**: Multiple strategy system for intelligent charge/discharge scheduling
  - Time-aware charging (buy during cheapest hours)
  - Winter peak discharge strategy
  - Seasonal adaptation (summer vs winter optimization)
- **Spot Price Automation**: Intelligent scheduling based on electricity spot prices
- **Battery SOC Prediction**: Accurate state-of-charge forecasting for optimization decisions
- **Mode Change Debouncing**: Prevents rapid mode switching and inverter EEPROM wear

#### Internationalization

- **Multi-language Support**: English (default) and Czech translations
- **134+ Translation Keys**: Complete coverage of UI elements
- **Fluent Framework**: Mozilla Fluent for professional i18n
- **Embedded Translations**: No external files needed

#### Web Interface

- **Real-time Dashboard**: System status and metrics monitoring
- **Interactive Charts**: Power flows visualization with Chart.js
- **Schedule Visualization**: Visual timeline of planned battery operations
- **Manual Mode Control**: Override automatic scheduling when needed
- **Multi-language UI**: Support for English and Czech
- **Dark Mode**: (future enhancement planned)

#### Monitoring & Observability

- **30+ Sensor Types**: Comprehensive monitoring including:
  - Extended PV strings (PV1-4 individual powers)
  - Three-phase measurements (L1/L2/L3 voltage, current, power)
  - Battery extended metrics (SOH, BMS limits, energy totals)
  - Grid totals (import/export, today/total yield)
  - Temperature sensors (inverter, battery, board, boost)
  - EPS status (Emergency Power Supply)
  - Fault/diagnostic data
- **Battery History**: 48-hour SOC and power history tracking
- **PV Generation History**: Solar production monitoring
- **Prometheus Metrics**: Ready for integration with monitoring tools

#### Hardware Support

- **Solax X3-Hybrid G4**: Full support via Home Assistant integration
- **Modbus TCP**: Optional feature for direct inverter communication
- **Multi-inverter Topology**: Master/slave configuration support

#### Configuration

- **Flexible Configuration**: Support for TOML, JSON, and HA addon options
- **HA Addon Options**: Native Home Assistant addon configuration
- **Battery Economics**: Configurable wear cost and efficiency parameters
- **Price Thresholds**: Customizable buy/sell price limits
- **Mode Change Intervals**: Configurable debounce to prevent rapid switching

### Changed

#### Performance & Reliability

- **Channel-Based Async**: Non-blocking async operations using crossbeam channels
- **Tokio Runtime**: Efficient async I/O for HA communication
- **15-Minute Blocks**: Aligned with most spot price granularity
- **Graceful Error Handling**: Robust error recovery and logging

#### Code Quality

- **Zero Clippy Warnings**: Clean, idiomatic Rust code
- **Comprehensive Tests**: 23 test modules covering core functionality
- **Type Safety**: Strong typing throughout the codebase
- **Documentation**: Extensive inline documentation and guides

### Fixed

- **Fragmented Charging**: Fixed issue with single-block charge operations
- **Battery Prediction**: Improved SOC prediction accuracy
- **Schedule Regeneration**: Proper handling of day-ahead price arrivals
- **Mode Switch Reduction**: Eliminated unnecessary mode changes on low SOC
- **Price Interval Handling**: Correct handling of 15-minute spot price blocks

### Technical Details

#### Architecture

- **Bevy ECS**: v0.15.0-rc.2
- **Axum Web Framework**: v0.8
- **Tokio Runtime**: Async runtime for I/O operations
- **Askama Templates**: Type-safe HTML templating
- **Fluent i18n**: Mozilla Fluent for translations

#### Deployment Options

- **Home Assistant Addon**: Native integration (planned)
- **Docker**: Containerized deployment (planned)
- **Standalone Binary**: Direct execution on Linux systems

#### License

- **AGPL v3.0**: GNU Affero General Public License
- **Commercial Licensing**: Available via info@solare.cz

### Known Limitations

- **Single Inverter Brand**: Currently only Solax fully tested (architecture supports others)
- **Forecast Integration**: Solar and consumption forecasts not yet integrated
- **Initial Battery History**: HA history fetch on startup not yet implemented
- **Work Mode Mapping**: Generic work mode mapping needs enhancement

### Documentation

- [Architecture Overview](docs/architecture/ARCHITECTURE.md)
- [Configuration Guide](docs/guides/CONFIGURATION.md)
- [Deployment Guide](docs/guides/DEPLOYMENT.md)
- [Testing Guide](docs/guides/TESTING.md)
- [Internationalization](docs/guides/I18N.md)
- [Web UI Guide](docs/guides/WEB_UI_GUIDE.md)

### Contributors

- SOLARE S.R.O. - Initial development and architecture

## [0.0.1] - 2025-01-15

### Initial Development

- Project initialization
- Basic Modbus communication
- Proof of concept scheduler

______________________________________________________________________

## Version History Summary

- **v0.2.38** (2026-02-22) - Upgrader crate (OTA, PID 1, rollback), binary release CI, docs
  restructure
- **v0.2.37** (2026-02-15) - Telemetry pipeline, schedule telemetry types, fluxion-mobile-types
- **v0.2.36** (2026-02-15) - Mobile remote access via Tor, V10/V20/FPA strategies, heartbeat
  monitoring
- **v0.2.35** (2026-01-27) - Docker build fix, formatting cleanup
- **v0.2.34** (2026-01-26) - V8/V9 strategies, solar forecast, user control persistence
- **v0.2.33** (2026-01-19) - V4-V7 strategies, strategy simulator (web + CLI)
- **v0.2.0** (2025-11-30) - Code quality and architecture improvements
- **v0.1.0** (2025-10-29) - MVP Release - Production ready
- **v0.0.1** (2025-01-15) - Initial development

## Upgrade Notes

### From Development/Alpha to v0.1.0

1. **Configuration Format**: Ensure your config uses the new TOML format with all required fields
2. **Battery Parameters**: Add battery capacity, wear cost, and efficiency settings
3. **Mode Change Interval**: Set appropriate `min_mode_change_interval_secs` (recommended: 300s)
4. **Check Logs**: Review logs for deprecation warnings

## Future Roadmap

### Planned for v0.2.0

- [ ] Additional inverter brand support (Fronius, SMA, Huawei)
- [ ] Solar forecast integration (Solcast/Forecast.Solar)
- [ ] Consumption forecast integration
- [ ] Enhanced battery history with HA initial fetch
- [ ] Improved work mode detection and mapping

### Planned for v0.3.0

- [ ] Advanced forecasting with machine learning
- [ ] Multi-battery support
- [ ] Dynamic pricing strategy optimization
- [ ] Mobile-responsive Web UI enhancements

### Long-term Vision

- Grid services participation (demand response)
- Vehicle-to-grid (V2G) integration
- Community solar sharing features
- Advanced analytics and reporting

______________________________________________________________________

For commercial licensing or support inquiries: info@solare.cz

**License:** GNU Affero General Public License v3.0 (AGPL-3.0)
