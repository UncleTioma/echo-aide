//! A tentative hub order. The original stays intact until the caller accepts a drop.
use super::{place, Card};
use crate::bar_apps::{drop_slot, move_item};

#[derive(Clone, Debug)]
pub struct Reorder {
    original: Vec<Card>,
    from: usize,
    to: usize,
    gap: Option<usize>,
}
impl Reorder {
    pub fn new(cards: &[Card], id: &str) -> Option<Self> {
        let from = cards.iter().position(|c| c.id == id)?;
        Some(Self { original: cards.to_vec(), from, to: from, gap: None })
    }
    pub fn preview(&self) -> Vec<Card> {
        let mut cards = self.original.clone();
        move_item(&mut cards, self.from, self.to);
        cards
    }
    pub fn changed(&self) -> bool {
        self.from != self.to
    }

    /// Adapts grid rectangles to the pinned-app insertion slots, retaining their hysteresis.
    /// Pointer coordinates are relative to the grid in content DIPs, before scrolling.
    pub fn aim(&mut self, columns: usize, cell: f32, point: (f32, f32)) {
        let (x, y) = point;
        if !x.is_finite() || !y.is_finite() || !cell.is_finite() || cell <= 0.0 {
            return;
        }
        let placements = place(&self.original, columns);
        let Some((i, p)) = placements.iter().enumerate().min_by(|(_, a), (_, b)| {
            let distance = |p: &super::Placement| {
                let left = p.column as f32 * (cell + 10.0);
                let top = p.row as f32 * 162.0;
                let width = p.width as f32 * (cell + 10.0) - 10.0;
                let dx = (left - x).max(x - left - width).max(0.0);
                let dy = (top - y).max(y - top - 152.0).max(0.0);
                dx * dx + dy * dy
            };
            distance(a).total_cmp(&distance(b))
        }) else {
            return;
        };
        let stride = cell + 10.0;
        let last = placements.iter().map(|p| p.row).max().unwrap_or(0) as f32 * 162.0 + 152.0;
        let along = if y < 0.0 {
            -1.0
        } else if y > last {
            placements.len() as f32 * stride + 1.0
        } else {
            let left = p.column as f32 * stride;
            let width = p.width as f32 * stride - 10.0;
            i as f32 * stride + ((x - left) / width).clamp(0.0, 1.0) * cell
        };
        let slots: Vec<_> = (0..placements.len()).map(|i| (i as f32 * stride, i as f32 * stride + cell)).collect();
        let next = drop_slot(&slots, Some(self.from), along, self.gap);
        self.to = next.map_or(self.from, |(_, to)| to);
        self.gap = next.map(|(gap, _)| gap);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hub::{defaults, Size};
    #[test]
    fn preview_is_tentative_reversible_and_preserves_card_sizes() {
        let mut cards = defaults();
        cards[1].size = Size::Wide;
        cards[2].size = Size::Large;
        let mut order = Reorder::new(&cards, "today").unwrap();
        order.aim(3, 300.0, (900.0, 10000.0));
        assert!(order.changed());
        assert_eq!(order.preview().last(), cards.first());
        assert_eq!(order.preview()[0], cards[1]);
        assert_eq!(cards[0].id, "today");
        order.aim(3, 300.0, (0.0, -1.0));
        assert!(!order.changed());
        assert_eq!(order.preview(), cards);
    }
    #[test]
    fn rows_columns_gaps_and_hysteresis_use_pinned_insertion_rules() {
        for columns in [1, 2, 3] {
            let cards = defaults();
            let mut order = Reorder::new(&cards, "today").unwrap();
            let col = if columns == 1 { 0.0 } else { 310.0 };
            let row = if columns == 1 { 162.0 } else { 0.0 };
            order.aim(columns, 300.0, (col + 220.0, row + 70.0));
            assert_eq!(order.preview()[1].id, "today");
            let preview = order.preview();
            for _ in 0..10 {
                order.aim(columns, 300.0, (col + 220.0, row + 70.0));
            }
            assert_eq!(order.preview(), preview);
            order.aim(columns, 300.0, (f32::NAN, 0.0));
            assert_eq!(order.preview(), preview);
        }
        assert!(Reorder::new(&[], "today").is_none());
        let cards = &defaults()[..1];
        let mut order = Reorder::new(cards, "today").unwrap();
        order.aim(1, 300.0, (100.0, 10000.0));
        assert!(!order.changed());
    }
}
