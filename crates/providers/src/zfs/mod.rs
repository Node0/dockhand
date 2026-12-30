//! OpenZFS: line-format and JSON adapters for zpool and zfs output.
//!
//! Pure parsers: text in, typed values out. Nothing here runs a command or
//! opens a file. The line adapter is primary, because neither LTS release has
//! JSON output (E-20). The JSON adapter covers 2.3 and later and yields the
//! same types.
mod dataset;
mod error;
mod facts;
mod json;
mod pool;
mod status;
mod version;
mod words;

pub use dataset::{DatasetColumn, DatasetList};
pub use error::{ToolReport, ZfsError, ZfsOutput};
pub use facts::{GetColumns, PoolColumn, PoolFacts};
pub use status::PoolStatus;
pub use version::ZfsVersions;
