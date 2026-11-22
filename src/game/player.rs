//! A scripted player for the bench: it plays the snake game like a person, with reaction
//! times, late presses, double taps, and the odd wrong key.

use crate::game::snake::{Cell, GRID, SnakeState};
use crate::sim::rng::SplitMix;
use crate::sim::state::{Action, WorldState};
use crate::sim::trace::{MAX_TRACE_EVENTS, TraceEvent};
use std::time::Duration;

/// The game seed of the snake scene. The app and the player must use the same one.
pub const GAME_SEED: u64 = 7;

pub fn snake_start_state() -> WorldState {
    return WorldState {
        snake: Some(SnakeState::new(GAME_SEED)),
        ..WorldState::default()
    };
}

struct Pending {
    at_s: f64,
    action: Action,
}

/// Plays `length` of snake and returns the key presses with their times.
pub fn snake_player_trace(
    seed: u64,
    length: Duration,
    tick: Duration,
) -> Vec<TraceEvent> {
    let mut rng = SplitMix::new(seed);
    let mut state = snake_start_state();
    let mut pending: Vec<Pending> = Vec::new();
    let mut events = Vec::new();
    let tick_s = tick.as_secs_f64();
    let ticks = (length.as_secs_f64() / tick_s) as u64;
    for k in 1..=ticks {
        let tick_at = k as f64 * tick_s;
        pending.sort_by(|a, b| a.at_s.total_cmp(&b.at_s));
        while pending.first().is_some_and(|p| p.at_s < tick_at) {
            let press = pending.remove(0);
            state = state.apply(press.action);
            if events.len() < MAX_TRACE_EVENTS {
                events.push(TraceEvent {
                    offset: Duration::from_secs_f64(press.at_s),
                    action: press.action,
                });
            }
        }
        state = state.tick();
        let Some(snake) = state.snake else {
            break;
        };
        if snake.ticks_to_move() == crate::game::snake::MOVE_TICKS && pending.len() < 8 {
            plan_presses(&mut rng, &snake, tick_at, tick_s, &mut pending);
        }
    }
    return events;
}

// Called just after a move: decides the next move from what is on screen now. Most presses
// land before the next move. One in ten is late and lands one move later, as a mistake.
fn plan_presses(
    rng: &mut SplitMix,
    snake: &SnakeState,
    now_s: f64,
    tick_s: f64,
    pending: &mut Vec<Pending>,
) {
    let roll = rng.unit();
    let reaction = if roll < 0.7 {
        rng.range(0.06, 0.15)
    } else if roll < 0.9 {
        rng.range(0.15, 0.185)
    } else {
        rng.range(0.20, 0.26)
    };
    if rng.unit() < 0.03 {
        let action = if rng.unit() < 0.5 {
            Action::TurnLeft
        } else {
            Action::TurnRight
        };
        let at_s = now_s + rng.range(0.0, 8.0 * tick_s);
        pending.push(Pending { at_s, action });
    }
    let eager = rng.unit() < 0.5;
    let Some(action) = choose_turn(snake, eager) else {
        return;
    };
    let press_at = now_s + reaction;
    pending.push(Pending {
        at_s: press_at,
        action,
    });
    if rng.unit() < 0.05 {
        pending.push(Pending {
            at_s: press_at + rng.range(0.06, 0.12),
            action,
        });
    }
}

/// Picks straight, left, or right: a safe cell first, then the shortest way to the food.
/// An `eager` player takes a turn over straight on a tie, as on a staircase path.
fn choose_turn(
    snake: &SnakeState,
    eager: bool,
) -> Option<Action> {
    let heading = snake.heading();
    let options = [
        (None, heading),
        (Some(Action::TurnLeft), heading.left()),
        (Some(Action::TurnRight), heading.right()),
    ];
    let body = snake.body();
    let blocked = |cell: Cell| body[..body.len() - 1].contains(&cell);
    let mut best: Option<(u32, Option<Action>)> = None;
    for (action, next) in options {
        let cell = body[0].moved(next);
        let cost = if blocked(cell) {
            1000
        } else {
            grid_distance(cell, snake.food())
        };
        let wins_tie = eager && action.is_some();
        if best.is_none_or(|(c, _)| cost < c || (cost == c && wins_tie)) {
            best = Some((cost, action));
        }
    }
    return best.and_then(|(_, action)| action);
}

fn grid_distance(
    a: Cell,
    b: Cell,
) -> u32 {
    let axis = |p: u8, q: u8| {
        let d = (p as i32 - q as i32).unsigned_abs();
        d.min(GRID as u32 - d)
    };
    return axis(a.x, b.x) + axis(a.z, b.z);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn replay(
        trace: &[TraceEvent],
        tick: Duration,
        length: Duration,
    ) -> WorldState {
        let mut state = snake_start_state();
        let mut next = 0;
        let ticks = (length.as_secs_f64() / tick.as_secs_f64()) as u64;
        for k in 1..=ticks {
            let tick_at = tick * k as u32;
            while next < trace.len() && trace[next].offset < tick_at {
                state = state.apply(trace[next].action);
                next += 1;
            }
            state = state.tick();
        }
        return state;
    }

    #[test]
    fn player_eats_food_and_presses_often() {
        let tick = Duration::from_millis(32);
        let length = Duration::from_secs(60);
        let trace = snake_player_trace(3, length, tick);
        let end = replay(&trace, tick, length).snake.unwrap();
        eprintln!(
            "score {} crashes {} presses {}",
            end.score,
            end.crashes,
            trace.len()
        );
        assert!(end.score >= 5, "score {}", end.score);
        // Inputs must matter every few ticks: more than one press per 0.7 s.
        assert!(trace.len() >= 90, "{} presses", trace.len());
        assert!(trace.windows(2).all(|w| w[0].offset <= w[1].offset));
    }
}
