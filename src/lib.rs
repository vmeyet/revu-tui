//! Merge request review in your terminal, on GitLab and GitHub: the library behind the `revu` binary.
mod act;
mod agent;
mod ai;
mod auth;
mod blocking;
mod cache;
mod changelog;
pub mod cli;
pub mod commands;
mod config;
pub mod ctx;
mod desktop;
mod diff;
#[cfg(test)]
mod docs;
mod forge;
mod http;
mod keymap;
pub mod log;
mod mrref;
mod notify;
mod open;
mod people;
mod program;
mod query;
mod reactions;
mod ready;
mod render;
mod review;
mod sanitize;
mod share;
#[cfg(test)]
mod sources;
mod syntax;
mod tui;
mod update;
mod usage;
mod version;
