//! The [`SendPlan`]: the two orthogonal axes of the shared send primitive and
//! the four send modes that run over [`net::Client`](crate::net::Client).

/// The largest [`SendPlan::parallel`] (race width) the engine accepts.
pub const MAX_PARALLEL: usize = 4096;
/// The largest [`SendPlan::repeat`] the engine accepts.
pub const MAX_REPEAT: usize = 1 << 24;

/// Which connection strategy / simultaneity the plan uses. These are the
/// spec's four send modes (§6/§8), consumed by Recast and the scanner alike.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SendMode {
    /// The current request only — one step, one exchange. Recast's single cast.
    Single,
    /// Bound steps in order over one keep-alive connection (reconnecting only
    /// when the server closes it).
    SequenceSharedConn,
    /// Bound steps in order, a fresh connection for each step.
    SequenceMultiConn,
    /// All copies fired together with single-packet / last-byte
    /// [`Sync`](Sync) — the race.
    ParallelSinglePacket,
}

/// How simultaneously-fired requests are synchronised (the `parallel`+`sync`
/// axis). Only meaningful for [`SendMode::ParallelSinglePacket`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Sync {
    /// No barrier: the copies are merely started concurrently.
    None,
    /// Last-byte sync: every copy is written up to its final byte, then the
    /// final bytes are released together at a barrier so the requests complete
    /// on the server within one tight window.
    #[default]
    LastByte,
    /// Single-packet style: like [`LastByte`](Sync::LastByte) but withholding
    /// only the smallest safe tail (one byte), so the synchronised release is a
    /// single short write per connection — as close to one TCP segment each as
    /// the OS allows. Over HTTP/1 this is the last-byte gate with `hold = 1`.
    SinglePacket,
}

impl Sync {
    /// How many trailing bytes [`prime_race`](crate::net::Connection::prime_race)
    /// withholds for this sync mode.
    pub const fn hold(self) -> usize {
        match self {
            // `None` still gates on one byte so the barrier has something to
            // release; the engine simply does not wait on the barrier.
            Self::None | Self::SinglePacket | Self::LastByte => 1,
        }
    }

    /// Whether the engine waits on the shared barrier before the final write.
    pub const fn gated(self) -> bool {
        !matches!(self, Self::None)
    }
}

/// A send plan: a [`SendMode`] plus the two orthogonal volume/simultaneity
/// axes. Factored out of Ritual so Recast binding and scanner sequences run on
/// one engine ("implemented once, consumed twice").
///
/// - `parallel` + `sync` — **simultaneity** (limit-overrun races).
/// - `repeat` + `rate` — **volume / throughput** (rate-limit probing, timing).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SendPlan {
    /// The connection / simultaneity strategy.
    pub mode: SendMode,
    /// How many copies are fired together in
    /// [`SendMode::ParallelSinglePacket`] (≥1). Ignored by the other modes.
    pub parallel: usize,
    /// Synchronisation of those copies.
    pub sync: Sync,
    /// How many times the whole plan is repeated (≥1).
    pub repeat: usize,
    /// Cap on request starts per second across the plan; `None` is unbounded.
    pub rate: Option<f64>,
}

/// Why a [`SendPlan`] was rejected.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PlanError {
    /// `parallel` was 0 or above [`MAX_PARALLEL`].
    #[error("parallel must be between 1 and {MAX_PARALLEL}")]
    Parallel,
    /// `repeat` was 0 or above [`MAX_REPEAT`].
    #[error("repeat must be between 1 and {MAX_REPEAT}")]
    Repeat,
    /// `rate` was not a positive, finite number.
    #[error("rate must be a positive, finite number of requests per second")]
    Rate,
}

impl SendPlan {
    /// A single cast of the one and only step (Recast's single mode).
    pub const fn single() -> Self {
        Self {
            mode: SendMode::Single,
            parallel: 1,
            sync: Sync::None,
            repeat: 1,
            rate: None,
        }
    }

    /// Bound steps in order over one keep-alive connection.
    pub const fn sequence_shared() -> Self {
        Self {
            mode: SendMode::SequenceSharedConn,
            ..Self::single()
        }
    }

    /// Bound steps in order, a fresh connection per step.
    pub const fn sequence_multi() -> Self {
        Self {
            mode: SendMode::SequenceMultiConn,
            ..Self::single()
        }
    }

    /// Fire `parallel` copies of the single step together, synchronised by
    /// `sync` (the race).
    pub const fn parallel(parallel: usize, sync: Sync) -> Self {
        Self {
            mode: SendMode::ParallelSinglePacket,
            parallel,
            sync,
            repeat: 1,
            rate: None,
        }
    }

    /// Repeats the whole plan `repeat` times (the volume axis).
    #[must_use]
    pub const fn with_repeat(mut self, repeat: usize) -> Self {
        self.repeat = repeat;
        self
    }

    /// Caps request starts at `rate` per second (the throughput axis).
    #[must_use]
    pub const fn with_rate(mut self, rate: f64) -> Self {
        self.rate = Some(rate);
        self
    }

    /// Validates the axes.
    pub fn validate(&self) -> Result<(), PlanError> {
        if !(1..=MAX_PARALLEL).contains(&self.parallel) {
            return Err(PlanError::Parallel);
        }
        if !(1..=MAX_REPEAT).contains(&self.repeat) {
            return Err(PlanError::Repeat);
        }
        if let Some(rate) = self.rate {
            if !(rate.is_finite() && rate > 0.0) {
                return Err(PlanError::Rate);
            }
        }
        Ok(())
    }

    /// The minimum spacing between request starts for the rate cap, if any.
    ///
    /// A validated rate is finite and positive, but a tiny rate (e.g. `1e-30`
    /// req/s) makes `1.0 / rate` overflow [`Duration`](std::time::Duration), so
    /// this saturates at [`Duration::MAX`](std::time::Duration::MAX) rather than
    /// panicking in `from_secs_f64`.
    pub(crate) fn min_interval(&self) -> Option<std::time::Duration> {
        self.rate.filter(|r| r.is_finite() && *r > 0.0).map(|r| {
            std::time::Duration::try_from_secs_f64(1.0 / r).unwrap_or(std::time::Duration::MAX)
        })
    }
}

impl Default for SendPlan {
    fn default() -> Self {
        Self::single()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builders_set_the_axes() {
        let p = SendPlan::parallel(30, Sync::SinglePacket)
            .with_repeat(5)
            .with_rate(50.0);
        assert_eq!(p.mode, SendMode::ParallelSinglePacket);
        assert_eq!(p.parallel, 30);
        assert_eq!(p.sync, Sync::SinglePacket);
        assert_eq!(p.repeat, 5);
        assert_eq!(p.rate, Some(50.0));
        assert!(p.validate().is_ok());
    }

    #[test]
    fn validation_rejects_bad_axes() {
        assert_eq!(
            SendPlan::parallel(0, Sync::LastByte).validate(),
            Err(PlanError::Parallel)
        );
        assert_eq!(
            SendPlan::single().with_repeat(0).validate(),
            Err(PlanError::Repeat)
        );
        assert_eq!(
            SendPlan::single().with_rate(0.0).validate(),
            Err(PlanError::Rate)
        );
        assert_eq!(
            SendPlan::single().with_rate(f64::NAN).validate(),
            Err(PlanError::Rate)
        );
    }

    #[test]
    fn rate_becomes_an_interval() {
        let p = SendPlan::single().with_rate(50.0);
        assert_eq!(p.min_interval(), Some(std::time::Duration::from_millis(20)));
        assert_eq!(SendPlan::single().min_interval(), None);
    }

    /// Regression (QA-1030): a tiny-but-valid rate makes `1.0 / rate` overflow
    /// `Duration`; `min_interval` must saturate, not panic in `from_secs_f64`.
    #[test]
    fn tiny_rate_saturates_the_interval_without_panicking() {
        for rate in [1e-20, 1e-30, f64::MIN_POSITIVE] {
            let plan = SendPlan::single().with_rate(rate);
            assert!(plan.validate().is_ok(), "{rate} is a valid rate");
            assert_eq!(
                plan.min_interval(),
                Some(std::time::Duration::MAX),
                "overflowing interval saturates for rate {rate}"
            );
        }
        // A merely small rate still yields a finite interval.
        assert_eq!(
            SendPlan::single().with_rate(1e-6).min_interval(),
            Some(std::time::Duration::from_secs(1_000_000))
        );
    }
}
