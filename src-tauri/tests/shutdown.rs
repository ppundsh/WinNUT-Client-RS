//! The shutdown countdown without I/O: nothing here can shut down or suspend the computer.

use std::time::Duration;

use ups_client_lib::shutdown::{forced_shutdown, Clock, Now, Power, Reason, ShutdownConfig, ShutdownTracker, Step};

fn config() -> ShutdownConfig {
    ShutdownConfig {
        enabled: true,
        battery_threshold: 30,
        runtime_threshold: 120,
        stop_type: "Hibernate".into(),
        timer_sec: 3,
        lost_enabled: false,
        lost_sec: 60,
    }
}

/// One reading per second.
fn low(t: &mut ShutdownTracker) -> Step {
    t.reading(Some(20.0), Some(600.0), "OL", &config(), 1)
}

fn good(t: &mut ShutdownTracker) -> Step {
    t.reading(Some(80.0), Some(600.0), "OL", &config(), 1)
}

fn executed() -> ShutdownTracker {
    let mut t = ShutdownTracker::default();
    while !matches!(low(&mut t), Step::Execute(_)) {}
    t
}

#[test]
fn counts_down_and_executes_once() {
    let mut t = ShutdownTracker::default();
    assert_eq!(good(&mut t), Step::Nothing);
    for left in [3, 2, 1] {
        assert_eq!(low(&mut t), Step::Warn(left));
    }
    assert_eq!(low(&mut t), Step::Execute("Hibernate".into()));
    assert_eq!(low(&mut t), Step::Warn(3), "a new countdown, not a second execution");
}

#[test]
fn either_value_below_its_threshold_starts_the_countdown() {
    let first = |charge, runtime| {
        ShutdownTracker::default().reading(charge, runtime, "OL", &config(), 1)
    };
    assert_eq!(first(Some(29.9), Some(600.0)), Step::Warn(3));
    assert_eq!(first(Some(80.0), Some(119.0)), Step::Warn(3));
    assert_eq!(first(Some(30.0), Some(120.0)), Step::Nothing);
    assert_eq!(first(None, None), Step::Nothing, "a value the UPS does not report");
    assert_eq!(first(None, Some(10.0)), Step::Warn(3));
}

#[test]
fn no_delay_executes_at_once_and_a_long_interval_does_not_wrap() {
    let none = ShutdownConfig { timer_sec: 0, ..config() };
    assert_eq!(
        ShutdownTracker::default().reading(Some(1.0), None, "OL", &none, 1),
        Step::Execute("Hibernate".into())
    );
    let mut t = ShutdownTracker::default();
    assert_eq!(t.reading(Some(1.0), None, "OL", &config(), 60), Step::Warn(3));
    assert_eq!(t.reading(Some(1.0), None, "OL", &config(), 60), Step::Execute("Hibernate".into()));
}

#[test]
fn a_running_countdown_keeps_the_action_it_started_with() {
    let mut t = ShutdownTracker::default();
    low(&mut t);
    let sleep = ShutdownConfig { stop_type: "Sleep".into(), ..config() };
    assert_eq!(t.reading(Some(20.0), None, "OL", &sleep, 2), Step::Warn(1), "2 seconds since the last reading");
    assert_eq!(t.reading(Some(20.0), None, "OL", &sleep, 1), Step::Execute("Hibernate".into()));
}

#[test]
fn recovery_clears_the_countdown_once() {
    let mut t = ShutdownTracker::default();
    low(&mut t);
    assert_eq!(good(&mut t), Step::Clear);
    assert_eq!(good(&mut t), Step::Nothing);
    assert_eq!(low(&mut t), Step::Warn(3));
}

#[test]
fn a_cancelled_countdown_stays_off_until_the_values_recover() {
    let mut t = ShutdownTracker::default();
    low(&mut t);
    assert!(t.cancel());
    for _ in 0..100 {
        assert_eq!(low(&mut t), Step::Nothing);
    }
    assert!(!t.cancel(), "nothing left to cancel");
    assert_eq!(good(&mut t), Step::Nothing, "the screen was cleared by the cancel");
    assert_eq!(low(&mut t), Step::Warn(3));
}

#[test]
fn cancelling_without_a_countdown_does_not_disarm() {
    let mut t = ShutdownTracker::default();
    assert!(!t.cancel());
    assert_eq!(low(&mut t), Step::Warn(3));
}

#[test]
fn after_execution_recovery_clears_and_a_cancel_holds() {
    let mut t = executed();
    assert_eq!(good(&mut t), Step::Clear);
    assert_eq!(good(&mut t), Step::Nothing);

    let mut t = executed();
    assert!(t.cancel(), "the screen still shows zero");
    assert_eq!(low(&mut t), Step::Nothing);
}

#[test]
fn switching_the_feature_off_clears_and_forgets_the_cancel() {
    let off = ShutdownConfig { enabled: false, ..config() };
    let disable = |t: &mut ShutdownTracker| t.reading(Some(20.0), None, "OL", &off, 1);
    let mut t = ShutdownTracker::default();
    assert_eq!(disable(&mut t), Step::Nothing);
    low(&mut t);
    assert_eq!(disable(&mut t), Step::Clear);
    assert_eq!(disable(&mut t), Step::Nothing);
    assert_eq!(disable(&mut executed()), Step::Clear);

    low(&mut t);
    t.cancel();
    assert_eq!(disable(&mut t), Step::Nothing);
    assert_eq!(low(&mut t), Step::Warn(3));
}

#[test]
fn a_missing_value_is_not_a_recovery_after_a_cancel() {
    let cancelled = |charge, runtime| {
        let mut t = ShutdownTracker::default();
        assert_eq!(t.reading(charge, runtime, "OL", &config(), 1), Step::Warn(3));
        assert!(t.cancel());
        t
    };
    let read = |t: &mut ShutdownTracker, charge, runtime| t.reading(charge, runtime, "OL", &config(), 1);

    // The value that was low is missing for one reading.
    let mut t = cancelled(Some(20.0), Some(600.0));
    assert_eq!(read(&mut t, None, None), Step::Nothing);
    assert_eq!(read(&mut t, None, Some(600.0)), Step::Nothing);
    assert_eq!(read(&mut t, Some(20.0), Some(600.0)), Step::Nothing);

    let mut t = cancelled(Some(80.0), Some(60.0));
    assert_eq!(read(&mut t, Some(80.0), None), Step::Nothing);
    assert_eq!(read(&mut t, Some(80.0), Some(60.0)), Step::Nothing);

    // A value that became low after the cancel counts too.
    let mut t = cancelled(Some(80.0), Some(60.0));
    assert_eq!(read(&mut t, Some(20.0), Some(60.0)), Step::Nothing);
    assert_eq!(read(&mut t, None, Some(600.0)), Step::Nothing);
    assert_eq!(read(&mut t, Some(20.0), Some(600.0)), Step::Nothing);

    // A value the UPS never reports does not keep the countdown off.
    let mut t = cancelled(Some(20.0), None);
    assert_eq!(read(&mut t, Some(80.0), None), Step::Nothing);
    assert_eq!(read(&mut t, Some(20.0), None), Step::Warn(3));

    // Both values recover, in different readings.
    let mut t = cancelled(Some(20.0), Some(60.0));
    assert_eq!(read(&mut t, Some(80.0), None), Step::Nothing);
    assert_eq!(read(&mut t, None, Some(600.0)), Step::Nothing);
    assert_eq!(read(&mut t, Some(20.0), Some(600.0)), Step::Warn(3));
}

#[test]
fn a_value_missing_for_a_minute_no_longer_holds_a_cancel() {
    // Cancelled with both values low; afterwards the UPS reports only the charge.
    let cancelled = || {
        let mut t = ShutdownTracker::default();
        assert_eq!(t.reading(Some(20.0), Some(60.0), "OL", &config(), 1), Step::Warn(3));
        assert!(t.cancel());
        t
    };
    let repeat = |t: &mut ShutdownTracker, times: u32, charge| {
        for _ in 0..times {
            assert_eq!(t.reading(charge, None, "OL", &config(), 1), Step::Nothing);
        }
    };

    let mut t = cancelled();
    repeat(&mut t, 59, Some(100.0));
    assert_eq!(t.reading(Some(5.0), None, "OL", &config(), 1), Step::Nothing, "59 seconds");

    let mut t = cancelled();
    repeat(&mut t, 60, Some(100.0));
    assert_eq!(t.reading(Some(5.0), None, "OL", &config(), 1), Step::Warn(3), "60 seconds");

    // Reported once in between: the minute starts again.
    let mut t = cancelled();
    repeat(&mut t, 40, Some(100.0));
    assert_eq!(t.reading(Some(100.0), Some(60.0), "OL", &config(), 1), Step::Nothing);
    repeat(&mut t, 40, Some(100.0));
    assert_eq!(t.reading(Some(5.0), None, "OL", &config(), 1), Step::Nothing);

    // The other value is low or missing as well: the cancel stays.
    let mut t = cancelled();
    repeat(&mut t, 200, Some(20.0));
    let mut t = cancelled();
    repeat(&mut t, 200, None);
    assert_eq!(t.reading(Some(20.0), None, "OL", &config(), 1), Step::Nothing);

    // The same for a missing charge.
    let mut t = cancelled();
    for _ in 0..60 {
        assert_eq!(t.reading(None, Some(600.0), "OL", &config(), 1), Step::Nothing);
    }
    assert_eq!(t.reading(None, Some(60.0), "OL", &config(), 1), Step::Warn(3));
}

/// One second without a reading: the server does not answer or cannot be reached.
fn lost(t: &mut ShutdownTracker) -> Step {
    t.no_reading(&config(), 1)
}

#[test]
fn a_running_countdown_goes_on_without_readings_and_executes_once() {
    let mut t = ShutdownTracker::default();
    assert_eq!(low(&mut t), Step::Warn(3));
    assert_eq!(lost(&mut t), Step::Warn(2));
    assert_eq!(lost(&mut t), Step::Warn(1));
    assert_eq!(lost(&mut t), Step::Execute("Hibernate".into()));
    assert_eq!(lost(&mut t), Step::Clear, "no second execution without a reading");
    assert_eq!(lost(&mut t), Step::Nothing);

    let mut t = ShutdownTracker::default();
    low(&mut t);
    assert_eq!(t.no_reading(&config(), 9), Step::Execute("Hibernate".into()));
}

#[test]
fn a_lost_connection_does_not_start_a_countdown() {
    let mut t = ShutdownTracker::default();
    good(&mut t);
    for _ in 0..100 {
        assert_eq!(lost(&mut t), Step::Nothing);
    }
    assert_eq!(low(&mut t), Step::Warn(3));
}

#[test]
fn a_reading_after_a_lost_connection_decides() {
    let mut t = ShutdownTracker::default();
    low(&mut t);
    lost(&mut t);
    assert_eq!(low(&mut t), Step::Warn(1), "goes on, does not start again");

    let mut t = ShutdownTracker::default();
    low(&mut t);
    lost(&mut t);
    assert_eq!(good(&mut t), Step::Clear);
}

#[test]
fn cancelling_and_disabling_work_without_readings() {
    let off = ShutdownConfig { enabled: false, ..config() };

    let mut t = ShutdownTracker::default();
    low(&mut t);
    lost(&mut t);
    assert!(t.cancel());
    for _ in 0..100 {
        assert_eq!(lost(&mut t), Step::Nothing);
    }
    assert_eq!(low(&mut t), Step::Nothing, "still cancelled");

    assert_eq!(t.no_reading(&off, 1), Step::Nothing);
    assert_eq!(low(&mut t), Step::Warn(3), "switching off forgets the cancel");
    assert_eq!(t.no_reading(&off, 1), Step::Clear);
    assert_eq!(t.no_reading(&off, 1), Step::Nothing);
    assert_eq!(executed().no_reading(&off, 1), Step::Clear);
}

#[test]
fn after_a_sleep_a_countdown_waits_for_a_reading() {
    // The last reading is as old as the sleep was long: it says nothing about now.
    let asleep = || {
        let mut t = ShutdownTracker::default();
        low(&mut t);
        assert_eq!(lost(&mut t), Step::Warn(2));
        t.outdate();
        for _ in 0..100 {
            assert_eq!(lost(&mut t), Step::Warn(2));
        }
        t
    };
    assert_eq!(low(&mut asleep()), Step::Warn(1), "goes on");
    assert_eq!(good(&mut asleep()), Step::Clear);
    assert!(asleep().cancel());

    let mut t = asleep();
    low(&mut t);
    assert_eq!(lost(&mut t), Step::Execute("Hibernate".into()), "only the sleep stops it");

    let mut t = ShutdownTracker::default();
    t.outdate();
    assert_eq!(low(&mut t), Step::Warn(3));
    assert_eq!(lost(&mut t), Step::Warn(2), "a sleep before the countdown does not matter");
}

/// Milliseconds the computer was awake and milliseconds that have passed in total.
fn at(awake: u64, total: u64) -> Now {
    Now { awake: Duration::from_millis(awake), total: Duration::from_millis(total) }
}

#[test]
fn the_clock_counts_the_seconds_the_computer_was_awake() {
    let steps = |offsets: &[u64]| {
        let mut clock = Clock::default();
        offsets
            .iter()
            .map(|ms| {
                let elapsed = clock.step(at(*ms, *ms));
                assert!(!elapsed.slept);
                elapsed.seconds
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(steps(&[0, 1000, 2000]), [0, 1, 1]);
    assert_eq!(steps(&[0, 999, 2001, 2999, 4002]), [0, 1, 1, 1, 1], "timer jitter");
    assert_eq!(steps(&[0, 12_000, 47_000, 48_000]), [0, 12, 35, 1], "a server that is slow");
    assert_eq!(steps(&[0, 500, 1000, 1500, 2000]).iter().sum::<u64>(), 2);
    assert_eq!(steps(&[1000, 0]), [0, 0], "never negative");
}

#[test]
fn the_clock_reports_a_sleep_and_does_not_count_it() {
    let mut clock = Clock::default();
    clock.step(at(0, 0));
    let elapsed = clock.step(at(1000, 3_601_000));
    assert_eq!((elapsed.seconds, elapsed.slept), (1, true));
    let elapsed = clock.step(at(2000, 3_602_000));
    assert_eq!((elapsed.seconds, elapsed.slept), (1, false));
    let elapsed = clock.step(at(3000, 3_608_000));
    assert_eq!((elapsed.seconds, elapsed.slept), (1, true), "a short sleep");
    let elapsed = clock.step(at(4000, 3_609_050));
    assert!(!elapsed.slept, "the two sources differ a little");
}

#[test]
fn the_system_clock_moves() {
    let start = Now::read();
    std::thread::sleep(Duration::from_millis(300));
    let end = Now::read();
    for (a, b) in [(start.awake, end.awake), (start.total, end.total)] {
        let passed = b - a;
        assert!(passed >= Duration::from_millis(200) && passed < Duration::from_secs(5), "{passed:?}");
    }
}

/// Shut down after 5 seconds without a reading while on battery.
fn lost_config() -> ShutdownConfig {
    ShutdownConfig { lost_enabled: true, lost_sec: 5, ..config() }
}

/// A reading with good values, on battery or on line power.
fn power(t: &mut ShutdownTracker, status: &str) -> Step {
    t.reading(Some(80.0), Some(600.0), status, &lost_config(), 1)
}

fn silence(t: &mut ShutdownTracker, seconds: u32) {
    for _ in 0..seconds {
        assert_eq!(t.no_reading(&lost_config(), 1), Step::Nothing);
    }
}

/// On battery, then without a connection until the countdown starts.
fn lost_on_battery() -> ShutdownTracker {
    let mut t = ShutdownTracker::default();
    assert_eq!(power(&mut t, "OB"), Step::Nothing);
    silence(&mut t, 4);
    assert_eq!(t.no_reading(&lost_config(), 1), Step::Warn(3));
    assert_eq!(t.reason(), Some(Reason::ConnectionLost));
    t
}

#[test]
fn a_connection_lost_on_battery_starts_a_countdown_and_executes_once() {
    let mut t = lost_on_battery();
    assert_eq!(t.no_reading(&lost_config(), 1), Step::Warn(2));
    assert_eq!(t.no_reading(&lost_config(), 1), Step::Warn(1));
    assert_eq!(t.no_reading(&lost_config(), 1), Step::Execute("Hibernate".into()));
    assert_eq!(t.no_reading(&lost_config(), 1), Step::Clear);
    silence(&mut t, 100);

    // The next reading arms it again.
    assert_eq!(power(&mut t, "OB"), Step::Nothing);
    silence(&mut t, 4);
    assert_eq!(t.no_reading(&lost_config(), 1), Step::Warn(3));
}

#[test]
fn a_lost_connection_needs_the_setting_and_a_ups_on_battery() {
    let mut t = ShutdownTracker::default();
    silence(&mut t, 100);
    power(&mut t, "OL");
    silence(&mut t, 100);

    power(&mut t, "OB");
    for _ in 0..100 {
        assert_eq!(t.no_reading(&config(), 1), Step::Nothing, "switched off");
    }
    let off = ShutdownConfig { enabled: false, ..lost_config() };
    power(&mut t, "OB");
    for _ in 0..100 {
        assert_eq!(t.no_reading(&off, 1), Step::Nothing, "automatic shutdown switched off");
    }
}

#[test]
fn a_reading_starts_the_wait_again() {
    let mut t = ShutdownTracker::default();
    for _ in 0..10 {
        power(&mut t, "OB");
        silence(&mut t, 4);
    }
}

#[test]
fn a_reading_during_the_countdown_decides() {
    let mut t = lost_on_battery();
    assert_eq!(power(&mut t, "OB"), Step::Clear);
    assert_ne!(t.reason(), Some(Reason::ConnectionLost));

    let mut t = lost_on_battery();
    assert_eq!(power(&mut t, "OL"), Step::Clear);

    let mut t = lost_on_battery();
    let step = t.reading(Some(20.0), Some(600.0), "OB", &lost_config(), 1);
    assert_eq!(step, Step::Warn(2), "goes on");
    assert_ne!(t.reason(), Some(Reason::ConnectionLost), "now because of the values");
}

#[test]
fn cancelling_holds_until_the_power_returns() {
    let mut t = lost_on_battery();
    assert!(t.cancel());
    silence(&mut t, 100);
    assert_eq!(power(&mut t, "OB"), Step::Nothing, "the same outage");
    silence(&mut t, 100);

    // The thresholds still apply.
    let mut other = lost_on_battery();
    other.cancel();
    let step = other.reading(Some(20.0), Some(600.0), "OB", &lost_config(), 1);
    assert_eq!(step, Step::Warn(3));

    power(&mut t, "OL");
    power(&mut t, "OB");
    silence(&mut t, 4);
    assert_eq!(t.no_reading(&lost_config(), 1), Step::Warn(3), "the next outage");

    // A cancel of a countdown that was due to the values holds as well.
    let mut t = ShutdownTracker::default();
    t.reading(Some(20.0), Some(600.0), "OB", &lost_config(), 1);
    assert!(t.cancel());
    silence(&mut t, 100);
    assert_eq!(power(&mut t, "OB"), Step::Nothing);
    silence(&mut t, 100);
}

#[test]
fn an_outdated_reading_does_not_start_a_countdown() {
    let mut t = ShutdownTracker::default();
    power(&mut t, "OB");
    silence(&mut t, 4);
    t.outdate();
    silence(&mut t, 100);
    power(&mut t, "OB");
    silence(&mut t, 4);
    assert_eq!(t.no_reading(&lost_config(), 1), Step::Warn(3));

    let mut t = lost_on_battery();
    t.outdate();
    for _ in 0..100 {
        assert_eq!(t.no_reading(&lost_config(), 1), Step::Warn(3), "waits for a reading");
    }
}

#[test]
fn switching_the_setting_off_ends_only_its_own_countdown() {
    let mut t = lost_on_battery();
    assert_eq!(t.no_reading(&config(), 1), Step::Clear);
    assert_eq!(t.no_reading(&config(), 1), Step::Nothing);

    let mut t = ShutdownTracker::default();
    t.reading(Some(20.0), Some(600.0), "OB", &lost_config(), 1);
    assert_eq!(t.no_reading(&config(), 1), Step::Warn(2));
    assert_ne!(t.reason(), Some(Reason::ConnectionLost));
}

#[test]
fn an_unknown_status_is_not_the_return_of_the_power() {
    let mut t = lost_on_battery();
    assert!(t.cancel());
    power(&mut t, "OB");
    power(&mut t, "WAIT");
    power(&mut t, "OB");
    silence(&mut t, 100);

    // It does not show the UPS on battery either.
    let mut t = ShutdownTracker::default();
    power(&mut t, "WAIT");
    silence(&mut t, 100);
}

/// The values are low and their countdown was cancelled. The power returned and failed again
/// before the values recovered, then the connection was lost until the countdown started.
fn lost_after_a_cancel_of_the_values() -> ShutdownTracker {
    let mut t = ShutdownTracker::default();
    assert_eq!(low_power(&mut t, "OB"), Step::Warn(3));
    assert!(t.cancel());
    assert_eq!(low_power(&mut t, "OL"), Step::Nothing);
    assert_eq!(low_power(&mut t, "OB"), Step::Nothing);
    silence(&mut t, 4);
    assert_eq!(t.no_reading(&lost_config(), 1), Step::Warn(3));
    t
}

fn low_power(t: &mut ShutdownTracker, status: &str) -> Step {
    t.reading(Some(20.0), Some(600.0), status, &lost_config(), 1)
}

#[test]
fn a_lost_connection_does_not_lift_the_cancel_of_the_values() {
    let mut t = lost_after_a_cancel_of_the_values();
    assert!(t.cancel());
    assert_eq!(low_power(&mut t, "OB"), Step::Nothing, "cancelled twice");
    // Lifted as usual once the value has recovered.
    assert_eq!(power(&mut t, "OB"), Step::Nothing);
    assert_eq!(low_power(&mut t, "OB"), Step::Warn(3));

    let mut t = lost_after_a_cancel_of_the_values();
    assert_eq!(low_power(&mut t, "OB"), Step::Clear, "connected again");
    assert_eq!(low_power(&mut t, "OB"), Step::Nothing);

    let mut t = lost_after_a_cancel_of_the_values();
    t.no_reading(&lost_config(), 1);
    t.no_reading(&lost_config(), 1);
    assert_eq!(t.no_reading(&lost_config(), 1), Step::Execute("Hibernate".into()));
    assert_eq!(t.no_reading(&lost_config(), 1), Step::Clear);
    assert_eq!(low_power(&mut t, "OB"), Step::Nothing, "after the stop");
}

#[test]
fn the_power_comes_from_whole_words_of_the_status() {
    for status in ["OB", "OB DISCHRG", "ALARM OB LB", "FSD OB", "OL OB"] {
        assert_eq!(Power::from_status(status), Power::Battery, "{status}");
    }
    for status in ["OL", "OL CHRG", "ALARM OL"] {
        assert_eq!(Power::from_status(status), Power::Line, "{status}");
    }
    for status in ["", "WAIT", "FSD", "OBX", "BOB", "ob", "OLX"] {
        assert_eq!(Power::from_status(status), Power::Unknown, "{status}");
    }
}

#[test]
fn settings_saved_by_an_older_version_leave_the_new_one_off() {
    let old = r#"{"enabled":true,"batteryThreshold":30,"runtimeThreshold":120,"stopType":"Shutdown","delaySeconds":15}"#;
    let c: ShutdownConfig = serde_json::from_str(old).unwrap();
    assert!(c.enabled && !c.lost_enabled);
    assert_eq!(c.lost_sec, 60);

    let new = old.replace('}', r#","connectionLostEnabled":true,"connectionLostSeconds":90}"#);
    let c: ShutdownConfig = serde_json::from_str(&new).unwrap();
    assert!(c.lost_enabled);
    assert_eq!(c.lost_sec, 90);
}

/// A reading with good values, and the first one without a shutdown request: from now on a request
/// is new.
fn ready() -> ShutdownTracker {
    let mut t = ShutdownTracker::default();
    assert_eq!(power(&mut t, "OL"), Step::Nothing);
    t
}

/// A countdown at 3 seconds because the server requested a shutdown.
fn requested() -> ShutdownTracker {
    let mut t = ready();
    assert_eq!(power(&mut t, "FSD OB"), Step::Warn(3));
    assert_eq!(t.reason(), Some(Reason::ForcedShutdown));
    t
}

#[test]
fn a_request_of_the_server_starts_a_countdown_and_executes_once() {
    for status in ["FSD OB", "FSD OL", "FSD"] {
        let mut t = ready();
        assert_eq!(power(&mut t, status), Step::Warn(3), "{status}");
        assert_eq!(power(&mut t, status), Step::Warn(2));
        assert_eq!(power(&mut t, status), Step::Warn(1));
        assert_eq!(power(&mut t, status), Step::Execute("Hibernate".into()));
        assert_eq!(t.reason(), Some(Reason::ForcedShutdown));
        // The request stays until the server is restarted.
        assert_eq!(power(&mut t, status), Step::Clear);
        for _ in 0..100 {
            assert_eq!(power(&mut t, status), Step::Nothing, "{status}");
        }
        t.outdate();
        assert_eq!(power(&mut t, status), Step::Nothing, "after a sleep");

        assert_eq!(power(&mut t, "OL"), Step::Nothing);
        assert_eq!(power(&mut t, status), Step::Warn(3), "a new request");
    }
}

#[test]
fn a_request_that_was_there_before_does_nothing() {
    let mut t = ShutdownTracker::default();
    for _ in 0..10 {
        assert_eq!(power(&mut t, "FSD OB"), Step::Nothing, "at start-up");
    }
    // The thresholds apply all the same.
    assert_eq!(low_power(&mut t, "FSD OB"), Step::Warn(3));
    assert_eq!(t.reason(), Some(Reason::Values));

    let mut t = ready();
    t.outdate();
    assert_eq!(power(&mut t, "FSD OB"), Step::Nothing, "after a sleep or on another UPS");

    let off = ShutdownConfig { enabled: false, ..lost_config() };
    let mut t = ready();
    for status in ["OL", "FSD OL"] {
        assert_eq!(t.reading(Some(80.0), Some(600.0), status, &off, 1), Step::Nothing);
    }
    assert_eq!(power(&mut t, "FSD OL"), Step::Nothing, "switched on afterwards");
    power(&mut t, "OL");
    assert_eq!(power(&mut t, "FSD OL"), Step::Warn(3));
}

#[test]
fn a_requested_countdown_goes_on_without_the_server() {
    let mut t = requested();
    assert_eq!(t.no_reading(&config(), 1), Step::Warn(2));
    assert_eq!(t.reason(), Some(Reason::ForcedShutdown));
    assert_eq!(t.no_reading(&config(), 1), Step::Warn(1));
    assert_eq!(t.no_reading(&config(), 1), Step::Execute("Hibernate".into()));
    assert_eq!(t.no_reading(&config(), 1), Step::Clear);
    assert_eq!(power(&mut t, "FSD OB"), Step::Nothing, "the same request");
}

#[test]
fn a_withdrawn_request_leaves_the_decision_to_the_values() {
    let mut t = requested();
    assert_eq!(power(&mut t, "OL"), Step::Clear);
    assert_eq!(t.reason(), None);

    let mut t = requested();
    assert_eq!(low_power(&mut t, "FSD OB"), Step::Warn(2));
    assert_eq!(t.reason(), Some(Reason::ForcedShutdown), "still requested");
    assert_eq!(low_power(&mut t, "OB"), Step::Warn(1));
    assert_eq!(t.reason(), Some(Reason::Values));
}

#[test]
fn a_request_takes_over_a_running_countdown() {
    let mut t = ready();
    assert_eq!(low_power(&mut t, "OB"), Step::Warn(3));
    assert_eq!(low_power(&mut t, "FSD OB"), Step::Warn(2), "does not start again");
    assert_eq!(power(&mut t, "FSD OB"), Step::Warn(1), "the values no longer matter");

    let mut t = lost_on_battery();
    assert_eq!(power(&mut t, "FSD OB"), Step::Warn(2));
    assert_eq!(t.reason(), Some(Reason::ForcedShutdown));
}

#[test]
fn a_cancelled_request_does_not_come_back() {
    let mut t = requested();
    assert!(t.cancel());
    for _ in 0..10 {
        assert_eq!(power(&mut t, "FSD OB"), Step::Nothing);
    }
    silence(&mut t, 100);
    // The thresholds still apply.
    assert_eq!(low_power(&mut t, "FSD OB"), Step::Warn(3));

    let mut t = requested();
    t.cancel();
    power(&mut t, "OL");
    assert_eq!(power(&mut t, "FSD OB"), Step::Warn(3), "a new request");

    // With low values the same cancel is for them as well.
    let mut t = requested();
    assert_eq!(low_power(&mut t, "FSD OB"), Step::Warn(2));
    assert!(t.cancel());
    for status in ["FSD OB", "OB", "OL"] {
        assert_eq!(low_power(&mut t, status), Step::Nothing, "{status}");
    }
    assert_eq!(power(&mut t, "OL"), Step::Nothing);
    assert_eq!(low_power(&mut t, "OB"), Step::Warn(3));
}

#[test]
fn a_request_is_not_held_by_an_earlier_cancel() {
    let mut t = ready();
    low_power(&mut t, "OB");
    assert!(t.cancel());
    assert_eq!(low_power(&mut t, "OB"), Step::Nothing);
    assert_eq!(low_power(&mut t, "FSD OB"), Step::Warn(3));
    assert_eq!(low_power(&mut t, "FSD OB"), Step::Warn(2));
    assert_eq!(low_power(&mut t, "OB"), Step::Clear, "withdrawn: the cancel still holds");
    assert_eq!(low_power(&mut t, "OB"), Step::Nothing);
}

#[test]
fn a_request_is_only_the_whole_word() {
    for status in ["FSD", "FSD OB LB", "OL FSD", "ALARM FSD OL"] {
        assert!(forced_shutdown(status), "{status}");
    }
    for status in ["", "OB LB", "FSDX", "XFSD", "fsd"] {
        assert!(!forced_shutdown(status), "{status}");
    }
}

#[test]
fn an_outdated_request_does_not_go_on() {
    let mut t = requested();
    t.outdate();
    assert_eq!(t.no_reading(&config(), 1), Step::Warn(3), "waits for a reading");
    assert_eq!(power(&mut t, "FSD OB"), Step::Clear, "there before, as at start-up");
    assert_eq!(power(&mut t, "FSD OB"), Step::Nothing);

    let mut t = requested();
    t.outdate();
    assert_eq!(low_power(&mut t, "FSD OB"), Step::Warn(2), "the values decide");
    assert_eq!(t.reason(), Some(Reason::Values));
}

#[test]
fn the_reasons_have_the_names_the_frontend_expects() {
    let names = [Reason::Values, Reason::ConnectionLost, Reason::ForcedShutdown]
        .map(|r| serde_json::to_string(&r).unwrap());
    assert_eq!(names, [r#""values""#, r#""connectionLost""#, r#""forcedShutdown""#]);
}

/// The server waits only a short time for this computer.
#[test]
fn a_requested_countdown_takes_five_seconds_at_most() {
    let with_delay = |timer_sec| ShutdownConfig { timer_sec, ..config() };
    let read = |t: &mut ShutdownTracker, charge: f64, status: &str, delay: u64| {
        t.reading(Some(charge), Some(600.0), status, &with_delay(delay), 1)
    };

    for (delay, expected) in [(3600, 5), (6, 5), (5, 5), (4, 4), (1, 1)] {
        let mut t = ready();
        assert_eq!(read(&mut t, 80.0, "FSD OB", delay), Step::Warn(expected), "{delay}");
    }
    let mut t = ready();
    for left in [5, 4, 3, 2, 1] {
        assert_eq!(read(&mut t, 80.0, "FSD OB", 60), Step::Warn(left));
    }
    assert_eq!(read(&mut t, 80.0, "FSD OB", 60), Step::Execute("Hibernate".into()));

    // It shortens a countdown that is running, but never makes it longer.
    let mut t = ready();
    assert_eq!(read(&mut t, 20.0, "OB", 60), Step::Warn(60), "the values: the whole delay");
    assert_eq!(read(&mut t, 20.0, "OB", 60), Step::Warn(59));
    assert_eq!(read(&mut t, 20.0, "FSD OB", 60), Step::Warn(5));
    assert_eq!(t.reason(), Some(Reason::ForcedShutdown));
    let mut t = ready();
    assert_eq!(read(&mut t, 20.0, "OB", 5), Step::Warn(5));
    assert_eq!(read(&mut t, 20.0, "OB", 5), Step::Warn(4));
    assert_eq!(read(&mut t, 20.0, "FSD OB", 5), Step::Warn(3));

    // A request from before a sleep does not shorten the countdown of the values.
    let mut t = ready();
    t.outdate();
    assert_eq!(read(&mut t, 20.0, "FSD OB", 60), Step::Warn(60));
    assert_eq!(read(&mut t, 20.0, "FSD OB", 60), Step::Warn(59));
}
