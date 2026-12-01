//! The locales notices are rendered in, and how one is chosen.
//!
//! Locales are BCP 47 tags; templates exist for those in [`Locale::ALL`].
//! A recipient's tag that has no templates falls back by its language
//! subtag, then to the site default, then to [`Locale::FALLBACK`].

/// A locale templates exist for.
///
/// Adding one: a variant, its tag in [`tag`](Self::tag), an entry in
/// [`ALL`](Self::ALL), then templates for every kind (each
/// `email_templates!` match fails to compile until it lists the new
/// variant).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Locale {
    En,
    Ja,
}

impl Locale {
    /// Every locale templates exist for.
    pub const ALL: &'static [Locale] = &[Locale::En, Locale::Ja];

    /// Used when neither the recipient's nor the site's locale has
    /// templates.
    pub const FALLBACK: Locale = Locale::En;

    /// The BCP 47 tag.
    pub const fn tag(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Ja => "ja",
        }
    }

    /// The locale for `tag`: an exact match (ASCII case-insensitive), else
    /// its language subtag (the part before the first `-`, e.g. `ja-JP` →
    /// `ja`); `None` if neither has templates.
    pub fn find(tag: &str) -> Option<Locale> {
        let exact = |tag: &str| {
            Self::ALL
                .iter()
                .copied()
                .find(|locale| locale.tag().eq_ignore_ascii_case(tag))
        };
        exact(tag).or_else(|| {
            let (language, _) = tag.split_once('-')?;
            exact(language)
        })
    }

    /// `recipient`'s locale, else `site_default`'s, else
    /// [`FALLBACK`](Self::FALLBACK).
    pub fn select(recipient: Option<&str>, site_default: &str) -> Locale {
        recipient
            .and_then(Self::find)
            .or_else(|| Self::find(site_default))
            .unwrap_or(Self::FALLBACK)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_region_falls_back_to_its_language() {
        assert_eq!(Locale::select(Some("ja-JP"), "en"), Locale::Ja);
    }

    #[test]
    fn tags_match_without_case() {
        assert_eq!(Locale::select(Some("JA"), "en"), Locale::Ja);
    }

    #[test]
    fn a_tag_without_templates_uses_the_site_default() {
        assert_eq!(Locale::select(Some("fr"), "ja"), Locale::Ja);
        assert_eq!(Locale::select(None, "ja-JP"), Locale::Ja);
    }

    #[test]
    fn without_templates_for_either_english_is_used() {
        assert_eq!(Locale::select(Some("fr"), "de-AT"), Locale::En);
    }
}
