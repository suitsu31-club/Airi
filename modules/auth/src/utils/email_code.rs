//! Email codes: six decimal digits, mailed with a link that holds a bearer
//! token ([`token::MAGIC_LINK_PREFIX`](crate::utils::token::MAGIC_LINK_PREFIX)).
//!
//! Only a hash of a code is stored, salted with the ID of the issue that
//! drew it, so the same digits drawn twice hash apart. Six digits are
//! guessable offline from their hash; what keeps them safe is that one
//! issue takes a few wrong tries and lives minutes, and that every wrong
//! try counts against the identifier in the sign-in flow.

use base::config::WebOrigin;
use uuid::Uuid;

/// Digits in a code.
const LEN: usize = 6;

/// A fresh code: six decimal digits, each drawn uniformly.
pub fn generate() -> String {
    let mut code = String::with_capacity(LEN);
    while code.len() < LEN {
        let mut byte = [0_u8; 1];
        rand::fill(&mut byte);
        // 250 is the largest multiple of 10 a byte holds: rejecting the
        // rest keeps every digit equally likely.
        if let Some(digit) = byte[0]
            .checked_rem(10)
            .filter(|_| byte[0] < 250)
            .and_then(|digit| char::from_digit(u32::from(digit), 10))
        {
            code.push(digit);
        }
    }
    code
}

/// `typed` as it was generated, ignoring spaces and dashes; `None` when it
/// can't be a code.
pub fn normalize(typed: &str) -> Option<String> {
    let mut code = String::with_capacity(LEN);
    for c in typed.chars() {
        match c {
            ' ' | '-' => {}
            '0'..='9' if code.len() < LEN => code.push(c),
            _ => return None,
        }
    }
    (code.len() == LEN).then_some(code)
}

/// The hash a code of the issue `issue` is stored under; `normalized` is
/// what [`normalize`] returned.
pub fn hash(issue: Uuid, normalized: &str) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new_derive_key("Airi auth.email_code v1");
    hasher.update(issue.as_bytes());
    hasher.update(normalized.as_bytes());
    *hasher.finalize().as_bytes()
}

/// Whether `typed` is the code stored as `stored` for `issue`, in constant
/// time.
pub fn matches(issue: Uuid, typed: &str, stored: &[u8; 32]) -> bool {
    normalize(typed).is_some_and(|code| {
        blake3::Hash::from_bytes(hash(issue, &code)) == blake3::Hash::from_bytes(*stored)
    })
}

/// The page of the web frontend that signs in with the link `token`.
pub fn sign_in_link(origin: &WebOrigin, token: &str) -> String {
    format!("{}/sign-in/link/{token}", origin.as_str())
}

/// The page of the web frontend that verifies a contact address with the
/// link `token`.
pub fn verify_link(origin: &WebOrigin, token: &str) -> String {
    format!("{}/contact-addresses/verify/{token}", origin.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_six_digits_that_normalize_back() {
        let code = generate();
        assert_eq!(code.len(), LEN);
        assert!(code.bytes().all(|b| b.is_ascii_digit()), "{code}");
        assert_eq!(normalize(&code).as_ref(), Some(&code));
    }

    #[test]
    fn a_code_is_recognized_with_spaces_and_dashes_only() {
        for typed in ["012345", "012 345", "012-345", " 0 1 2 3 4 5 "] {
            assert_eq!(normalize(typed).as_deref(), Some("012345"), "{typed:?}");
        }
        for wrong in ["", "01234", "0123456", "01234a", "０12345", "012_345"] {
            assert_eq!(normalize(wrong), None, "{wrong:?}");
        }
    }

    #[test]
    fn a_hash_belongs_to_its_issue() {
        let (one, two) = (Uuid::now_v7(), Uuid::now_v7());
        let stored = hash(one, "012345");
        assert!(matches(one, "012 345", &stored));
        assert!(!matches(one, "012346", &stored));
        assert!(!matches(two, "012345", &stored));
        assert!(!matches(one, "nope", &stored));
    }

    #[test]
    fn links_are_pages_of_the_web_origin() {
        let origin = WebOrigin::try_from("https://id.example.com".to_owned()).unwrap();
        assert_eq!(
            sign_in_link(&origin, "mln_abc"),
            "https://id.example.com/sign-in/link/mln_abc"
        );
        assert_eq!(
            verify_link(&origin, "mln_abc"),
            "https://id.example.com/contact-addresses/verify/mln_abc"
        );
    }
}
