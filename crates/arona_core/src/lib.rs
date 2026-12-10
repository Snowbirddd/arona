//! Pure-Rust core domain crate for `arc-gpui`.

pub mod adblock;
pub mod boosts;
#[cfg(not(target_os = "android"))]
pub mod browser_import;
pub mod commands;
#[cfg(windows)]
pub mod default_browser;
pub mod extensions;
pub mod filter_lists;
pub mod live_folders;
pub mod model;
pub mod password_vault;
pub mod search_suggest;
pub mod shortcuts;
pub mod site_controls;
pub mod store;
pub mod sync;
pub mod url_util;
#[cfg(windows)]
pub(crate) mod winhttp;
pub mod zen_import;

pub use adblock::{AdblockEngine, RequestKind};
pub use commands::{BrowserAction, CommandItem, CommandKind, query_command_bar};
pub use live_folders::{LiveFeedItem, fetch_live_feed, parse_feed_payload};
pub use model::*;
