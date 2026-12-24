//! NUBI, a little cloud that uses your Windows PC for you.
pub mod actions;
pub mod agent;
pub mod apps;
pub mod brain;
pub mod config;
pub mod router;
pub mod safety;
pub mod screen;
pub mod strings;
pub mod ui;
pub mod update;
pub mod voice;
#[cfg(windows)]
pub mod win;

#[cfg(windows)]
pub use win::log;
#[cfg(not(windows))]
pub fn log(_: &str) {}
