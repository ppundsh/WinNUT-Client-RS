//! The shutdown countdown as a state machine without I/O, and the clock that drives it. The
//! caller turns each [`Step`] into events and performs the stop action.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

#[derive(serde::Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ShutdownConfig {
    pub enabled: bool,
    pub battery_threshold: u32,
    pub runtime_threshold: u32,
    pub stop_type: String,
    #[serde(rename = "delaySeconds")]
    pub timer_sec: u64,
    /// Also start the countdown when the connection is lost while the UPS is on battery: the
    /// server may stop before a value drops below its threshold. Off in settings saved by an
    /// older version.
    #[serde(rename = "connectionLostEnabled", default)]
    pub lost_enabled: bool,
    /// How long there has to be no reading before that countdown starts.
    #[serde(rename = "connectionLostSeconds", default = "default_lost_sec")]
    pub lost_sec: u64,
}

fn default_lost_sec() -> u64 {
    60
}

/// What the NUT status says about the power of the UPS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Power {
    /// On line power: the status has the word `OL` and not `OB`.
    Line,
    /// On battery: the status has the word `OB`.
    Battery,
    /// The status has neither word.
    Unknown,
}

impl Power {
    pub fn from_status(status: &str) -> Power {
        let has = |wanted| status.split_whitespace().any(|word| word == wanted);
        if has("OB") {
            Power::Battery
        } else if has("OL") {
            Power::Line
        } else {
            Power::Unknown
        }
    }
}

/// Whether the server requests a shutdown: the status has the word `FSD`.
pub fn forced_shutdown(status: &str) -> bool {
    status.split_whitespace().any(|word| word == "FSD")
}

/// Why there is a countdown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Reason {
    /// The charge or the runtime is below its threshold.
    Values,
    /// The connection was lost on battery, with no value below its threshold since.
    ConnectionLost,
    /// The server requests a shutdown, see [`forced_shutdown`].
    ForcedShutdown,
}

/// The longest countdown for a request of the server. A NUT primary waits only 15 seconds by
/// default for the other computers; 5 seconds is what `upsmon` waits by default (`FINALDELAY`).
const FORCED_DELAY_MAX_SEC: u64 = 5;

/// After this long without a report, a value stops holding a cancel while the other is good.
const STALE_AFTER_SEC: u64 = 60;

/// If this much more time has passed than the computer was awake, it has been asleep. The two
/// sources are not read at the same instant and differ a little without any sleep.
const SLEEP_AFTER: Duration = Duration::from_secs(2);

/// A point in time, measured from an arbitrary origin.
#[derive(Clone, Copy, Debug)]
pub struct Now {
    /// The time the computer has been awake.
    pub awake: Duration,
    /// The time that has passed, including sleep and hibernation.
    pub total: Duration,
}

impl Now {
    /// Reads the system clocks.
    pub fn read() -> Now {
        static ORIGIN: OnceLock<(Instant, Option<Duration>)> = OnceLock::new();
        let (start, awake_start) = *ORIGIN.get_or_init(|| (Instant::now(), awake_time()));
        let total = start.elapsed();
        // Without a source for the awake time the countdown has to go on all the same: all time
        // then counts as awake.
        let awake = awake_time()
            .zip(awake_start)
            .map_or(total, |(now, start)| now.saturating_sub(start));
        Now { awake, total }
    }
}

/// The time since boot without sleep and hibernation.
#[cfg(target_os = "windows")]
fn awake_time() -> Option<Duration> {
    use windows::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTime;

    let mut ticks = 0u64;
    // SAFETY: the pointer is valid for the duration of the call.
    let ok = unsafe { QueryUnbiasedInterruptTime(&mut ticks) }.as_bool();
    // In units of 100 ns.
    ok.then(|| Duration::from_micros(ticks / 10))
}

#[cfg(not(target_os = "windows"))]
fn awake_time() -> Option<Duration> {
    None
}

/// What has passed since the previous [`Clock::step`].
#[derive(Debug)]
pub struct Elapsed {
    /// Whole seconds the computer was awake.
    pub seconds: u64,
    /// Whether the computer was asleep in between.
    pub slept: bool,
}

/// Measures the time between polls.
#[derive(Default)]
pub struct Clock {
    last: Option<Last>,
}

struct Last {
    now: Now,
    /// The awake time up to which seconds have been handed out.
    counted: Duration,
}

impl Clock {
    /// Returns the awake seconds since the previous call, rounded; the rounding error is carried
    /// over to the next call. Nothing has passed on the first call.
    pub fn step(&mut self, now: Now) -> Elapsed {
        let half = Duration::from_millis(500);
        let Some(last) = self.last.as_mut() else {
            self.last = Some(Last {
                now,
                counted: now.awake,
            });
            return Elapsed {
                seconds: 0,
                slept: false,
            };
        };
        let total = now.total.saturating_sub(last.now.total);
        let awake = now.awake.saturating_sub(last.now.awake);
        if now.awake < last.now.awake {
            last.counted = now.awake;
        }
        // Never more than has passed at all, should the source of the awake time jump.
        let uncounted = now.awake.saturating_sub(last.counted).min(total + half);
        let seconds = (uncounted + half).as_secs();
        last.counted += Duration::from_secs(seconds);
        last.now = now;
        Elapsed {
            seconds,
            slept: total.saturating_sub(awake) >= SLEEP_AFTER,
        }
    }
}

/// What the caller has to do after a reading.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// Nothing to show and nothing to do.
    Nothing,
    /// Show the countdown with this many seconds left.
    Warn(u64),
    /// The countdown is over: perform this stop action.
    Execute(String),
    /// Remove the countdown from the screen.
    Clear,
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Counting {
        remaining: u64,
        /// The action configured when the countdown started.
        action: String,
        reason: Reason,
    },
    /// The action was requested and the screen still shows zero. If the values are still low at
    /// the next reading (for example after resuming from sleep), a new countdown starts.
    Executed { reason: Reason },
}

/// What is remembered about the charge or the runtime between readings.
#[derive(Default)]
struct Value {
    /// Whether it was below its threshold the last time the UPS reported it.
    low: bool,
    /// How long it has been missing from the readings.
    missing_sec: u64,
}

impl Value {
    /// `low` is `None` if this reading does not report the value.
    fn record(&mut self, low: Option<bool>, elapsed_sec: u64) {
        match low {
            Some(low) => {
                *self = Value {
                    low,
                    missing_sec: 0,
                }
            }
            None => self.missing_sec = self.missing_sec.saturating_add(elapsed_sec),
        }
    }

    /// Whether this value keeps a cancel in force, `other` being the other value in this reading.
    fn holds_cancel(&self, other: Option<bool>) -> bool {
        self.low && !(self.missing_sec >= STALE_AFTER_SEC && other == Some(false))
    }
}

#[derive(Default)]
pub struct ShutdownTracker {
    state: State,
    charge: Value,
    runtime: Value,
    /// The last reading is from before a sleep or from another UPS.
    outdated: bool,
    /// The last reading showed the UPS on battery and no stop has been requested since.
    on_battery: bool,
    /// How long there has been no reading, while that can start a countdown.
    silent_sec: u64,
    /// A countdown was cancelled and no reading has shown the UPS on line power since: a lost
    /// connection must not bring the countdown back during the same outage.
    lost_cancelled: bool,
    /// The user cancelled a countdown that was due to the values. The values start no new
    /// countdown until neither was below its threshold when last reported: otherwise the next
    /// reading would restart the countdown that was just cancelled, and a value missing from one
    /// reading would pass for a recovery. A value not reported for [`STALE_AFTER_SEC`] is no
    /// longer waited for once the other one is reported at or above its threshold. A countdown
    /// for a lost connection, cancelled or not, leaves this as it is, and so does cancelling a
    /// request of the server while the values are good. Switching the feature off also forgets
    /// the cancel.
    values_cancelled: bool,
    /// A reading without a shutdown request has been seen, so that the next request is new. A
    /// request (`FSD`) stays until `upsd` is restarted: acting on one that was there before
    /// would shut the computer down again after every start.
    request_armed: bool,
}

impl ShutdownTracker {
    /// Takes one UPS reading, `elapsed_sec` being the time since the previous call of this or
    /// [`Self::no_reading`]. A value the UPS does not report is not considered below its
    /// threshold. The reading that starts a countdown does not count `elapsed_sec` against it.
    pub fn reading(
        &mut self,
        charge: Option<f64>,
        runtime: Option<f64>,
        status: &str,
        config: &ShutdownConfig,
        elapsed_sec: u64,
    ) -> Step {
        let power = Power::from_status(status);
        let forced = forced_shutdown(status);
        let outdated = std::mem::take(&mut self.outdated);
        self.on_battery = power == Power::Battery;
        self.silent_sec = 0;
        self.lost_cancelled &= power != Power::Line;
        let charge = charge.map(|v| v < f64::from(config.battery_threshold));
        let runtime = runtime.map(|v| v < f64::from(config.runtime_threshold));
        self.charge.record(charge, elapsed_sec);
        self.runtime.record(runtime, elapsed_sec);
        let low = charge == Some(true) || runtime == Some(true);

        if !config.enabled {
            return self.disable();
        }
        self.values_cancelled &=
            self.charge.holds_cancel(runtime) || self.runtime.holds_cancel(charge);

        let new_request = forced && self.request_armed;
        self.request_armed = !forced;
        // A countdown for a request goes on for as long as the request does. Not across a sleep
        // or a change of UPS: a request in the first reading after that was there before, as at
        // start-up, so the values decide.
        let still_requested = forced
            && !outdated
            && matches!(
                self.state,
                State::Counting {
                    reason: Reason::ForcedShutdown,
                    ..
                }
            );
        let reason = if new_request || still_requested {
            Reason::ForcedShutdown
        } else if low && !self.values_cancelled {
            Reason::Values
        } else {
            // Among others a lost connection that has ended, or a withdrawn request.
            return self.end_countdown();
        };

        let limit = if reason == Reason::ForcedShutdown {
            FORCED_DELAY_MAX_SEC
        } else {
            u64::MAX
        };
        match std::mem::take(&mut self.state) {
            // The countdown goes on, whatever started it. A request only ever shortens it.
            State::Counting {
                remaining, action, ..
            } => self.count(
                remaining.saturating_sub(elapsed_sec).min(limit),
                action,
                reason,
            ),
            State::Idle | State::Executed { .. } => self.count(
                config.timer_sec.min(limit),
                config.stop_type.clone(),
                reason,
            ),
        }
    }

    /// Takes a poll that got no reading, `elapsed_sec` being as in [`Self::reading`]. A running
    /// countdown goes on, unless the last reading is [outdated](Self::outdate). A countdown only
    /// starts if the connection has been lost for long enough with the UPS on battery.
    pub fn no_reading(&mut self, config: &ShutdownConfig, elapsed_sec: u64) -> Step {
        if !config.enabled {
            return self.disable();
        }
        match std::mem::take(&mut self.state) {
            // The setting that started this countdown has been switched off.
            State::Counting {
                reason: Reason::ConnectionLost,
                ..
            } if !config.lost_enabled => Step::Clear,
            State::Counting {
                remaining,
                action,
                reason,
            } => {
                let passed = if self.outdated { 0 } else { elapsed_sec };
                self.count(remaining.saturating_sub(passed), action, reason)
            }
            State::Executed { .. } => Step::Clear,
            State::Idle => self.wait_for_connection(config, elapsed_sec),
        }
    }

    /// Adds to the time without a reading and starts the countdown when it is long enough.
    fn wait_for_connection(&mut self, config: &ShutdownConfig, elapsed_sec: u64) -> Step {
        if !config.lost_enabled || !self.on_battery || self.outdated || self.lost_cancelled {
            self.silent_sec = 0;
            return Step::Nothing;
        }
        self.silent_sec = self.silent_sec.saturating_add(elapsed_sec);
        if self.silent_sec < config.lost_sec {
            return Step::Nothing;
        }
        self.count(
            config.timer_sec,
            config.stop_type.clone(),
            Reason::ConnectionLost,
        )
    }

    /// The last reading says nothing about the power now: the computer has been asleep since, or
    /// another UPS is read from now on. A running countdown waits for the next reading instead
    /// of ending in a stop on outdated values, and a lost connection starts none.
    pub fn outdate(&mut self) {
        self.outdated = true;
        self.silent_sec = 0;
        self.request_armed = false;
    }

    /// Forgets everything that could lead to a stop: automatic shutdown is switched off.
    fn disable(&mut self) -> Step {
        self.on_battery = false;
        self.silent_sec = 0;
        self.lost_cancelled = false;
        self.values_cancelled = false;
        self.request_armed = false;
        self.end_countdown()
    }

    /// Ends any countdown. A cancel stays as it is.
    fn end_countdown(&mut self) -> Step {
        match std::mem::take(&mut self.state) {
            State::Counting { .. } | State::Executed { .. } => Step::Clear,
            State::Idle => Step::Nothing,
        }
    }

    /// Continues a countdown that has `remaining` seconds left.
    fn count(&mut self, remaining: u64, action: String, reason: Reason) -> Step {
        if remaining == 0 {
            self.state = State::Executed { reason };
            // The last reading has been acted on: only a new one can arm a lost connection.
            self.on_battery = false;
            Step::Execute(action)
        } else {
            self.state = State::Counting {
                remaining,
                action,
                reason,
            };
            Step::Warn(remaining)
        }
    }

    /// Cancels the countdown on the screen. Returns false if there is none.
    pub fn cancel(&mut self) -> bool {
        let Some(reason) = self.reason() else {
            return false;
        };
        self.state = State::Idle;
        self.lost_cancelled = true;
        self.values_cancelled |= match reason {
            Reason::Values => true,
            // A lost connection says nothing about the values: their thresholds keep applying.
            Reason::ConnectionLost => false,
            // The cancel is for the values too if they would otherwise take the countdown over.
            Reason::ForcedShutdown => self.charge.low || self.runtime.low,
        };
        true
    }

    /// Why there is a countdown on the screen, if there is one.
    pub fn reason(&self) -> Option<Reason> {
        match self.state {
            State::Counting { reason, .. } | State::Executed { reason } => Some(reason),
            State::Idle => None,
        }
    }

    pub fn is_counting(&self) -> bool {
        matches!(self.state, State::Counting { .. })
    }
}
