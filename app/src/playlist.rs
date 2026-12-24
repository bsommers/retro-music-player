//! The play queue: an ordered list with a cursor.

/// Generic over the item so the logic is testable without a library.
#[derive(Debug, Clone)]
pub struct Playlist<T> {
    items: Vec<T>,
    current: Option<usize>,
}

impl<T> Default for Playlist<T> {
    fn default() -> Self {
        Playlist { items: Vec::new(), current: None }
    }
}

impl<T> Playlist<T> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace the queue and put the cursor on `start` (clamped). An empty
    /// list clears the cursor.
    pub fn set(&mut self, items: Vec<T>, start: usize) {
        self.current = if items.is_empty() { None } else { Some(start.min(items.len() - 1)) };
        self.items = items;
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.current = None;
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn index(&self) -> Option<usize> {
        self.current
    }

    pub fn current(&self) -> Option<&T> {
        self.current.and_then(|i| self.items.get(i))
    }

    pub fn has_next(&self) -> bool {
        self.current.is_some_and(|i| i + 1 < self.items.len())
    }

    pub fn has_prev(&self) -> bool {
        self.current.is_some_and(|i| i > 0)
    }

    /// Move to the next item. At the end the cursor stays put and `None`
    /// is returned (the queue does not wrap).
    pub fn advance(&mut self) -> Option<&T> {
        if !self.has_next() {
            return None;
        }
        self.current = self.current.map(|i| i + 1);
        self.current()
    }

    /// Move to the previous item, or `None` at the start.
    pub fn back(&mut self) -> Option<&T> {
        if !self.has_prev() {
            return None;
        }
        self.current = self.current.map(|i| i - 1);
        self.current()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walks_forward_and_back_without_wrapping() {
        let mut list = Playlist::new();
        assert!(list.current().is_none());
        assert!(list.advance().is_none());
        list.set(vec!["a", "b", "c"], 1);
        assert_eq!(list.current(), Some(&"b"));
        assert_eq!(list.advance(), Some(&"c"));
        assert_eq!(list.advance(), None);
        assert_eq!(list.current(), Some(&"c"));
        assert_eq!(list.back(), Some(&"b"));
        assert_eq!(list.back(), Some(&"a"));
        assert_eq!(list.back(), None);
        assert_eq!(list.index(), Some(0));
    }

    #[test]
    fn start_is_clamped_and_empty_clears() {
        let mut list = Playlist::new();
        list.set(vec![1, 2], 99);
        assert_eq!(list.current(), Some(&2));
        list.set(Vec::new(), 0);
        assert!(list.current().is_none());
        assert!(list.is_empty());
    }
}
