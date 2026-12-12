//! cld-core: collector, storage, JSON API and CLI of Cadence (`docs/spec/contract.md`).

pub mod paths;

pub mod activity;
pub mod aggregate;
pub mod api;
pub mod cli;
pub mod config;
pub mod daemon;
pub mod db;
pub mod model;
pub mod notify;
pub mod pipeline;
pub mod platform;
pub mod report;
pub mod sources;
pub mod transcripts;
pub mod update;
pub mod util;
