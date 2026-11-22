//! Snake on a wrapping grid. The whole game state is a fixed-size `Copy` value, so the
//! speculative engine can copy, compare, and hash it like the rest of `WorldState`.

use crate::sim::rng::mix64;
use serde::{Deserialize, Serialize};

pub const GRID: u8 = 12;
pub const MAX_LEN: usize = 48;
/// The snake moves one cell every this many ticks (192 ms at 32 ms ticks).
pub const MOVE_TICKS: u8 = 6;
const START_LEN: u8 = 3;

/// Headings in clockwise order: north is +z, east is +x.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Heading {
    North,
    East,
    South,
    West,
}

impl Heading {
    fn from_index(index: u8) -> Heading {
        return match index % 4 {
            0 => Heading::North,
            1 => Heading::East,
            2 => Heading::South,
            _ => Heading::West,
        };
    }

    fn index(self) -> u8 {
        return self as u8;
    }

    pub fn right(self) -> Heading {
        return Heading::from_index(self.index() + 1);
    }

    pub fn left(self) -> Heading {
        return Heading::from_index(self.index() + 3);
    }

    /// Unit step on the grid as (dx, dz).
    pub fn step(self) -> (i8, i8) {
        return match self {
            Heading::North => (0, 1),
            Heading::East => (1, 0),
            Heading::South => (0, -1),
            Heading::West => (-1, 0),
        };
    }
}

/// A grid cell. Both coordinates are below `GRID`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Cell {
    pub x: u8,
    pub z: u8,
}

impl Cell {
    pub fn moved(
        self,
        heading: Heading,
    ) -> Cell {
        let (dx, dz) = heading.step();
        return Cell {
            x: (self.x as i8 + dx).rem_euclid(GRID as i8) as u8,
            z: (self.z as i8 + dz).rem_euclid(GRID as i8) as u8,
        };
    }

    fn from_index(index: u64) -> Cell {
        let index = (index % (GRID as u64 * GRID as u64)) as u8;
        return Cell {
            x: index % GRID,
            z: index / GRID,
        };
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SnakeState {
    /// `body[0]` is the head. Only the first `len` cells are in use.
    #[serde(with = "body_serde")]
    body: [Cell; MAX_LEN],
    len: u8,
    heading: Heading,
    /// The heading for the next move. A turn key sets it, the move applies it.
    next_heading: Heading,
    food: Cell,
    rng: u64,
    /// Ticks since the last move, below `MOVE_TICKS`.
    phase: u8,
    pub score: u16,
    pub crashes: u16,
}

impl SnakeState {
    pub fn new(seed: u64) -> Self {
        let mut state = SnakeState {
            body: [Cell { x: 0, z: 0 }; MAX_LEN],
            len: 0,
            heading: Heading::North,
            next_heading: Heading::North,
            food: Cell { x: 0, z: 0 },
            rng: seed,
            phase: 0,
            score: 0,
            crashes: 0,
        };
        state.restart();
        return state;
    }

    fn restart(&mut self) {
        let mid = GRID / 2;
        self.len = START_LEN;
        for i in 0..START_LEN {
            self.body[i as usize] = Cell { x: mid, z: mid - i };
        }
        self.heading = Heading::North;
        self.next_heading = Heading::North;
        self.place_food();
    }

    pub fn body(&self) -> &[Cell] {
        return &self.body[..self.len as usize];
    }

    pub fn heading(&self) -> Heading {
        return self.heading;
    }

    pub fn next_heading(&self) -> Heading {
        return self.next_heading;
    }

    pub fn food(&self) -> Cell {
        return self.food;
    }

    /// Fraction of the way from the last move to the next one, in [0, 1).
    pub fn move_progress(&self) -> f32 {
        return self.phase as f32 / MOVE_TICKS as f32;
    }

    /// Ticks until the next move, at least 1.
    pub fn ticks_to_move(&self) -> u8 {
        return MOVE_TICKS - self.phase;
    }

    /// Turns relative to the current heading. A second press of the same turn before the
    /// move changes nothing.
    pub fn turn(
        self,
        right: bool,
    ) -> SnakeState {
        let mut next = self;
        next.next_heading = if right {
            self.heading.right()
        } else {
            self.heading.left()
        };
        return next;
    }

    pub fn tick(self) -> SnakeState {
        let mut next = self;
        next.phase += 1;
        if next.phase >= MOVE_TICKS {
            next.phase = 0;
            next.advance();
        }
        return next;
    }

    fn advance(&mut self) {
        self.heading = self.next_heading;
        let head = self.body[0].moved(self.heading);
        let len = self.len as usize;
        let eats = head == self.food;
        // The tail cell frees up on this move unless the snake grows.
        let blocking = if eats { len } else { len - 1 };
        if self.body[..blocking].contains(&head) {
            self.crashes = self.crashes.saturating_add(1);
            self.restart();
            return;
        }
        let new_len = if eats { (len + 1).min(MAX_LEN) } else { len };
        for i in (1..new_len).rev() {
            self.body[i] = self.body[i - 1];
        }
        self.body[0] = head;
        self.len = new_len as u8;
        if eats {
            self.score = self.score.saturating_add(1);
            self.place_food();
        }
    }

    fn place_food(&mut self) {
        // Bounded search: the grid has 144 cells and the snake at most 48.
        for _ in 0..(GRID as usize * GRID as usize) {
            self.rng = mix64(self.rng);
            let cell = Cell::from_index(self.rng);
            if !self.body().contains(&cell) {
                self.food = cell;
                return;
            }
        }
        self.food = Cell { x: 0, z: 0 };
    }
}

// serde has no array impl past 32 elements, so the body travels as a list.
mod body_serde {
    use super::{Cell, MAX_LEN};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(
        body: &[Cell; MAX_LEN],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        return serializer.collect_seq(body.iter());
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D
    ) -> Result<[Cell; MAX_LEN], D::Error> {
        let list = Vec::<Cell>::deserialize(deserializer)?;
        return <[Cell; MAX_LEN]>::try_from(list)
            .map_err(|_| serde::de::Error::custom("snake body must have 48 cells"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moves(
        mut state: SnakeState,
        count: usize,
    ) -> SnakeState {
        for _ in 0..count * MOVE_TICKS as usize {
            state = state.tick();
        }
        return state;
    }

    #[test]
    fn moves_one_cell_every_move_interval_and_wraps() {
        let start = SnakeState::new(1);
        let head = start.body()[0];
        let after = moves(start, 1);
        assert_eq!(
            after.body()[0],
            Cell {
                x: head.x,
                z: head.z + 1
            }
        );
        let wrapped = moves(start, GRID as usize);
        assert_eq!(wrapped.body()[0].z, head.z);
    }

    #[test]
    fn same_turn_twice_is_a_no_op_and_turns_apply_at_the_move() {
        let start = SnakeState::new(1);
        let once = start.turn(true);
        assert_eq!(once.turn(true), once);
        assert_eq!(once.heading(), Heading::North);
        assert_eq!(moves(once, 1).heading(), Heading::East);
    }

    #[test]
    fn eating_grows_and_moves_the_food() {
        let mut state = SnakeState::new(1);
        let head = state.body()[0];
        state.food = Cell {
            x: head.x,
            z: head.z + 1,
        };
        let after = moves(state, 1);
        assert_eq!(after.body().len(), START_LEN as usize + 1);
        assert_eq!(after.score, 1);
        assert!(!after.body().contains(&after.food()));
    }

    #[test]
    fn running_into_itself_restarts() {
        let mut state = SnakeState::new(1);
        // A long snake folded so a right turn twice hits the body.
        for (i, cell) in state.body.iter_mut().take(6).enumerate() {
            *cell = Cell {
                x: 6,
                z: 6 - i as u8,
            };
        }
        state.len = 6;
        state = moves(state.turn(true), 1);
        state = moves(state.turn(true), 1);
        state = moves(state.turn(true), 1);
        assert_eq!(state.crashes, 1);
        assert_eq!(state.body().len(), START_LEN as usize);
    }

    #[test]
    fn same_seed_same_game() {
        let a = moves(SnakeState::new(9).turn(false), 40);
        let b = moves(SnakeState::new(9).turn(false), 40);
        assert_eq!(a, b);
    }
}
