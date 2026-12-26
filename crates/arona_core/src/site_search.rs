//! Direct site searches from the Command Bar: type a site's name, press Tab, then search there.

/// One searchable site; `url` holds `{q}` where the encoded query goes.
#[derive(Debug, PartialEq, Eq)]
pub struct SiteSearch {
    pub name: &'static str,
    pub host: &'static str,
    /// Extra short names besides `name` and `host`.
    pub aliases: &'static [&'static str],
    url: &'static str,
}

const fn site(
    name: &'static str,
    host: &'static str,
    aliases: &'static [&'static str],
    url: &'static str,
) -> SiteSearch {
    SiteSearch { name, host, aliases, url }
}

/// Earlier entries win when a short prefix fits several sites.
pub const SITES: &[SiteSearch] = &[
    site("YouTube", "youtube.com", &["yt"], "https://www.youtube.com/results?search_query={q}"),
    site("GitHub", "github.com", &["gh"], "https://github.com/search?q={q}"),
    site("Reddit", "reddit.com", &[], "https://www.reddit.com/search/?q={q}"),
    site("Wikipedia", "wikipedia.org", &["wiki"], "https://en.wikipedia.org/w/index.php?search={q}"),
    site("X", "x.com", &["twitter"], "https://x.com/search?q={q}"),
    site("pixiv", "pixiv.net", &[], "https://www.pixiv.net/tags/{q}"),
    site("Twitch", "twitch.tv", &[], "https://www.twitch.tv/search?term={q}"),
    site("Amazon", "amazon.com", &[], "https://www.amazon.com/s?k={q}"),
    site("Steam", "store.steampowered.com", &[], "https://store.steampowered.com/search/?term={q}"),
    site("Spotify", "open.spotify.com", &[], "https://open.spotify.com/search/{q}"),
    site("Stack Overflow", "stackoverflow.com", &["so"], "https://stackoverflow.com/search?q={q}"),
    site("Google Maps", "maps.google.com", &["maps"], "https://www.google.com/maps/search/{q}"),
    site("IMDb", "imdb.com", &[], "https://www.imdb.com/find/?q={q}"),
    site("eBay", "ebay.com", &[], "https://www.ebay.com/sch/i.html?_nkw={q}"),
    site("MDN", "developer.mozilla.org", &[], "https://developer.mozilla.org/en-US/search?q={q}"),
    site("crates.io", "crates.io", &["crates"], "https://crates.io/search?q={q}"),
    site("npm", "npmjs.com", &[], "https://www.npmjs.com/search?q={q}"),
];

impl SiteSearch {
    pub fn search_url(&self, query: &str) -> String {
        // `%20` rather than `+`: some templates put the query in the path, where `+` is literal.
        let q = crate::url_util::percent_encode_query(query.trim()).replace('+', "%20");
        self.url.replace("{q}", &q)
    }

    pub fn home_url(&self) -> String {
        format!("https://{}", self.host)
    }
}

/// Site meant by `input`: an exact name, alias or address, else a prefix of at least 2 letters.
pub fn match_site(input: &str) -> Option<&'static SiteSearch> {
    let q = input.trim().to_lowercase();
    let q = q.strip_prefix("https://").unwrap_or(&q);
    let q = q.strip_prefix("www.").unwrap_or(q).trim_end_matches('/');
    if q.is_empty() {
        return None;
    }
    let exact = |s: &&SiteSearch| s.name.to_lowercase() == q || s.host == q || s.aliases.contains(&q);
    SITES.iter().find(exact).or_else(|| {
        (q.len() >= 2)
            .then(|| SITES.iter().find(|s| s.name.to_lowercase().starts_with(q) || s.host.starts_with(q)))
            .flatten()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_sites_and_builds_search_urls() {
        for (input, name) in [
            ("youtube", "YouTube"),
            ("yt", "YouTube"),
            ("You", "YouTube"),
            ("https://www.github.com/", "GitHub"),
            ("x", "X"),
            ("wiki", "Wikipedia"),
        ] {
            assert_eq!(match_site(input).map(|s| s.name), Some(name), "{input}");
        }
        for none in ["", "  ", "y", "youtube cats", "example.com"] {
            assert_eq!(match_site(none), None, "{none:?}");
        }
        let url = |s: &str, q: &str| match_site(s).unwrap().search_url(q);
        assert_eq!(url("yt", " a+b & c "), "https://www.youtube.com/results?search_query=a%2Bb%20%26%20c");
        assert_eq!(url("pixiv", "a/b"), "https://www.pixiv.net/tags/a%2Fb");
        for s in SITES {
            assert!(url::Url::parse(&s.search_url("ä ?")).is_ok() && s.url.contains("{q}"), "{}", s.name);
        }
    }
}
