//! Recovery codes: 16 characters of Crockford's base32 (80 random bits),
//! shown as four groups of four (`7k2m-q9xd-4hfa-03pt`).
//!
//! Only a hash is stored. A code carries enough entropy that a fast hash
//! is safe; the member ID is hashed with it, so two members' hashes never
//! match.

use uuid::Uuid;

/// How many codes a member gets at a time.
pub const COUNT: usize = 10;

/// Crockford's base32: no `i`, `l`, `o` or `u`, so a code read aloud or
/// off paper is hard to mistype.
const ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";

/// Characters in a code, separators aside.
const LEN: usize = 16;
/// Characters between two separators, as a code is shown.
const GROUP: usize = 4;
/// Characters in a code as it is shown, separators included.
const SHOWN_LEN: usize = 19;

/// A fresh code, normalized: what [`hash`] takes.
pub fn generate() -> String {
    let mut bytes = [0_u8; LEN];
    rand::fill(&mut bytes);
    bytes
        .into_iter()
        .map(|byte| char::from(ALPHABET[usize::from(byte & 31)]))
        .collect()
}

/// The `normalized` code as the member is shown it: groups of four,
/// separated by `-`.
pub fn display(normalized: &str) -> String {
    let mut shown = String::with_capacity(SHOWN_LEN);
    for (i, c) in normalized.chars().enumerate() {
        if i > 0 && i.is_multiple_of(GROUP) {
            shown.push('-');
        }
        shown.push(c);
    }
    shown
}

/// `code` as it was generated, however it was typed: in either case, with
/// or without separators and spaces, with `i`/`l` for `1` and `o` for `0`.
/// `None` when it can't be a code.
pub fn normalize(code: &str) -> Option<String> {
    let mut normalized = String::with_capacity(LEN);
    for c in code.chars() {
        let c = match c.to_ascii_lowercase() {
            '-' | ' ' => continue,
            'i' | 'l' => '1',
            'o' => '0',
            c if c.is_ascii() && ALPHABET.contains(&(c as u8)) => c,
            _ => return None,
        };
        if normalized.len() == LEN {
            return None;
        }
        normalized.push(c);
    }
    (normalized.len() == LEN).then_some(normalized)
}

/// The hash `member`'s code is stored under; `normalized` is what
/// [`normalize`] returned.
pub fn hash(member: Uuid, normalized: &str) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new_derive_key("Airi auth.recovery_code v1");
    hasher.update(member.as_bytes());
    hasher.update(normalized.as_bytes());
    *hasher.finalize().as_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_shown_as_four_groups_of_four_that_normalize_back() {
        let code = generate();
        let shown = display(&code);
        assert_eq!(shown.split('-').map(str::len).collect::<Vec<_>>(), [4; 4]);
        assert_eq!(normalize(&shown).as_ref(), Some(&code));
        assert_eq!(normalize(&code).as_ref(), Some(&code));
        assert_ne!(code, generate());
    }

    #[test]
    fn a_code_is_recognized_however_it_is_typed() {
        let expected = Some("7k2mq9xd4hfa03p1".to_owned());
        for typed in [
            "7k2m-q9xd-4hfa-03p1",
            "7K2M-Q9XD-4HFA-03P1",
            "7k2m q9xd 4hfa 03p1",
            "7k2mq9xd4hfa03p1",
            "7k2m-q9xd-4hfa-O3pl",
            "7k2m-q9xd-4hfa-03pI",
        ] {
            assert_eq!(normalize(typed), expected, "{typed:?}");
        }
        for wrong in [
            "",
            "7k2m-q9xd-4hfa-03p",
            "7k2m-q9xd-4hfa-03p1-0",
            "7k2m-q9xd-4hfa-03pu",
            "7k2m_q9xd-4hfa-03p1",
            "７k2m-q9xd-4hfa-03p1",
        ] {
            assert_eq!(normalize(wrong), None, "{wrong:?}");
        }
    }

    #[test]
    fn a_hash_belongs_to_its_member() {
        let code = normalize(&generate()).unwrap();
        let (ann, bob) = (Uuid::now_v7(), Uuid::now_v7());
        assert_eq!(hash(ann, &code), hash(ann, &code));
        assert_ne!(hash(ann, &code), hash(bob, &code));
    }
}
