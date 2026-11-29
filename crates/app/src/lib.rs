//! YANTT application core: shared state, command dispatch and the file watcher.

pub mod assets;
mod cite_cmds;
mod clipboard;
mod clock;
pub mod config_watch;
pub mod context;
pub mod dispatch;
mod displaced;
pub mod git;
pub mod index_cmds;
pub mod indexer;
mod journal;
mod layouts;
mod metrics;
mod origin;
mod post_lock;
mod reveal;
pub mod socket;
pub mod state;
pub mod terminal;
mod todo_cmds;
pub mod usercmd;
pub mod watch;
