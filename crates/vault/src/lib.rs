//! Notes folder access: open, save, first-run setup.

pub mod assets;
pub mod doc;
pub mod error;
pub mod firstrun;
pub mod fs;
pub mod settle;
pub mod vault;

pub use doc::DiskState;
pub use error::VaultError;
pub use vault::{DocSnapshot, Opened, SaveOutcome, SaveRequest, Vault, WriteOutcome};
