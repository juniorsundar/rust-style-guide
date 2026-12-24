//! Offline contract parsing and rendering.

mod parse;
mod render;

pub use parse::{AGENT_CONTRACT_MD, ContractParseError, ParsedContract, parse_contract};
pub use render::{ContractError, ContractOptions, render_contract, strip_relative_markdown_links};
