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

/// The timeout a call sends: its own, else `default`. One that is not a
/// duration (see [`as_timeout`]) gives way to `default`.
pub(crate) fn timeout_or(per_call: Option<f64>, default: impl FnOnce() -> f64) -> f64 {
    match per_call {
        Some(ms) => as_timeout(ms).unwrap_or_else(|| {
            tracing::warn!(ms, "ignoring a timeout that is not a duration");
            default()
        }),
        None => default(),
    }
}

/// `options`, or their defaults, with the timeout [`timeout_or`] gives.
pub(crate) fn with_timeout_or<T: HasTimeout + Default>(
    options: Option<T>,
    default: impl FnOnce() -> f64,
) -> T {
    let mut options = options.unwrap_or_default();
    let timeout = timeout_or(*options.timeout_ref(), default);
    *options.timeout_ref_mut() = Some(timeout);
    options
}

/// `ms` as the driver takes a timeout, or `None` when it is not a duration.
/// Positive infinity is 0, Playwright's spelling of no timeout. Sent as
/// they are, an infinity or a NaN becomes `null`, which the driver reads as
/// no deadline at all, and a NaN is never asked for on purpose.
fn as_timeout(ms: f64) -> Option<f64> {
    if ms == f64::INFINITY {
        Some(0.0)
    } else {
        (ms.is_finite() && ms >= 0.0).then_some(ms)
    }
}

/// The timeout each capture of a screenshot assertion takes: the
/// assertion's own. A zero one compares once and gives `None`, which leaves
/// the capture the page's default, since zero sent to the driver means no
/// deadline at all.
#[cfg_attr(not(feature = "screenshot-diff"), allow(dead_code))]
pub(crate) fn capture_timeout(assertion: Duration) -> Option<f64> {
    (!assertion.is_zero()).then_some(assertion.as_secs_f64() * 1000.0)
}

/// An options struct with an optional timeout, which [`with_timeout_or`]
/// fills in.
pub(crate) trait HasTimeout {
    fn timeout_ref(&self) -> &Option<f64>;
    fn timeout_ref_mut(&mut self) -> &mut Option<f64>;
}

macro_rules! impl_has_timeout {
    ($($ty:ty),+ $(,)?) => {
        $(impl HasTimeout for $ty {
            fn timeout_ref(&self) -> &Option<f64> { &self.timeout }
            fn timeout_ref_mut(&mut self) -> &mut Option<f64> { &mut self.timeout }
        })+
    };
}

impl_has_timeout!(
    crate::protocol::WaitForFunctionOptions,
    crate::protocol::ClickOptions,
    crate::protocol::FillOptions,
    crate::protocol::PressOptions,
    crate::protocol::CheckOptions,
    crate::protocol::HoverOptions,
    crate::protocol::SelectOptions,
    crate::protocol::ScreenshotOptions,
    crate::protocol::TapOptions,
    crate::protocol::DragToOptions,
    crate::protocol::DropOptions,
    crate::protocol::WaitForOptions,
);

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

    /// Keeps the value it has when `ms` is not a duration (see
    /// [`as_timeout`]).
    fn set(&self, ms: f64) {
        match as_timeout(ms) {
            Some(ms) => self.0.store(ms.to_bits(), Ordering::Relaxed),
            None => tracing::warn!(ms, "ignoring a default timeout that is not a duration"),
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
    fn positive_infinity_is_kept_as_no_timeout() {
        let parent = settings(None, Some(2.0), Some(4.0));
        let own = settings(Some(&parent), Some(1.0), Some(3.0));

        own.set_default(f64::INFINITY);
        own.set_navigation(f64::INFINITY);

        assert_eq!(own.timeout(), 0.0);
        assert_eq!(own.navigation_timeout(), 0.0);
    }

    #[test]
    fn a_value_that_is_not_a_duration_leaves_the_setting_as_it_was() {
        for bad in [f64::NAN, f64::NEG_INFINITY, -1.0] {
            let own = settings(None, Some(1.0), Some(3.0));
            own.set_default(bad);
            own.set_navigation(bad);

            assert_eq!(own.timeout(), 1.0, "default after {bad}");
            assert_eq!(own.navigation_timeout(), 3.0, "navigation after {bad}");
        }
    }

    #[test]
    fn a_call_sends_its_own_timeout_when_it_is_a_duration() {
        for ms in [0.0, 0.5, 50.0] {
            assert_eq!(timeout_or(Some(ms), || 7.0), ms, "{ms}");
        }
        assert_eq!(timeout_or(None, || 7.0), 7.0);
    }

    #[test]
    fn a_call_timeout_of_positive_infinity_is_sent_as_no_timeout() {
        assert_eq!(timeout_or(Some(f64::INFINITY), || 7.0), 0.0);
    }

    #[test]
    fn a_call_timeout_that_is_not_a_duration_gives_way_to_the_default() {
        for bad in [f64::NAN, f64::NEG_INFINITY, -1.0] {
            assert_eq!(timeout_or(Some(bad), || 7.0), 7.0, "{bad}");
        }
    }

    #[test]
    fn options_get_the_timeout_timeout_or_gives_and_keep_the_rest() {
        use crate::protocol::ClickOptions;

        let given = ClickOptions::builder()
            .force(true)
            .timeout(f64::NAN)
            .build();
        let filled = with_timeout_or(Some(given), || 7.0);
        assert_eq!((filled.timeout, filled.force), (Some(7.0), Some(true)));

        let unset = with_timeout_or(None::<ClickOptions>, || 7.0);
        assert_eq!(unset.timeout, Some(7.0));
    }

    #[test]
    fn a_screenshot_capture_takes_the_assertions_timeout_unless_it_is_zero() {
        assert_eq!(capture_timeout(Duration::from_millis(250)), Some(250.0));
        assert_eq!(capture_timeout(Duration::from_micros(500)), Some(0.5));
        assert_eq!(capture_timeout(Duration::ZERO), None);
    }

    #[test]
    fn whole_millis_rounds_a_fraction_up_so_it_never_becomes_no_timeout() {
        let cases = [(0.0, 0), (0.5, 1), (1.0, 1), (100.2, 101), (7000.0, 7000)];
        for (ms, expected) in cases {
            assert_eq!(whole_millis(ms), Duration::from_millis(expected), "{ms}");
        }
    }
}
