#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod app;
pub mod assistant;
pub mod colab;
pub mod config;
pub mod security;
pub mod ui;
pub mod watchdog;
pub mod workflows;
