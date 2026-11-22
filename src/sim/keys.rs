use crate::sim::state::Action;
use crossterm::event::KeyCode;

/// Scene keys: arrows turn the scene, w and s move it nearer and farther, a and d move it
/// sideways. Snake keys: left and right (or a and d) turn. Space pauses, q quits.
pub fn key_action(
    code: KeyCode,
    game: bool,
) -> Option<Action> {
    if game {
        return match code {
            KeyCode::Left | KeyCode::Char('a') => Some(Action::TurnLeft),
            KeyCode::Right | KeyCode::Char('d') => Some(Action::TurnRight),
            KeyCode::Char(' ') => Some(Action::TogglePause),
            _ => None,
        };
    }
    return match code {
        KeyCode::Left => Some(Action::YawLeft),
        KeyCode::Right => Some(Action::YawRight),
        KeyCode::Up => Some(Action::PitchUp),
        KeyCode::Down => Some(Action::PitchDown),
        KeyCode::Char('w') => Some(Action::DollyIn),
        KeyCode::Char('s') => Some(Action::DollyOut),
        KeyCode::Char('a') => Some(Action::PanLeft),
        KeyCode::Char('d') => Some(Action::PanRight),
        KeyCode::Char(' ') => Some(Action::TogglePause),
        _ => None,
    };
}
