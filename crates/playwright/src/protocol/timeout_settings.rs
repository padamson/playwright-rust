//! The default timeouts a page or a context holds.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// A page's or a context's default timeouts, in milliseconds.
///
/// A value never set here comes from the parent (a page's context) and then
/// from [`DEFAULT_TIMEOUT_MS`](crate::DEFAULT_TIMEOUT_MS), in the order
/// Playwright's other clients use.
#[derive(Debug)]
pub(crate) struct TimeoutSettings {
    parent: Option<Arc<TimeoutSettings>>,
    default: Slot,
    navigation: Slot,
}

impl TimeoutSettings {
    pub(crate) fn new(parent: Option<Arc<Self>>) -> Self {
        Self {
            parent,
            default: Slot::unset(),
            navigation: Slot::unset(),
        }
    }

    pub(crate) fn set_default(&self, ms: f64) {
        self.default.set(ms);
    }

    pub(crate) fn set_navigation(&self, ms: f64) {
        self.navigation.set(ms);
    }

    /// The timeout for an action given none.
    pub(crate) fn timeout(&self) -> f64 {
        self.default
            .get()
            .or_else(|| self.parent.as_deref().map(Self::timeout))
            .unwrap_or(crate::DEFAULT_TIMEOUT_MS)
    }

    /// The timeout for a navigation given none.
    pub(crate) fn navigation_timeout(&self) -> f64 {
        self.navigation
            .get()
            .or_else(|| self.default.get())
            .or_else(|| self.parent.as_deref().map(Self::navigation_timeout))
            .unwrap_or(crate::DEFAULT_TIMEOUT_MS)
    }
}

/// `ms` as whole milliseconds, for an option that carries a [`Duration`].
/// A positive fraction rounds up: rounded down to 0 it would mean no
/// timeout at all.
pub(crate) fn whole_millis(ms: f64) -> Duration {
    Duration::from_millis(ms.ceil() as u64)
}

/// One timeout, stored as `f64` bits with NaN for "never set".
#[derive(Debug)]
struct Slot(AtomicU64);

impl Slot {
    fn unset() -> Self {
        Self(AtomicU64::new(f64::NAN.to_bits()))
    }

    /// Keeps the value it has when `ms` could not be a timeout. Sent to the
    /// driver, a NaN or an infinity becomes `null`, which the driver reads
    /// as no deadline at all.
    fn set(&self, ms: f64) {
        if ms.is_finite() && ms >= 0.0 {
            self.0.store(ms.to_bits(), Ordering::Relaxed);
        } else {
            tracing::warn!(ms, "ignoring a default timeout that is not a duration");
        }
    }

    fn get(&self) -> Option<f64> {
        let ms = f64::from_bits(self.0.load(Ordering::Relaxed));
        (!ms.is_nan()).then_some(ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DEFAULT_TIMEOUT_MS;

    fn settings(
        parent: Option<&Arc<TimeoutSettings>>,
        default: Option<f64>,
        navigation: Option<f64>,
    ) -> Arc<TimeoutSettings> {
        let settings = TimeoutSettings::new(parent.cloned());
        if let Some(ms) = default {
            settings.set_default(ms);
        }
        if let Some(ms) = navigation {
            settings.set_navigation(ms);
        }
        Arc::new(settings)
    }

    #[test]
    fn an_action_takes_its_own_default_then_the_parents_then_the_crates() {
        let unset = settings(None, None, None);
        let parent = settings(None, Some(2.0), None);

        assert_eq!(settings(Some(&parent), Some(1.0), None).timeout(), 1.0);
        assert_eq!(settings(Some(&parent), None, None).timeout(), 2.0);
        assert_eq!(
            settings(Some(&unset), None, None).timeout(),
            DEFAULT_TIMEOUT_MS
        );
        assert_eq!(unset.timeout(), DEFAULT_TIMEOUT_MS);
    }

    #[test]
    fn an_action_ignores_every_navigation_default() {
        let parent = settings(None, None, Some(4.0));

        assert_eq!(
            settings(Some(&parent), None, Some(3.0)).timeout(),
            DEFAULT_TIMEOUT_MS
        );
    }

    #[test]
    fn a_navigation_takes_its_own_settings_before_the_parents() {
        let parent = settings(None, Some(2.0), Some(4.0));

        let chain = [
            ("both set", Some(1.0), Some(3.0), 3.0),
            ("navigation only", None, Some(3.0), 3.0),
            ("default only", Some(1.0), None, 1.0),
            ("neither set", None, None, 4.0),
        ];
        for (case, default, navigation, expected) in chain {
            let own = settings(Some(&parent), default, navigation);

            assert_eq!(own.navigation_timeout(), expected, "{case}");
        }
    }

    #[test]
    fn a_navigation_falls_back_to_the_parents_default_then_the_crates() {
        let unset = settings(None, None, None);
        let parent = settings(None, Some(2.0), None);

        assert_eq!(
            settings(Some(&parent), None, None).navigation_timeout(),
            2.0
        );
        assert_eq!(
            settings(Some(&unset), None, None).navigation_timeout(),
            DEFAULT_TIMEOUT_MS
        );
        assert_eq!(unset.navigation_timeout(), DEFAULT_TIMEOUT_MS);
    }

    #[test]
    fn a_default_set_on_the_parent_later_still_reaches_the_child() {
        let parent = settings(None, None, None);
        let child = settings(Some(&parent), None, None);

        parent.set_default(2.0);
        parent.set_navigation(4.0);

        assert_eq!(child.timeout(), 2.0);
        assert_eq!(child.navigation_timeout(), 4.0);
    }

    #[test]
    fn zero_is_kept_since_it_means_no_timeout() {
        let parent = settings(None, Some(2.0), Some(4.0));
        let own = settings(Some(&parent), Some(0.0), Some(0.0));

        assert_eq!(own.timeout(), 0.0);
        assert_eq!(own.navigation_timeout(), 0.0);
    }

    #[test]
    fn a_value_that_is_not_a_duration_leaves_the_setting_as_it_was() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0] {
            let own = settings(None, Some(1.0), Some(3.0));
            own.set_default(bad);
            own.set_navigation(bad);

            assert_eq!(own.timeout(), 1.0, "default after {bad}");
            assert_eq!(own.navigation_timeout(), 3.0, "navigation after {bad}");
        }
    }

    #[test]
    fn whole_millis_rounds_a_fraction_up_so_it_never_becomes_no_timeout() {
        let cases = [(0.0, 0), (0.5, 1), (1.0, 1), (100.2, 101), (7000.0, 7000)];
        for (ms, expected) in cases {
            assert_eq!(whole_millis(ms), Duration::from_millis(expected), "{ms}");
        }
    }
}
