//! Host operations shared by Adversary's command line and other clients.

pub mod capabilities;
pub use adversary_host::{catalog, project};
pub mod execute;
pub mod request;
pub mod runner;
pub mod scaffold;
