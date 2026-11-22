//! Remote play: a host renders speculative frames over a transport such as SSH, and a
//! client next to the terminal draws the matching one when the key is pressed.

pub mod bench;
pub mod client;
pub mod coverage;
pub mod delay;
pub mod flow;
pub mod host;
pub mod proto;
pub mod store;
pub mod timeline;
pub mod tree;
