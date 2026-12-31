//! DIS timestamps: the time past the hour in units of 3600 / 2^31 seconds, shifted left by one, with the
//! lowest bit telling an absolute (synchronized to UTC) time from a relative one (IEEE 1278.1, the
//! Timestamp record).
//!
//! The RPR FOM 3.0 wants a date (microseconds since 1970, SISO-STD-001-2025, 6.8.1) where DIS has a time past
//! the hour, and does not say how to find the hour: [`SimulatorClocks`] chooses it.

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Number of timestamp units in one hour.
const UNITS_PER_HOUR: f64 = 2_147_483_648.0; // 2^31

/// The timestamp of a moment of this machine's clock.
pub fn timestamp_at(time: SystemTime, absolute: bool) -> u32 {
    let since_epoch = time.duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO);
    let past_hour = (since_epoch.as_secs() % 3600) as f64 + f64::from(since_epoch.subsec_nanos()) * 1e-9;
    // Below 2^31 by construction: the time past the hour is below 3600 s.
    let units = ((past_hour / 3600.0) * UNITS_PER_HOUR).floor().min(UNITS_PER_HOUR - 1.0) as u32;
    (units << 1) | u32::from(absolute)
}

/// The time past the hour a timestamp gives, and whether it is absolute.
pub fn past_the_hour(timestamp: u32) -> (Duration, bool) {
    let units = f64::from(timestamp >> 1);
    (Duration::from_secs_f64(units / UNITS_PER_HOUR * 3600.0), timestamp & 1 == 1)
}

/// Microseconds in one hour.
const HOUR: i64 = 3_600_000_000;

/// How far from the clock of the gateway the time of a simulator may go before the hour is chosen again:
/// more than half an hour, so that a clock half an hour away does not go back and forth.
const FARTHEST: i64 = HOUR / 4 * 3;

/// How many simulators [`SimulatorClocks`] remembers.
const MAX_SIMULATORS: usize = 4096;

/// A moment of this machine's clock in microseconds since 1970-01-01T00:00:00Z.
pub fn microseconds(time: SystemTime) -> i64 {
    let since_epoch = time.duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO);
    i64::try_from(since_epoch.as_micros()).unwrap_or(i64::MAX)
}

/// The moment nearest to `expected` that a timestamp may stand for, both in microseconds since
/// 1970-01-01T00:00:00Z: a timestamp gives the time past the hour, and not the hour.
///
/// To the nearest microsecond, less than the unit of a timestamp (1.68): [`timestamp_of`] gives back the same
/// timestamp.
pub fn moment_near(timestamp: u32, expected: i64) -> i64 {
    // At most 2^31 times an hour, below 2^63.
    let past_hour = (i64::from(timestamp >> 1) * HOUR + (1 << 30)) >> 31;
    let ahead = (past_hour - expected.rem_euclid(HOUR)).rem_euclid(HOUR);
    expected.saturating_add(if ahead > HOUR / 2 { ahead - HOUR } else { ahead })
}

/// The timestamp of a moment in microseconds since 1970-01-01T00:00:00Z.
pub fn timestamp_of(moment: i64, absolute: bool) -> u32 {
    // Below 2^31, even for the last microsecond of the hour, which is more than half a unit from the end.
    let units = ((moment.rem_euclid(HOUR) << 31) + HOUR / 2) / HOUR;
    ((units as u32) << 1) | u32::from(absolute)
}

/// The dates of the PDUs, simulator by simulator (a site and an application).
///
/// The first PDU of a simulator is given the hour nearest to the clock of the gateway. The clock of a
/// simulator may have nothing to do with it (relative timestamps), and be half an hour away: choosing again
/// for each PDU, the least delay on the network would change the hour, and the time between two PDUs, which
/// dead reckoning needs, would be wrong by an hour. So the next PDUs keep the distance between the two clocks,
/// as long as it stays below three quarters of an hour (a clock that drifts, or that does not run).
#[derive(Debug, Default)]
pub struct SimulatorClocks {
    simulators: BTreeMap<(u16, u16), Clock>,
    hours_chosen_again: u64,
}

/// What is known of the clock of a simulator.
#[derive(Clone, Copy, Debug)]
struct Clock {
    /// How far ahead of the clock of the gateway, microseconds.
    ahead: i64,
    /// Whether its timestamps are absolute.
    absolute: bool,
    /// When it was last heard, by the clock of the gateway.
    heard: i64,
}

impl SimulatorClocks {
    /// The moment of a PDU received at `now`, in microseconds since 1970-01-01T00:00:00Z.
    pub fn moment(&mut self, site: u16, application: u16, timestamp: u32, now: SystemTime) -> i64 {
        let now = microseconds(now);
        let absolute = timestamp & 1 == 1;
        let simulator = (site, application);
        let known = self.simulators.get(&simulator).filter(|clock| clock.absolute == absolute);
        let kept = known.map(|clock| moment_near(timestamp, now.saturating_add(clock.ahead)));
        let moment = match kept {
            Some(moment) if moment.saturating_sub(now).saturating_abs() <= FARTHEST => moment,
            Some(_) => {
                self.hours_chosen_again += 1;
                moment_near(timestamp, now)
            }
            None => moment_near(timestamp, now),
        };
        if self.simulators.len() >= MAX_SIMULATORS && !self.simulators.contains_key(&simulator) {
            let oldest =
                self.simulators.iter().min_by_key(|(_, clock)| clock.heard).map(|(oldest, _)| *oldest);
            oldest.and_then(|oldest| self.simulators.remove(&oldest));
        }
        self.simulators.insert(simulator, Clock { ahead: moment.saturating_sub(now), absolute, heard: now });
        moment
    }

    /// How many times a simulator was too far from the clock of the gateway, and given the nearest hour again.
    pub fn hours_chosen_again(&self) -> u64 {
        self.hours_chosen_again
    }

    /// How many simulators are remembered.
    pub fn len(&self) -> usize {
        self.simulators.len()
    }

    /// Whether no simulator was heard.
    pub fn is_empty(&self) -> bool {
        self.simulators.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_past_the_hour_survives_a_round_trip() {
        let time = UNIX_EPOCH + Duration::from_secs(10 * 3600 + 1800) + Duration::from_millis(250);
        let relative = timestamp_at(time, false);
        assert_eq!(relative & 1, 0);
        let (past, absolute) = past_the_hour(relative);
        assert!(!absolute);
        assert!((past.as_secs_f64() - 1800.25).abs() < 1e-5, "{past:?}");
        assert_eq!(timestamp_at(time, true) & 1, 1);
    }

    #[test]
    fn the_last_instant_of_the_hour_stays_in_range() {
        let time = UNIX_EPOCH + Duration::from_secs(3599) + Duration::from_nanos(999_999_999);
        let (past, _) = past_the_hour(timestamp_at(time, false));
        assert!(past < Duration::from_secs(3600));
    }
}
