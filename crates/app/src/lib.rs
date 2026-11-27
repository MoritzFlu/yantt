//! YANTT application core: shared state, command dispatch and the file watcher.

mod clipboard;
mod clock;
pub mod config_watch;
pub mod dispatch;
mod displaced;
mod journal;
mod layouts;
mod metrics;
pub mod state;
pub mod usercmd;
pub mod watch;
