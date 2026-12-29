//! Pure-Rust core domain crate for `arc-gpui`.

pub mod adblock;
pub mod appearance;
pub mod boosts;
pub mod browser_import;
pub mod commands;
#[cfg(windows)]
pub mod default_browser;
#[cfg(not(windows))]
pub mod default_browser {
    pub const APP_NAME: &str = "Arona";
    pub fn is_default_browser() -> bool {
        false
    }
    pub fn ensure_registered(_exe: &str) -> Result<(), String> {
        Ok(())
    }
}
pub mod extensions;
pub mod favorites;
pub mod filter_lists;
pub mod live_folders;
pub mod model;
pub mod mullvad;
pub mod password_vault;
pub mod search_suggest;
pub mod shortcuts;
pub mod site_controls;
pub mod site_search;
pub mod store;
pub mod sync;
pub mod updater;
pub mod url_util;
pub mod userscript;
pub(crate) mod winhttp;
pub mod zen_import;

pub use adblock::{AdblockEngine, AdblockLogAction, AdblockLogEntry, RequestKind};
pub use commands::{BrowserAction, CommandItem, CommandKind, query_command_bar};
pub use live_folders::{LiveFeedItem, fetch_live_feed, parse_feed_payload};
pub use model::*;
pub use winhttp::{PlatformHttpFn, PlatformHttpResponse, register_platform_http};
