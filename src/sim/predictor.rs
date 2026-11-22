use crate::sim::state::Action;

/// Outcomes of one tick window: index 0 is "no key event", index `1 + a` is action `a`.
pub const OUTCOMES: usize = Action::ALL.len() + 1;
pub type OutcomeProbs = [f32; OUTCOMES];

const SINCE_BUCKETS: usize = 7;
const RUN_BUCKETS: usize = 3;
const CONTEXTS: usize = OUTCOMES * SINCE_BUCKETS * RUN_BUCKETS;
/// A same-key event within this many ticks continues a hold. Terminal key repeat starts
/// after about 250 to 500 ms, which is 8 to 16 ticks of 32 ms.
const HOLD_GAP_TICKS: u16 = 16;
/// Rows are halved past this total, so the model keeps adapting and the counts stay bounded.
const ROW_LIMIT: f32 = 256.0;

pub fn outcome_index(outcome: Option<Action>) -> usize {
    return match outcome {
        None => 0,
        Some(action) => action.index() + 1,
    };
}

pub fn outcome_action(index: usize) -> Option<Action> {
    if index == 0 {
        return None;
    }
    return Action::from_index(index - 1);
}

/// The recent input history that the predictor conditions on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct InputContext {
    last: Option<Action>,
    since_ticks: u16,
    run: u16,
}

impl InputContext {
    /// Records the outcome of one finished tick window.
    pub fn observe(
        &mut self,
        outcome: Option<Action>,
    ) {
        match outcome {
            Some(action) => {
                let same_hold = self.last == Some(action) && self.since_ticks <= HOLD_GAP_TICKS;
                self.run = if same_hold {
                    self.run.saturating_add(1)
                } else {
                    1
                };
                self.last = Some(action);
                self.since_ticks = 0;
            }
            None => self.since_ticks = self.since_ticks.saturating_add(1),
        }
    }

    fn slot(&self) -> usize {
        let since = match self.since_ticks {
            0 => 0,
            1 => 1,
            2 => 2,
            3..=4 => 3,
            5..=8 => 4,
            9..=16 => 5,
            _ => 6,
        };
        let run = match self.run {
            0..=1 => 0,
            2..=3 => 1,
            _ => 2,
        };
        return (outcome_index(self.last) * SINCE_BUCKETS + since) * RUN_BUCKETS + run;
    }
}

/// Anything that gives outcome probabilities for a future tick window.
pub trait OutcomeModel {
    fn outcome_probs(
        &self,
        context: &InputContext,
        window_tick: u64,
    ) -> OutcomeProbs;
}

/// Hold-aware count model: P(next outcome | last key, ticks since it, hold length).
pub struct Predictor {
    counts: Box<[OutcomeProbs; CONTEXTS]>,
}

impl Predictor {
    pub fn new() -> Self {
        let mut counts = Box::new([[0.0; OUTCOMES]; CONTEXTS]);
        for (slot, row) in counts.iter_mut().enumerate() {
            let last = slot / (SINCE_BUCKETS * RUN_BUCKETS);
            let since = (slot / RUN_BUCKETS) % SINCE_BUCKETS;
            let run = slot % RUN_BUCKETS;
            // A key that repeats with no gap is held: terminal key repeat sends it again.
            let held = last != 0 && run >= 1 && since <= 1;
            for (outcome, count) in row.iter_mut().enumerate() {
                *count = prior_count(last, held, outcome);
            }
        }
        return Self { counts };
    }

    pub fn learn(
        &mut self,
        context: &InputContext,
        outcome: Option<Action>,
    ) {
        let row = &mut self.counts[context.slot()];
        row[outcome_index(outcome)] += 1.0;
        if row.iter().sum::<f32>() > ROW_LIMIT {
            row.iter_mut().for_each(|count| *count *= 0.5);
        }
    }

    pub fn predict(
        &self,
        context: &InputContext,
    ) -> OutcomeProbs {
        let row = &self.counts[context.slot()];
        let total: f32 = row.iter().sum();
        let mut probs = [0.0; OUTCOMES];
        for (prob, count) in probs.iter_mut().zip(row.iter()) {
            *prob = count / total;
        }
        return probs;
    }
}

// Before any data: idle is likely, repeating the last key is next, other keys are rare.
// While a key is held, the next repeat is the likely outcome.
fn prior_count(
    last: usize,
    held: bool,
    outcome: usize,
) -> f32 {
    if outcome == 0 {
        return if held { 1.0 } else { 4.0 };
    }
    if outcome == last {
        return if held { 6.0 } else { 1.0 };
    }
    return 0.05;
}

impl OutcomeModel for Predictor {
    fn outcome_probs(
        &self,
        context: &InputContext,
        _window_tick: u64,
    ) -> OutcomeProbs {
        return self.predict(context);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argmax(probs: &OutcomeProbs) -> usize {
        let mut best = 0;
        for i in 1..OUTCOMES {
            if probs[i] > probs[best] {
                best = i;
            }
        }
        return best;
    }

    #[test]
    fn probabilities_sum_to_one() {
        let predictor = Predictor::new();
        let probs = predictor.predict(&InputContext::default());
        assert!((probs.iter().sum::<f32>() - 1.0).abs() < 1e-5);
    }

    #[test]
    fn learns_that_a_held_key_repeats() {
        let mut predictor = Predictor::new();
        let mut context = InputContext::default();
        for _ in 0..200 {
            predictor.learn(&context, Some(Action::YawLeft));
            context.observe(Some(Action::YawLeft));
        }
        let probs = predictor.predict(&context);
        assert_eq!(outcome_action(argmax(&probs)), Some(Action::YawLeft));
        assert!(probs[outcome_index(Some(Action::YawLeft))] > 0.8);
    }

    #[test]
    fn hold_state_separates_a_fresh_press_from_a_repeat() {
        // Pattern: press, 8 quiet ticks (repeat delay), then repeats every tick.
        let mut predictor = Predictor::new();
        for _ in 0..30 {
            let mut context = InputContext::default();
            let mut outcomes = vec![Some(Action::PanRight)];
            outcomes.extend(std::iter::repeat_n(None, 8));
            outcomes.extend(std::iter::repeat_n(Some(Action::PanRight), 10));
            outcomes.extend(std::iter::repeat_n(None, 20));
            for outcome in outcomes {
                predictor.learn(&context, outcome);
                context.observe(outcome);
            }
        }
        let mut fresh = InputContext::default();
        fresh.observe(Some(Action::PanRight));
        let mut held = fresh;
        for _ in 0..8 {
            held.observe(None);
        }
        for _ in 0..4 {
            held.observe(Some(Action::PanRight));
        }
        assert_eq!(argmax(&predictor.predict(&fresh)), 0);
        assert_eq!(
            outcome_action(argmax(&predictor.predict(&held))),
            Some(Action::PanRight)
        );
    }

    #[test]
    fn the_prior_expects_a_held_key_to_repeat() {
        let predictor = Predictor::new();
        let mut held = InputContext::default();
        for _ in 0..3 {
            held.observe(Some(Action::YawLeft));
        }
        let probs = predictor.predict(&held);
        assert_eq!(outcome_action(argmax(&probs)), Some(Action::YawLeft));
        let mut fresh = InputContext::default();
        fresh.observe(Some(Action::YawLeft));
        assert_eq!(argmax(&predictor.predict(&fresh)), 0);
    }

    #[test]
    fn counts_stay_bounded() {
        let mut predictor = Predictor::new();
        let context = InputContext::default();
        for _ in 0..100_000 {
            predictor.learn(&context, None);
        }
        let total: f32 = predictor.counts[context.slot()].iter().sum();
        assert!(total <= ROW_LIMIT + 1.0);
    }
}
