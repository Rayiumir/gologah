// gologah core library: hardware detection, static and live bottleneck
// analysis, game requirement evaluation, Steam store lookups, native GPU
// telemetry and the HTML report. The Rune desktop app lives in `crates/gui`,
// the terminal interface in `crates/cli`.

pub mod analyze;
pub mod benchmark;
pub mod datalint;
pub mod db;
pub mod games;
pub mod hw;
pub mod i18n;
pub mod monitor;
pub mod net;
pub mod report;
pub mod steam;
pub mod storage;
pub mod telemetry;
pub mod ui;
pub mod update;
