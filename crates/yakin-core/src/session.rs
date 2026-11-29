//! A controller's setup, as a pure machine: which feature commands to send, and when it is
//! ready. The hidraw reader applies the [`Feature`]s and answers with [`FeatureResult`]s.

use std::time::Duration;
use std::time::Instant;

/// How long a controller that is not set up yet waits before the next try.
pub const RETRY: Duration = Duration::from_secs(1);
/// How many tries before the controller is left in lizard mode.
pub const RETRIES: u32 = 30;

/// What the reader applies to the controller.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Feature {
    LizardOff,
    ImuOn,
    /// Read the settings back: lizard mode off. Unverified on Ibex hardware, see
    /// docs/design/settings-readback.md.
    ReadSetup,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FeatureResult {
    Ok,
    /// What `ReadSetup` found: whether lizard mode is off.
    LizardIs(bool),
    /// EIO: a Bluetooth link does this for a while after it comes up.
    Busy,
    /// EPIPE: an empty puck slot or the pogo interface, which refuse commands for good.
    Gone,
    Err(String),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Settling {
        since: Instant,
        tries: u32,
    },
    /// Set up, lizard mode off as far as could be told.
    Ready,
    /// Left as it is: it refused, or the tries ran out. `lizard` says it is still on.
    Given {
        lizard: bool,
    },
}

/// What the owner learns when a phase ends: `Some(lizard_on)`.
pub type Settled = Option<bool>;

#[derive(Debug)]
pub struct Session {
    phase: Phase,
    lizard_off: bool,
    imu: bool,
    /// Step of the sequence the last answer belongs to.
    step: usize,
}

impl Session {
    pub fn opened(
        lizard_off: bool,
        imu: bool,
        now: Instant,
    ) -> (Self, Vec<Feature>) {
        let session = Self {
            phase: Phase::Settling {
                since: now,
                tries: 0,
            },
            lizard_off,
            imu,
            step: 0,
        };
        let features = session.sequence();
        (session, features)
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn is_ready(&self) -> bool {
        self.phase == Phase::Ready
    }

    /// The features to apply, in order; the reader stops at the first answer that is not Ok.
    fn sequence(&self) -> Vec<Feature> {
        let mut features = Vec::new();
        if self.lizard_off {
            features.push(Feature::LizardOff);
        }
        if self.imu {
            features.push(Feature::ImuOn);
        }
        if self.lizard_off {
            features.push(Feature::ReadSetup);
        }
        features
    }

    /// A wireless connect report: the controller has to be set up again.
    pub fn link_connected(
        &mut self,
        now: Instant,
    ) -> Vec<Feature> {
        self.phase = Phase::Settling {
            since: now,
            tries: 0,
        };
        self.step = 0;
        self.sequence()
    }

    /// The answer to a feature of the last sequence. Returns what ended, if anything.
    pub fn feature_result(
        &mut self,
        feature: Feature,
        result: FeatureResult,
        now: Instant,
    ) -> Settled {
        let Phase::Settling { tries, .. } = self.phase else {
            return None;
        };
        match (feature, result) {
            (Feature::ReadSetup, FeatureResult::LizardIs(false)) => self.ready(),
            // The controller still says lizard is on: write again
            (Feature::ReadSetup, FeatureResult::LizardIs(true)) => self.again(tries, now),
            // Nothing to read back from: the write went through, so believe it
            (Feature::ReadSetup, FeatureResult::Err(_)) => self.ready(),
            (_, FeatureResult::Ok) => {
                self.step += 1;
                if self.step >= self.sequence().len() {
                    self.ready()
                } else {
                    None
                }
            }
            (_, FeatureResult::Gone) => {
                self.phase = Phase::Given { lizard: false };
                None
            }
            (_, FeatureResult::Busy | FeatureResult::Err(_)) => self.again(tries, now),
            (_, FeatureResult::LizardIs(_)) => None,
        }
    }

    fn ready(&mut self) -> Settled {
        self.phase = Phase::Ready;
        Some(!self.lizard_off)
    }

    fn again(
        &mut self,
        tries: u32,
        now: Instant,
    ) -> Settled {
        self.step = 0;
        if tries + 1 < RETRIES {
            self.phase = Phase::Settling {
                since: now,
                tries: tries + 1,
            };
            None
        } else {
            self.phase = Phase::Given { lizard: true };
            Some(true)
        }
    }

    /// The sequence to send again once [`RETRY`] has passed while settling.
    pub fn tick(
        &mut self,
        now: Instant,
    ) -> Vec<Feature> {
        match self.phase {
            Phase::Settling { since, .. } if now.duration_since(since) >= RETRY => {
                self.step = 0;
                self.sequence()
            }
            _ => Vec::new(),
        }
    }

    /// How many tries went by while settling.
    pub fn tries(&self) -> u32 {
        match self.phase {
            Phase::Settling { tries, .. } => tries,
            _ => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(
        session: &mut Session,
        features: Vec<Feature>,
        result: FeatureResult,
        now: Instant,
    ) -> Settled {
        let mut settled = None;
        for feature in features {
            let answer = match (&result, feature) {
                (FeatureResult::LizardIs(_), Feature::ReadSetup) => result.clone(),
                (FeatureResult::LizardIs(_), _) => FeatureResult::Ok,
                _ => result.clone(),
            };
            let stop = answer != FeatureResult::Ok;
            settled = session.feature_result(feature, answer, now);
            if stop {
                break;
            }
        }
        settled
    }

    #[test]
    fn lizard_confirmed_before_ready() {
        let t0 = Instant::now();
        let (mut session, features) = Session::opened(true, true, t0);
        assert_eq!(
            features,
            [Feature::LizardOff, Feature::ImuOn, Feature::ReadSetup]
        );
        for i in 1..=3 {
            let now = t0 + RETRY * 2 * i;
            let features = session.tick(now);
            assert_eq!(features.len(), 3);
            apply(&mut session, features, FeatureResult::Busy, now);
            assert!(!session.is_ready());
        }
        let features = session.tick(t0 + RETRY * 10);
        // The writes pass but the read says lizard is still on
        let settled = apply(
            &mut session,
            features,
            FeatureResult::LizardIs(true),
            t0 + RETRY * 10,
        );
        assert_eq!(settled, None);
        assert!(!session.is_ready());
        let features = session.tick(t0 + RETRY * 20);
        let settled = apply(
            &mut session,
            features,
            FeatureResult::LizardIs(false),
            t0 + RETRY * 20,
        );
        assert_eq!(settled, Some(false));
        assert!(session.is_ready());
    }

    #[test]
    fn unreadable_setup_is_believed() {
        let t0 = Instant::now();
        let (mut session, features) = Session::opened(true, false, t0);
        assert_eq!(features, [Feature::LizardOff, Feature::ReadSetup]);
        assert_eq!(
            session.feature_result(Feature::LizardOff, FeatureResult::Ok, t0),
            None
        );
        let settled =
            session.feature_result(Feature::ReadSetup, FeatureResult::Err("x".into()), t0);
        assert_eq!(settled, Some(false));
        assert!(session.is_ready());
    }

    #[test]
    fn lizard_not_asked_off_is_ready_with_lizard_on() {
        let t0 = Instant::now();
        let (mut session, features) = Session::opened(false, true, t0);
        assert_eq!(features, [Feature::ImuOn]);
        let settled = session.feature_result(Feature::ImuOn, FeatureResult::Ok, t0);
        assert_eq!(settled, Some(true));
    }

    #[test]
    fn reconnect_settles_again() {
        let t0 = Instant::now();
        let (mut session, _) = Session::opened(true, true, t0);
        apply(
            &mut session,
            vec![Feature::ReadSetup],
            FeatureResult::LizardIs(false),
            t0,
        );
        assert!(session.is_ready());
        let features = session.link_connected(t0 + RETRY);
        assert!(!session.is_ready());
        assert_eq!(features[..2], [Feature::LizardOff, Feature::ImuOn]);
    }

    #[test]
    fn gives_up_after_the_tries_and_leaves_lizard_on() {
        let t0 = Instant::now();
        let (mut session, _) = Session::opened(true, true, t0);
        let mut settled = None;
        for _ in 0..RETRIES {
            settled = session.feature_result(Feature::LizardOff, FeatureResult::Busy, t0);
        }
        assert_eq!(settled, Some(true));
        assert_eq!(session.phase(), Phase::Given { lizard: true });
        assert!(session.tick(t0 + RETRY * 99).is_empty());
    }

    #[test]
    fn an_empty_slot_is_left_alone() {
        let t0 = Instant::now();
        let (mut session, _) = Session::opened(true, true, t0);
        let settled = session.feature_result(Feature::LizardOff, FeatureResult::Gone, t0);
        assert_eq!(settled, None);
        assert_eq!(session.phase(), Phase::Given { lizard: false });
    }
}
