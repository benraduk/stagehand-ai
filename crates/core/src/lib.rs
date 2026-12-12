//! Stagehand core: pure Rust, no platform code. The app shell and the MCP server both build on it.

pub mod audio;
pub mod autocut;
pub mod beats;
pub mod groups;
pub mod aicut;
pub mod llm;
pub mod master_project;
pub mod master_sync;
pub mod mcp;
pub mod probe;
pub mod sections;
pub mod project;
pub mod store;
pub mod sync;
pub mod timebase;
pub mod transcript;
pub mod transitions;
