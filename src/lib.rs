//! Turns a codebase into one page of linked signatures: pick a starting point
//! and follow what each item uses. Static analysis only.

pub mod config;
pub mod entries;
pub mod graph;
pub mod json;
pub mod lang;
pub mod model;
pub mod render;
pub mod resolve;
pub mod scan;
