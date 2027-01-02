use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Difficulty {
    Easy,
    Medium,
    Hard,
}

impl Difficulty {
    pub fn clues(self) -> usize {
        match self {
            Self::Easy => 42,
            Self::Medium => 34,
            Self::Hard => 26,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Easy => "Easy",
            Self::Medium => "Medium",
            Self::Hard => "Hard",
        }
    }

    pub const ALL: [Self; 3] = [Self::Easy, Self::Medium, Self::Hard];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SudokuKey {
    Digit(u8),
    Erase,
    ToggleNotes,
    Up,
    Down,
    Left,
    Right,
    #[default]
    None,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SudokuCell {
    pub value: u8,
    pub fixed: bool,
    pub notes: u16,
}

impl SudokuCell {
    pub fn has_note(&self, digit: u8) -> bool {
        (1..=9).contains(&digit) && (self.notes & (1u16 << digit)) != 0
    }

    pub fn toggle_note(&mut self, digit: u8) {
        if (1..=9).contains(&digit) {
            self.notes ^= 1u16 << digit;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SudokuState {
    pub grid: Vec<SudokuCell>,
    pub solution: Vec<u8>,
    pub difficulty: Difficulty,
    pub selected: Option<usize>,
    pub notes_mode: bool,
    pub seconds: u32,
    pub paused: bool,
    pub won: bool,
    pub hints_used: u32,
    #[serde(default)]
    pub daily_date: Option<u64>,
    #[serde(skip)]
    pub resumed: bool,
}

impl Default for SudokuState {
    fn default() -> Self {
        Self::daily(crate::ics::Date::new(1970, 1, 1))
    }
}

impl SudokuState {
    /// The date is local to the user; the same date always opens the same puzzle.
    pub fn daily(date: crate::ics::Date) -> Self {
        let seed = u64::from(date.year) * 10_000 + u64::from(date.month) * 100 + u64::from(date.day);
        Self { daily_date: Some(seed), ..Self::new(Difficulty::Medium, seed) }
    }

    pub fn has_progress(&self) -> bool {
        self.seconds > 0 || self.hints_used > 0 || self.grid.iter().any(|c| c.notes != 0 || (!c.fixed && c.value != 0))
    }

    /// Never replace an unfinished game, including a saved game from an earlier day.
    pub fn prepare_daily(&mut self, date: crate::ics::Date) {
        let seed = u64::from(date.year) * 10_000 + u64::from(date.month) * 100 + u64::from(date.day);
        if (self.won || (self.daily_date.is_some() && !self.resumed && !self.has_progress()))
            && self.daily_date != Some(seed)
        {
            *self = Self::daily(date);
        }
    }

    pub fn new(difficulty: Difficulty, seed: u64) -> Self {
        let (puzzle, solution) = generate_puzzle(difficulty, seed);
        let grid = puzzle.iter().map(|&v| SudokuCell { value: v, fixed: v != 0, notes: 0 }).collect();
        Self {
            grid,
            solution: solution.to_vec(),
            difficulty,
            selected: None,
            notes_mode: false,
            seconds: 0,
            paused: false,
            won: false,
            hints_used: 0,
            daily_date: None,
            resumed: false,
        }
    }

    pub fn is_valid(&self) -> bool {
        self.grid.len() == 81 && self.solution.len() == 81
    }

    pub fn select(&mut self, idx: usize) {
        if idx < self.grid.len() {
            self.selected = Some(idx);
        }
    }

    pub fn move_selection(&mut self, d_row: isize, d_col: isize) {
        let cur = self.selected.unwrap_or(0);
        let r = ((cur / 9) as isize + d_row).clamp(0, 8) as usize;
        let c = ((cur % 9) as isize + d_col).clamp(0, 8) as usize;
        self.selected = Some(r * 9 + c);
    }

    pub fn toggle_notes(&mut self) {
        self.notes_mode = !self.notes_mode;
    }

    pub fn toggle_pause(&mut self) {
        if !self.won {
            self.paused = !self.paused;
        }
    }

    pub fn tick(&mut self) {
        if !self.paused && !self.won {
            self.seconds = self.seconds.saturating_add(1);
        }
    }

    pub fn has_conflict(&self, idx: usize) -> bool {
        if idx >= self.grid.len() {
            return false;
        }
        let val = self.grid[idx].value;
        if val == 0 {
            return false;
        }
        let r = idx / 9;
        let c = idx % 9;
        for col in 0..9 {
            let other = r * 9 + col;
            if other != idx && self.grid[other].value == val {
                return true;
            }
        }
        for row in 0..9 {
            let other = row * 9 + c;
            if other != idx && self.grid[other].value == val {
                return true;
            }
        }
        let br = (r / 3) * 3;
        let bc = (c / 3) * 3;
        for dr in 0..3 {
            for dc in 0..3 {
                let other = (br + dr) * 9 + (bc + dc);
                if other != idx && self.grid[other].value == val {
                    return true;
                }
            }
        }
        false
    }

    pub fn is_complete(&self) -> bool {
        if !self.is_valid() {
            return false;
        }
        for i in 0..81 {
            if self.grid[i].value == 0 || self.has_conflict(i) {
                return false;
            }
        }
        true
    }

    pub fn input_digit(&mut self, digit: u8) -> bool {
        if self.paused || self.won || !(1..=9).contains(&digit) {
            return false;
        }
        let Some(idx) = self.selected else {
            return false;
        };
        if idx >= self.grid.len() || self.grid[idx].fixed {
            return false;
        }
        if self.notes_mode {
            self.grid[idx].value = 0;
            self.grid[idx].toggle_note(digit);
            return true;
        }
        let next = if self.grid[idx].value == digit { 0 } else { digit };
        self.grid[idx].value = next;
        self.grid[idx].notes = 0;
        if next != 0 {
            self.clear_peer_notes(idx, next);
        }
        self.won = self.is_complete();
        true
    }

    pub fn erase(&mut self) -> bool {
        if self.paused || self.won {
            return false;
        }
        let Some(idx) = self.selected else {
            return false;
        };
        if idx >= self.grid.len() || self.grid[idx].fixed {
            return false;
        }
        if self.grid[idx].value == 0 && self.grid[idx].notes == 0 {
            return false;
        }
        self.grid[idx].value = 0;
        self.grid[idx].notes = 0;
        true
    }

    pub fn hint(&mut self) -> bool {
        if self.paused || self.won || !self.is_valid() {
            return false;
        }
        let target = self
            .selected
            .filter(|&i| !self.grid[i].fixed && self.grid[i].value != self.solution[i])
            .or_else(|| (0..81).find(|&i| !self.grid[i].fixed && self.grid[i].value != self.solution[i]));
        let Some(idx) = target else {
            return false;
        };
        let sol = self.solution[idx];
        self.grid[idx].value = sol;
        self.grid[idx].fixed = true;
        self.grid[idx].notes = 0;
        self.selected = Some(idx);
        self.hints_used = self.hints_used.saturating_add(1);
        self.clear_peer_notes(idx, sol);
        self.won = self.is_complete();
        true
    }

    pub fn handle_key(&mut self, key: SudokuKey) -> bool {
        match key {
            SudokuKey::Digit(d) => self.input_digit(d),
            SudokuKey::Erase => self.erase(),
            SudokuKey::ToggleNotes => {
                self.toggle_notes();
                true
            }
            SudokuKey::Up => {
                self.move_selection(-1, 0);
                true
            }
            SudokuKey::Down => {
                self.move_selection(1, 0);
                true
            }
            SudokuKey::Left => {
                self.move_selection(0, -1);
                true
            }
            SudokuKey::Right => {
                self.move_selection(0, 1);
                true
            }
            SudokuKey::None => false,
        }
    }

    pub fn format_time(&self) -> String {
        format!("{:02}:{:02}", self.seconds / 60, self.seconds % 60)
    }

    pub fn remaining_clues(&self) -> usize {
        self.grid.iter().filter(|c| c.value != 0).count()
    }

    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }

    pub fn from_json(raw: &str) -> Option<Self> {
        let parsed: Self = serde_json::from_str(raw).ok()?;
        if parsed.is_valid() {
            Some(parsed)
        } else {
            None
        }
    }

    fn clear_peer_notes(&mut self, idx: usize, digit: u8) {
        let bit = !(1u16 << digit);
        let r = idx / 9;
        let c = idx % 9;
        for col in 0..9 {
            self.grid[r * 9 + col].notes &= bit;
        }
        for row in 0..9 {
            self.grid[row * 9 + c].notes &= bit;
        }
        let br = (r / 3) * 3;
        let bc = (c / 3) * 3;
        for dr in 0..3 {
            for dc in 0..3 {
                self.grid[(br + dr) * 9 + (bc + dc)].notes &= bit;
            }
        }
    }
}

pub fn parse_char_key(ch: char) -> SudokuKey {
    match ch {
        '1'..='9' => SudokuKey::Digit((ch as u8) - b'0'),
        'p' | 'P' | 'з' | 'З' => SudokuKey::ToggleNotes,
        _ => SudokuKey::None,
    }
}

#[derive(Debug, Clone, Copy)]
struct SplitMix64(u64);

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn shuffle<T>(&mut self, slice: &mut [T]) {
        for i in (1..slice.len()).rev() {
            let j = (self.next_u64() as usize) % (i + 1);
            slice.swap(i, j);
        }
    }
}

#[derive(Clone, Copy)]
struct SolverMasks {
    rows: [u16; 9],
    cols: [u16; 9],
    boxes: [u16; 9],
}

impl SolverMasks {
    fn from_board(board: &[u8; 81]) -> Option<Self> {
        let mut m = Self { rows: [0; 9], cols: [0; 9], boxes: [0; 9] };
        for (idx, &val) in board.iter().enumerate() {
            if val == 0 {
                continue;
            }
            if val > 9 {
                return None;
            }
            let bit = 1u16 << val;
            let (r, c, b) = cell_rcb(idx);
            if ((m.rows[r] | m.cols[c] | m.boxes[b]) & bit) != 0 {
                return None;
            }
            m.place(r, c, b, bit);
        }
        Some(m)
    }

    fn candidates(&self, r: usize, c: usize, b: usize) -> u16 {
        0x03FE & !(self.rows[r] | self.cols[c] | self.boxes[b])
    }

    fn place(&mut self, r: usize, c: usize, b: usize, bit: u16) {
        self.rows[r] |= bit;
        self.cols[c] |= bit;
        self.boxes[b] |= bit;
    }

    fn remove(&mut self, r: usize, c: usize, b: usize, bit: u16) {
        self.rows[r] &= !bit;
        self.cols[c] &= !bit;
        self.boxes[b] &= !bit;
    }
}

fn cell_rcb(idx: usize) -> (usize, usize, usize) {
    let r = idx / 9;
    let c = idx % 9;
    let b = (r / 3) * 3 + (c / 3);
    (r, c, b)
}

fn best_empty_cell(board: &[u8; 81], masks: &SolverMasks) -> Option<(usize, u16)> {
    let mut best: Option<(usize, u16, u32)> = None;
    for (idx, &val) in board.iter().enumerate() {
        if val != 0 {
            continue;
        }
        let (r, c, b) = cell_rcb(idx);
        let cand = masks.candidates(r, c, b);
        let count = cand.count_ones();
        if count == 0 {
            return Some((idx, 0));
        }
        match best {
            None => best = Some((idx, cand, count)),
            Some((_, _, best_count)) if count < best_count => best = Some((idx, cand, count)),
            _ => {}
        }
        if count == 1 {
            break;
        }
    }
    best.map(|(idx, cand, _)| (idx, cand))
}

fn fill_board(board: &mut [u8; 81], masks: &mut SolverMasks, rng: &mut SplitMix64) -> bool {
    let Some((idx, cand)) = best_empty_cell(board, masks) else {
        return true;
    };
    if cand == 0 {
        return false;
    }
    let mut digits = [1u8, 2, 3, 4, 5, 6, 7, 8, 9];
    rng.shuffle(&mut digits);
    let (r, c, b) = cell_rcb(idx);
    for d in digits {
        let bit = 1u16 << d;
        if (cand & bit) == 0 {
            continue;
        }
        board[idx] = d;
        masks.place(r, c, b, bit);
        if fill_board(board, masks, rng) {
            return true;
        }
        masks.remove(r, c, b, bit);
        board[idx] = 0;
    }
    false
}

pub fn count_solutions(board: &[u8; 81], limit: usize) -> usize {
    if limit == 0 {
        return 0;
    }
    let Some(mut masks) = SolverMasks::from_board(board) else {
        return 0;
    };
    let mut working = *board;
    let mut found = 0usize;
    count_dfs(&mut working, &mut masks, limit, &mut found);
    found
}

fn count_dfs(board: &mut [u8; 81], masks: &mut SolverMasks, limit: usize, found: &mut usize) {
    if *found >= limit {
        return;
    }
    let Some((idx, cand)) = best_empty_cell(board, masks) else {
        *found += 1;
        return;
    };
    if cand == 0 {
        return;
    }
    let (r, c, b) = cell_rcb(idx);
    let mut bits = cand;
    while bits != 0 && *found < limit {
        let lsb = bits & bits.wrapping_neg();
        let d = lsb.trailing_zeros() as u8;
        board[idx] = d;
        masks.place(r, c, b, lsb);
        count_dfs(board, masks, limit, found);
        masks.remove(r, c, b, lsb);
        board[idx] = 0;
        bits &= bits - 1;
    }
}

pub fn generate_puzzle(difficulty: Difficulty, seed: u64) -> ([u8; 81], [u8; 81]) {
    let mut rng = SplitMix64(seed ^ 0x517C_C1B7_2722_0A95);
    let mut solution = [0u8; 81];
    let mut masks = SolverMasks { rows: [0; 9], cols: [0; 9], boxes: [0; 9] };
    fill_board(&mut solution, &mut masks, &mut rng);

    let mut puzzle = solution;
    let mut indices: Vec<usize> = (0..81).collect();
    rng.shuffle(&mut indices);

    let target_clues = difficulty.clues();
    let mut clues = 81usize;
    for idx in indices {
        if clues <= target_clues {
            break;
        }
        let saved = puzzle[idx];
        puzzle[idx] = 0;
        if count_solutions(&puzzle, 2) == 1 {
            clues -= 1;
        } else {
            puzzle[idx] = saved;
        }
    }
    (puzzle, solution)
}

impl fmt::Display for Difficulty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_unique_solution_per_difficulty() {
        for (i, diff) in Difficulty::ALL.iter().enumerate() {
            let seed = 100 + i as u64;
            let (puzzle, solution) = generate_puzzle(*diff, seed);
            assert_eq!(count_solutions(&puzzle, 2), 1, "not unique for {diff}");
            let clues = puzzle.iter().filter(|&&v| v != 0).count();
            assert!(clues >= diff.clues() && clues <= diff.clues() + 6, "unexpected clues {clues} for {diff}");
            for idx in 0..81 {
                assert!((1..=9).contains(&solution[idx]));
                if puzzle[idx] != 0 {
                    assert_eq!(puzzle[idx], solution[idx]);
                }
            }
        }
    }

    #[test]
    fn deterministic_for_same_seed() {
        let a = generate_puzzle(Difficulty::Medium, 42);
        let b = generate_puzzle(Difficulty::Medium, 42);
        let c = generate_puzzle(Difficulty::Medium, 43);
        assert_eq!(a, b);
        assert_ne!(a.0, c.0);
    }

    #[test]
    fn conflicts_and_completion() {
        let mut s = SudokuState::new(Difficulty::Easy, 7);
        for i in 0..81 {
            s.grid[i].value = s.solution[i];
            s.grid[i].fixed = true;
        }
        assert!(s.is_complete());
        for i in 0..81 {
            assert!(!s.has_conflict(i));
        }

        s.grid[0].fixed = false;
        let conflict_val = s.grid[1].value;
        s.grid[0].value = conflict_val;
        assert!(s.has_conflict(0));
        assert!(s.has_conflict(1));
        assert!(!s.is_complete());
    }

    #[test]
    fn notes_toggle_and_auto_clear_in_peers() {
        let mut s = SudokuState::new(Difficulty::Easy, 9);
        let empty = (0..81).find(|&i| !s.grid[i].fixed).expect("empty cell");
        let sol = s.solution[empty];
        let peer_in_row =
            (0..9).map(|c| (empty / 9) * 9 + c).find(|&i| i != empty && !s.grid[i].fixed).expect("peer cell");

        s.select(peer_in_row);
        s.toggle_notes();
        assert!(s.notes_mode);
        assert!(s.input_digit(sol));
        assert!(s.grid[peer_in_row].has_note(sol));
        assert_eq!(s.grid[peer_in_row].value, 0);

        s.toggle_notes();
        assert!(!s.notes_mode);
        s.select(empty);
        assert!(s.input_digit(sol));
        assert!(!s.grid[peer_in_row].has_note(sol));
    }

    #[test]
    fn input_toggle_same_digit_clears_and_fixed_is_locked() {
        let mut s = SudokuState::new(Difficulty::Easy, 3);
        let fixed = (0..81).find(|&i| s.grid[i].fixed).expect("fixed cell");
        let orig = s.grid[fixed].value;
        s.select(fixed);
        assert!(!s.input_digit(if orig == 9 { 1 } else { orig + 1 }));
        assert_eq!(s.grid[fixed].value, orig);
        assert!(!s.erase());

        let empty = (0..81).find(|&i| !s.grid[i].fixed).expect("empty cell");
        s.select(empty);
        assert!(s.input_digit(5));
        assert_eq!(s.grid[empty].value, 5);
        assert!(s.input_digit(5));
        assert_eq!(s.grid[empty].value, 0);
    }

    #[test]
    fn hint_fills_selected_or_first_incorrect_and_wins_last_cell() {
        let mut s = SudokuState::new(Difficulty::Easy, 5);
        let empties: Vec<usize> = (0..81).filter(|&i| !s.grid[i].fixed).collect();
        let last = empties[0];
        for &i in &empties[1..] {
            s.grid[i].value = s.solution[i];
        }
        s.select(last);
        assert!(s.hint());
        assert_eq!(s.grid[last].value, s.solution[last]);
        assert!(s.grid[last].fixed);
        assert_eq!(s.hints_used, 1);
        assert!(s.won);
    }

    #[test]
    fn keyboard_and_timer_pause() {
        let mut s = SudokuState::new(Difficulty::Medium, 11);
        s.tick();
        assert_eq!(s.seconds, 1);
        assert_eq!(s.format_time(), "00:01");

        s.toggle_pause();
        s.tick();
        assert_eq!(s.seconds, 1);
        assert!(!s.handle_key(SudokuKey::Digit(4)));

        s.toggle_pause();
        s.select(0);
        assert!(s.handle_key(SudokuKey::Right));
        assert_eq!(s.selected, Some(1));
        assert!(s.handle_key(SudokuKey::Down));
        assert_eq!(s.selected, Some(10));
        assert!(s.handle_key(SudokuKey::Left));
        assert_eq!(s.selected, Some(9));
        assert!(s.handle_key(SudokuKey::Up));
        assert_eq!(s.selected, Some(0));

        assert!(s.handle_key(parse_char_key('з')));
        assert!(s.notes_mode);
        assert!(s.handle_key(parse_char_key('P')));
        assert!(!s.notes_mode);
    }

    #[test]
    fn json_roundtrip_and_invalid_rejected() {
        let mut s = SudokuState::new(Difficulty::Hard, 21);
        s.seconds = 75;
        s.hints_used = 2;
        s.select(14);
        let raw = s.to_json().expect("serialize");
        let back = SudokuState::from_json(&raw).expect("deserialize");
        assert_eq!(back, s);
        assert_eq!(SudokuState::from_json("{}"), None);
        assert_eq!(SudokuState::from_json("{\"grid\":[],\"solution\":[]}"), None);
    }
}

#[cfg(test)]
mod daily_tests {
    use super::*;
    use crate::ics::Date;

    #[test]
    fn daily_is_repeatable_valid_and_changes_with_the_date() {
        let date = Date::new(2026, 12, 31);
        let puzzle = SudokuState::daily(date);
        assert_eq!(puzzle, SudokuState::daily(date));
        assert_ne!(puzzle.grid, SudokuState::daily(Date::new(2027, 1, 1)).grid);
        assert_eq!(puzzle.grid.iter().filter(|c| c.fixed).count(), Difficulty::Medium.clues());
        assert!((0..81).all(|i| !puzzle.has_conflict(i)));
        let mut solved = puzzle.clone();
        for (cell, value) in solved.grid.iter_mut().zip(&solved.solution) {
            cell.value = *value;
        }
        assert!(solved.is_complete());
        let mut grid = [0; 81];
        for (v, cell) in grid.iter_mut().zip(&puzzle.grid) {
            *v = cell.value;
        }
        assert_eq!(count_solutions(&grid, 2), 1);
    }

    #[test]
    fn preview_keeps_unfinished_saves_and_only_rolls_over_unplayed_daily_games() {
        let today = Date::new(2026, 12, 31);
        let tomorrow = Date::new(2027, 1, 1);
        let mut saved = SudokuState::new(Difficulty::Hard, 72);
        let before = saved.clone();
        saved.prepare_daily(today);
        assert_eq!(saved, before, "even an untouched legacy save is retained");
        let mut daily = SudokuState::daily(today);
        daily.prepare_daily(tomorrow);
        assert_eq!(daily, SudokuState::daily(tomorrow));
        let mut resumed = SudokuState::daily(today);
        resumed.resumed = true;
        let saved = resumed.clone();
        resumed.prepare_daily(tomorrow);
        assert_eq!(resumed, saved, "an untouched saved daily game is retained too");
        daily.seconds = 4;
        let before = daily.clone();
        daily.prepare_daily(today);
        assert_eq!(daily, before);
        let restored = SudokuState::from_json(&daily.to_json().unwrap()).unwrap();
        assert_eq!(restored, before);
    }
}
