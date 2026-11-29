pub mod capture;
pub mod lan;
pub mod service;
pub mod stream;
pub mod web;

/// Package version and the UTC build time, frozen in the executable.
pub const VERSION: &str = env!("UBCAST_BUILD_VERSION");
