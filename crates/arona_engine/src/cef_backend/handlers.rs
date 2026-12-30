//! CEF application, render-process V8 bridge, client, and handler wrappers.

#[path = "handlers/app.rs"]
mod app;
#[path = "handlers/lifecycle.rs"]
mod lifecycle;
#[path = "handlers/network.rs"]
mod network;
#[path = "handlers/ui_handlers.rs"]
pub(super) mod ui_handlers;

pub(super) use app::AronaCefApp;
pub(super) use network::{AronaRequestContextHandler, allow_page};
pub(super) use ui_handlers::{AronaCefClient, run_init_script};

#[cfg(test)]
mod setup_message_tests {
    use super::ui_handlers::BridgeMessage;

    #[test]
    fn setup_page_message_parses_and_presets_match() {
        let raw = r#"{"type":"setup_done","retard_mode":true,"search_engine":"Kagi","search_suggestions":false,"theme":"Shiroko","adblock":true,"cosmetic_filtering":false,"block_popups":true,"youtube_ad_blocking":true,"auto_pip":true,"spellcheck":false,"open_import":true,"app_icon":"halo_ribbon"}"#;
        let Ok(BridgeMessage::SetupDone(c)) = serde_json::from_str::<BridgeMessage>(raw) else {
            panic!("setup_done did not parse");
        };
        assert!(c.retard_mode && c.auto_pip && c.open_import && !c.cosmetic_filtering);
        assert_eq!(
            (c.search_engine.as_str(), c.theme.as_str()),
            ("Kagi", "Shiroko")
        );
        assert_eq!(c.app_icon, "halo_ribbon");

        // The setup page hardcodes preset labels; keep them in sync with the Rust presets.
        let html = include_str!("../../../arona_app/assets/setup/index.html");
        for e in arona_core::SearchEngine::presets() {
            assert!(
                html.contains(&format!("'{}'", e.label())),
                "engine {}",
                e.label()
            );
        }
        for t in arona_core::SpaceTheme::presets() {
            assert!(html.contains(&format!("'{}'", t.name)), "theme {}", t.name);
        }
        for (id, label) in arona_core::model::APP_ICON_PRESETS {
            assert!(html.contains(&format!("'{id}'")), "icon id {id}");
            assert!(html.contains(&format!("'{label}'")), "icon label {label}");
        }
    }
}

#[cfg(test)]
mod skip_adblock_url_tests {
    #[test]
    fn skips_extension_and_inline_urls_only() {
        for u in [
            "chrome-extension://abc/bg.js",
            "arona-ext://x/y",
            "data:text/plain,hi",
            "blob:https://a.b/1",
        ] {
            assert!(super::network::skip_adblock_url(u), "{u}");
        }
        for u in ["https://ads.example/a.js", "http://x.y/", ""] {
            assert!(!super::network::skip_adblock_url(u), "{u}");
        }
    }
}

#[cfg(test)]
mod redirect_handler_tests {
    use super::network::{ByteRange, parse_byte_range, parse_data_uri};

    #[test]
    fn parses_base64_and_binary_data_uris() {
        let js =
            parse_data_uri("data:application/javascript;base64,KCgpID0+IHt9KSgpOw==").unwrap();
        assert_eq!(js.mime_type, "application/javascript");
        assert_eq!(js.charset, None);
        assert_eq!(js.body, b"(() => {})();");

        // Binary payload with 0x00 and 0xFF (like MP4/MP3 frames)
        let bin = parse_data_uri("data:video/mp4;base64,AAAA//8=").unwrap();
        assert_eq!(bin.mime_type, "video/mp4");
        assert_eq!(bin.body, vec![0x00, 0x00, 0x00, 0xff, 0xff]);

        let mp3 = parse_data_uri("data:audio/mpeg;base64,//uQ").unwrap();
        assert_eq!(mp3.mime_type, "audio/mpeg");
        assert_eq!(mp3.body, vec![0xff, 0xfb, 0x90]);

        let empty = parse_data_uri("data:text/css;base64,").unwrap();
        assert_eq!(empty.mime_type, "text/css");
        assert!(empty.body.is_empty());
    }

    #[test]
    fn parses_plain_and_percent_encoded_data_uris() {
        let xml = parse_data_uri(
            "data:application/xml;charset=utf-8,%3C?xml%20version=%221.0%22?%3E%3CVAST/%3E",
        )
        .unwrap();
        assert_eq!(xml.mime_type, "application/xml");
        assert_eq!(xml.charset.as_deref(), Some("utf-8"));
        assert_eq!(xml.body, b"<?xml version=\"1.0\"?><VAST/>");

        let default_mime = parse_data_uri("data:,a+b%20c").unwrap();
        assert_eq!(default_mime.mime_type, "text/plain");
        assert_eq!(default_mime.body, b"a+b c");

        assert!(parse_data_uri("https://example.com").is_none());
        assert!(parse_data_uri("data:text/plain;base64,not!valid").is_none());
    }

    #[test]
    fn parses_http_byte_ranges() {
        assert_eq!(parse_byte_range("", 100), ByteRange::Full);
        assert_eq!(
            parse_byte_range("bytes=0-", 100),
            ByteRange::Partial {
                start: 0,
                end_inclusive: 99,
            }
        );
        assert_eq!(
            parse_byte_range("bytes=10-19", 100),
            ByteRange::Partial {
                start: 10,
                end_inclusive: 19,
            }
        );
        assert_eq!(
            parse_byte_range("bytes=50-500", 100),
            ByteRange::Partial {
                start: 50,
                end_inclusive: 99,
            }
        );
        assert_eq!(
            parse_byte_range("bytes=-12", 100),
            ByteRange::Partial {
                start: 88,
                end_inclusive: 99,
            }
        );
        assert_eq!(
            parse_byte_range("bytes=100-", 100),
            ByteRange::Unsatisfiable
        );
        assert_eq!(parse_byte_range("bytes=0-", 0), ByteRange::Full);
        assert_eq!(parse_byte_range("bytes=0-1, 2-3", 100), ByteRange::Full);
    }
}
