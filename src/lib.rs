#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod cli;
pub mod cli_banner;
pub(crate) mod cli_format;
pub mod cli_output;
pub mod cli_style;
pub mod config;
pub mod db;
pub mod error;
pub mod mcp;
pub mod service;
pub mod sources;
pub mod stats;
