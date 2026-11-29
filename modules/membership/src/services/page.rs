//! Keyset pagination shared by the list operations: newest first, by ID.

use uuid::Uuid;

/// The page size when the request leaves it at `0`.
pub const DEFAULT_PAGE_SIZE: u32 = 50;
/// The largest page a request gets; larger sizes are capped.
pub const MAX_PAGE_SIZE: u32 = 200;

/// Which page to list: up to `size` items (`0` → [`DEFAULT_PAGE_SIZE`],
/// capped at [`MAX_PAGE_SIZE`]) after the item with ID `after` (from the
/// first item when `None`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PageRequest {
    pub size: u32,
    /// The last ID of the previous page: its [`Page::next`].
    pub after: Option<Uuid>,
}

impl PageRequest {
    /// The number of items the page holds at most.
    pub fn page_size(&self) -> u32 {
        match self.size {
            0 => DEFAULT_PAGE_SIZE,
            size => size.min(MAX_PAGE_SIZE),
        }
    }

    /// The `LIMIT` to query with: one more than [`page_size`](Self::page_size),
    /// so [`Page::from_rows`] can tell whether another page follows.
    pub fn limit(&self) -> i64 {
        i64::from(self.page_size()).saturating_add(1)
    }
}

/// One page of a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page<T> {
    pub items: Vec<T>,
    /// The `after` of the next page; `None` on the last page.
    pub next: Option<Uuid>,
}

impl<T> Page<T> {
    /// The page from `rows`, queried with [`PageRequest::limit`]: the extra
    /// row, if any, is dropped and makes `next` the ID of the last item kept.
    pub fn from_rows(request: &PageRequest, mut rows: Vec<T>, id: impl Fn(&T) -> Uuid) -> Self {
        let size = usize::try_from(request.page_size()).unwrap_or(usize::MAX);
        let next = if rows.len() > size {
            rows.truncate(size);
            rows.last().map(id)
        } else {
            None
        };
        Self { items: rows, next }
    }

    /// The same page with every item converted by `f`.
    pub fn map<U>(self, f: impl FnMut(T) -> U) -> Page<U> {
        Page {
            items: self.items.into_iter().map(f).collect(),
            next: self.next,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_default_and_cap() {
        let request = |size| PageRequest { size, after: None };
        assert_eq!(request(0).page_size(), 50);
        assert_eq!(request(10).page_size(), 10);
        assert_eq!(request(1000).page_size(), 200);
        assert_eq!(request(10).limit(), 11);
    }

    #[test]
    fn next_is_set_only_when_a_row_is_left_over() {
        let request = PageRequest {
            size: 2,
            after: None,
        };
        let ids: Vec<Uuid> = (1..=3).map(Uuid::from_u128).collect();
        let full = Page::from_rows(&request, ids.clone(), |id| *id);
        assert_eq!(full.items, ids[..2]);
        assert_eq!(full.next, Some(ids[1]));
        let last = Page::from_rows(&request, ids[..2].to_vec(), |id| *id);
        assert_eq!(last.next, None);
    }
}
