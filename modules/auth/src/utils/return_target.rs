//! Where a browser goes once it has signed in: a page of the web frontend,
//! and nothing else. A target taken from a query string must never send a
//! signed-in browser to another site.

use base::config::WebOrigin;
use url::Url;

/// The longest target accepted, in bytes.
pub const MAX_LEN: usize = 2048;

/// `target` as a path on `origin` (with its query and fragment), if it
/// names a page there: a path (`/apps?tab=1`), or a URL of that origin.
/// `None` for anything a browser would resolve to another origin.
pub fn normalize(origin: &WebOrigin, target: &str) -> Option<String> {
    if target.len() > MAX_LEN {
        return None;
    }
    let base = Url::parse(origin.as_str()).ok()?;
    // Resolved as a browser would: `//host`, `/\host` and `scheme:` all
    // leave the origin here.
    let url = base.join(target).ok()?;
    if url.origin() != base.origin() {
        return None;
    }
    let mut path = url.path().to_owned();
    // `/.//host` stays on the origin but its path is `//host`, which a
    // browser given only the path would read as another host.
    if path.starts_with("//") {
        return None;
    }
    if let Some(query) = url.query() {
        path.push('?');
        path.push_str(query);
    }
    if let Some(fragment) = url.fragment() {
        path.push('#');
        path.push_str(fragment);
    }
    Some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn normalized(target: &str) -> Option<String> {
        let origin = WebOrigin::try_from("https://id.example.com".to_owned()).unwrap();
        normalize(&origin, target)
    }

    #[test]
    fn a_page_of_the_web_frontend_is_kept_as_its_path() {
        for (target, path) in [
            ("/", "/"),
            ("/apps?tab=1#top", "/apps?tab=1#top"),
            ("apps", "/apps"),
            (
                "https://id.example.com/authorize?client_id=a",
                "/authorize?client_id=a",
            ),
            ("/a/../b", "/b"),
            // A URL inside the query is data, not a destination.
            (
                "/authorize?redirect_uri=https://rp.example/cb",
                "/authorize?redirect_uri=https://rp.example/cb",
            ),
        ] {
            assert_eq!(normalized(target).as_deref(), Some(path), "{target}");
        }
    }

    #[test]
    fn anything_that_leaves_the_origin_is_rejected() {
        let too_long = format!("/{}", "a".repeat(MAX_LEN));
        for target in [
            "https://evil.example/",
            "http://id.example.com/",
            "https://id.example.com:8443/",
            "https://id.example.com.evil.example/",
            "//evil.example/",
            "/\\evil.example/",
            "\\\\evil.example/",
            " //evil.example/",
            "/.//evil.example/",
            "/x/..//evil.example/",
            "javascript:alert(1)",
            "data:text/html,x",
            too_long.as_str(),
        ] {
            assert_eq!(normalized(target), None, "{target}");
        }
    }
}
