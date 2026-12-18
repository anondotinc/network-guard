//! Darwin bridge. Provider pins and operations match the bundled Swift
//! reference. Only signature, plist and service identity reads touch Apple APIs.
pub mod adapters;
pub mod lock;
mod proton;
mod trust;
