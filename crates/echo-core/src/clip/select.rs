//! Which rows are chosen: one with the arrows or a click, several with Ctrl and Shift.

/// Positions among the shown rows are resolved by the caller; ids survive a changed list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    /// The row the keys act on.
    pub current: Option<u64>,
    /// Where a Shift range starts.
    anchor: Option<u64>,
    picked: Vec<u64>,
}

impl Selection {
    pub fn only(&mut self, id: u64) {
        *self = Self { current: Some(id), anchor: Some(id), picked: vec![id] };
    }

    pub fn toggle(&mut self, id: u64) {
        if self.picked.contains(&id) && self.picked.len() > 1 {
            self.picked.retain(|p| *p != id);
            self.current = self.picked.last().copied();
        } else if !self.picked.contains(&id) {
            self.picked.push(id);
            self.current = Some(id);
        }
        self.anchor = Some(id);
    }

    /// From the anchor to `id` in the order of `shown`.
    pub fn extend(&mut self, id: u64, shown: &[u64]) {
        let at = |id: u64| shown.iter().position(|s| *s == id);
        let (Some(from), Some(to)) = (self.anchor.and_then(at), at(id)) else { return self.only(id) };
        self.picked = shown[from.min(to)..=from.max(to)].to_vec();
        self.current = Some(id);
    }

    pub fn has(&self, id: u64) -> bool {
        self.picked.contains(&id)
    }

    pub fn len(&self) -> usize {
        self.picked.len()
    }

    pub fn is_empty(&self) -> bool {
        self.picked.is_empty()
    }

    /// The chosen ids in the order they are shown.
    pub fn ids(&self, shown: &[u64]) -> Vec<u64> {
        shown.iter().copied().filter(|id| self.has(*id)).collect()
    }

    /// After the list or the search changed: forget what is gone; the first row stands in, or the
    /// row that took the place of the current one.
    pub fn retain(&mut self, shown: &[u64], place: usize) {
        self.picked.retain(|p| shown.contains(p));
        if self.current.is_none_or(|c| !shown.contains(&c)) {
            self.current = self.picked.last().copied();
        }
        if self.current.is_none() {
            match shown.get(place.min(shown.len().saturating_sub(1))) {
                Some(id) => self.only(*id),
                None => *self = Self::default(),
            }
        }
    }
}
