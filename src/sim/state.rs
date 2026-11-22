use crate::game::snake::SnakeState;
use glam::{Mat4, Vec3};
use serde::{Deserialize, Serialize};
use std::f32::consts::TAU;

/// One user control. Each key event maps to at most one action.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Action {
    YawLeft,
    YawRight,
    PitchUp,
    PitchDown,
    DollyIn,
    DollyOut,
    PanLeft,
    PanRight,
    TogglePause,
    TurnLeft,
    TurnRight,
}

impl Action {
    pub const ALL: [Action; 11] = [
        Action::YawLeft,
        Action::YawRight,
        Action::PitchUp,
        Action::PitchDown,
        Action::DollyIn,
        Action::DollyOut,
        Action::PanLeft,
        Action::PanRight,
        Action::TogglePause,
        Action::TurnLeft,
        Action::TurnRight,
    ];

    pub fn index(self) -> usize {
        return self as usize;
    }

    pub fn from_index(index: usize) -> Option<Action> {
        return Action::ALL.get(index).copied();
    }
}

pub const YAW_STEPS_PER_TURN: i16 = 72;
pub const PITCH_LIMIT_STEPS: i16 = 12;
pub const DOLLY_LIMIT_STEPS: i16 = 12;
pub const PAN_LIMIT_STEPS: i16 = 16;
const ANGLE_STEP_RAD: f32 = TAU / YAW_STEPS_PER_TURN as f32;
const DOLLY_STEP: f32 = 0.05;
const PAN_STEP: f32 = 0.05;

/// The full dynamic state of one tick.
///
/// Every field is an integer, so equal inputs give bit-equal states. This makes state
/// comparison exact and lets repeated states hit the frame cache.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WorldState {
    pub anim_tick: u64,
    pub paused: bool,
    pub yaw_steps: i16,
    pub pitch_steps: i16,
    pub dolly_steps: i16,
    pub pan_steps: i16,
    /// Set in the snake game. The camera actions do nothing there, the turns steer.
    pub snake: Option<SnakeState>,
}

impl WorldState {
    /// Applies one input. Clamped controls return an equal state at their limit.
    pub fn apply(
        self,
        action: Action,
    ) -> WorldState {
        let mut next = self;
        if let Some(snake) = self.snake {
            match action {
                Action::TurnLeft => next.snake = Some(snake.turn(false)),
                Action::TurnRight => next.snake = Some(snake.turn(true)),
                Action::TogglePause => next.paused = !self.paused,
                _ => {}
            }
            return next;
        }
        match action {
            Action::YawLeft => next.yaw_steps = wrap_yaw(self.yaw_steps - 1),
            Action::YawRight => next.yaw_steps = wrap_yaw(self.yaw_steps + 1),
            Action::PitchUp => {
                next.pitch_steps = clamp_step(self.pitch_steps + 1, PITCH_LIMIT_STEPS)
            }
            Action::PitchDown => {
                next.pitch_steps = clamp_step(self.pitch_steps - 1, PITCH_LIMIT_STEPS)
            }
            Action::DollyIn => {
                next.dolly_steps = clamp_step(self.dolly_steps + 1, DOLLY_LIMIT_STEPS)
            }
            Action::DollyOut => {
                next.dolly_steps = clamp_step(self.dolly_steps - 1, DOLLY_LIMIT_STEPS)
            }
            Action::PanLeft => next.pan_steps = clamp_step(self.pan_steps - 1, PAN_LIMIT_STEPS),
            Action::PanRight => next.pan_steps = clamp_step(self.pan_steps + 1, PAN_LIMIT_STEPS),
            Action::TogglePause => next.paused = !self.paused,
            Action::TurnLeft | Action::TurnRight => {}
        }
        return next;
    }

    /// Advances the animation clock by one tick. A paused world does not change.
    pub fn tick(self) -> WorldState {
        if self.paused {
            return self;
        }
        let mut next = self;
        next.anim_tick += 1;
        next.snake = self.snake.map(SnakeState::tick);
        return next;
    }

    /// The user view as a model transform around `pivot`. The camera stays at the origin.
    pub fn user_transform(
        &self,
        pivot: Vec3,
    ) -> Mat4 {
        let yaw = self.yaw_steps as f32 * ANGLE_STEP_RAD;
        let pitch = self.pitch_steps as f32 * ANGLE_STEP_RAD;
        let shift = Vec3::new(
            self.pan_steps as f32 * PAN_STEP,
            0.0,
            -(self.dolly_steps as f32) * DOLLY_STEP,
        );
        return Mat4::from_translation(pivot + shift)
            * Mat4::from_rotation_x(pitch)
            * Mat4::from_rotation_y(yaw)
            * Mat4::from_translation(-pivot);
    }
}

fn wrap_yaw(steps: i16) -> i16 {
    return steps.rem_euclid(YAW_STEPS_PER_TURN);
}

fn clamp_step(
    steps: i16,
    limit: i16,
) -> i16 {
    return steps.clamp(-limit, limit);
}

/// Everything a rendered frame depends on. Frames are matched on the full key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FrameKey {
    pub state: WorldState,
    pub width: u16,
    pub height: u16,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yaw_wraps_to_an_equal_state() {
        let mut state = WorldState::default();
        for _ in 0..YAW_STEPS_PER_TURN {
            state = state.apply(Action::YawRight);
        }
        assert_eq!(state, WorldState::default());
    }

    #[test]
    fn clamped_action_is_a_no_op_at_the_limit() {
        let mut state = WorldState::default();
        for _ in 0..PITCH_LIMIT_STEPS {
            state = state.apply(Action::PitchUp);
        }
        assert_eq!(state.apply(Action::PitchUp), state);
        assert_ne!(state.apply(Action::PitchDown), state);
    }

    #[test]
    fn paused_tick_keeps_the_state() {
        let paused = WorldState::default().apply(Action::TogglePause);
        assert_eq!(paused.tick(), paused);
        assert_eq!(WorldState::default().tick().anim_tick, 1);
    }

    #[test]
    fn camera_actions_commute_with_ticks() {
        let state = WorldState::default();
        assert_eq!(
            state.apply(Action::YawLeft).tick(),
            state.tick().apply(Action::YawLeft)
        );
    }

    #[test]
    fn camera_keys_do_nothing_in_the_snake_game() {
        let state = WorldState {
            snake: Some(SnakeState::new(1)),
            ..WorldState::default()
        };
        assert_eq!(state.apply(Action::YawLeft), state);
        assert_ne!(state.apply(Action::TurnLeft), state);
        assert_eq!(
            WorldState::default().apply(Action::TurnLeft),
            WorldState::default()
        );
    }

    #[test]
    fn state_stays_small_and_on_the_stack() {
        // Speculation copies the state for every branch, so it must stay a small value.
        let size = std::mem::size_of::<WorldState>();
        eprintln!("WorldState is {size} bytes");
        assert!(size <= 192, "WorldState grew to {size} bytes");
    }

    #[test]
    fn action_index_round_trips() {
        for action in Action::ALL {
            assert_eq!(Action::from_index(action.index()), Some(action));
        }
    }
}
