//! The root half: the privilege split and the root reader. The write
//! executor is not built yet; live writes stay disabled. Spec section 9, DH-16.
pub mod parse;
pub mod reader;
pub mod split;
pub mod system;

pub use reader::{RootHost, RootProbe, RootReader};
pub use split::{PrivilegeSplit, ReaderClient, Split, SplitError};
pub use system::RootSystem;
