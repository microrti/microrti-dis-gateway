//! The dates of the RPR FOM 3.0 against those another program calculated: `data/rpr-fom-3.0-times.txt` comes
//! from a script that uses the `datetime` and `fractions` modules of Python, and shares nothing with this
//! crate.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use microrti_dis_gateway::dis::timestamp::{
    SimulatorClocks, microseconds, moment_near, past_the_hour, timestamp_at, timestamp_of,
};
use microrti_dis_gateway::rpr::v3::tag::UserTag;

const HOUR: i64 = 3_600_000_000;

/// The microseconds since 1970 of `2026-12-30T22:15:00.000001+00:00`. The days are counted the slow way, year
/// by year and month by month.
fn date(text: &str) -> i64 {
    let text = text.strip_suffix("+00:00").expect("UTC");
    let (day, time) = text.split_once('T').expect("a date and a time");
    let number = |text: &str| text.parse::<i64>().expect("a number");
    let day: Vec<i64> = day.split('-').map(number).collect();
    let leap = |year: i64| year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let mut days: i64 = (1970..day[0]).map(|year| if leap(year) { 366 } else { 365 }).sum();
    let february = if leap(day[0]) { 29 } else { 28 };
    let months = [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    days += months.iter().take(day[1] as usize - 1).sum::<i64>() + day[2] - 1;
    let (time, fraction) = time.split_once('.').unwrap_or((time, "0"));
    let seconds = time.split(':').map(number).fold(0, |total, part| total * 60 + part);
    let fraction = number(&format!("{fraction:0<6}"));
    (days * 86400 + seconds) * 1_000_000 + fraction
}

fn clock(moment: i64) -> SystemTime {
    UNIX_EPOCH + Duration::from_micros(moment.try_into().expect("after 1970"))
}

/// The lines of the file that start with `kind`, cut into words, without that first word.
fn lines(kind: &str) -> Vec<Vec<&'static str>> {
    include_str!("data/rpr-fom-3.0-times.txt")
        .lines()
        .map(|line| line.split(' ').collect::<Vec<_>>())
        .filter(|words| words[0] == kind)
        .map(|words| words[1..].to_vec())
        .collect()
}

#[test]
fn dates_become_timestamps_and_timestamps_dates() {
    let dates = lines("date");
    assert_eq!(dates.len(), 28);
    for words in dates {
        let (moment, timestamp): (i64, u32) = (date(words[0]), words[1].parse().unwrap());
        let carried: i64 = words[2].parse().unwrap();
        let absolute = timestamp & 1 == 1;
        assert_eq!(microseconds(clock(moment)), moment);
        assert_eq!(timestamp_of(moment, absolute), timestamp, "{words:?}");
        assert_eq!(moment_near(timestamp, moment), carried, "{words:?}");
        assert_eq!(timestamp_of(carried, absolute), timestamp, "{words:?}: there and back");
    }
}

#[test]
fn the_first_pdu_of_a_simulator_is_given_the_hour_nearest_to_the_clock_of_the_gateway() {
    let firsts = lines("near");
    assert_eq!(firsts.len(), 30);
    let mut other_hours = 0;
    for words in firsts {
        let (now, timestamp): (i64, u32) = (date(words[0]), words[1].parse().unwrap());
        let expected: i64 = words[2].parse().unwrap();
        assert_eq!(SimulatorClocks::default().moment(1, 1, timestamp, clock(now)), expected, "{words:?}");
        other_hours += u32::from(expected.div_euclid(HOUR) != now.div_euclid(HOUR));
    }
    assert!(other_hours >= 10, "dates in the hour before or after: {other_hours}");
}

/// Five simulators of 200 PDUs each, on the hour, half an hour away, too fast and too slow, with delays: the
/// time between two PDUs is always the one of the simulator, which the nearest hour alone does not give.
#[test]
fn the_time_between_two_pdus_is_that_of_the_simulator() {
    let mut clocks = SimulatorClocks::default();
    let mut simulator = 0;
    let mut without_memory = [0; 6];
    for line in include_str!("data/rpr-fom-3.0-times.txt").lines() {
        let words: Vec<&str> = line.split(' ').collect();
        match words[0] {
            "simulator" => simulator += 1,
            "pdu" => {
                let (now, timestamp): (i64, u32) = (date(words[2]), words[3].parse().unwrap());
                let expected: i64 = words[4].parse().unwrap();
                let moment = clocks.moment(7, simulator, timestamp, clock(now));
                assert_eq!(moment, expected, "simulator {simulator}: {line}");
                without_memory[usize::from(simulator)] += u32::from(moment_near(timestamp, now) != expected);
            }
            _ => {}
        }
    }
    assert_eq!(clocks.len(), 5);
    assert_eq!(without_memory[1], 0, "the simulator on the hour");
    assert!(without_memory[2..].iter().all(|wrong| *wrong > 50), "wrong by an hour: {without_memory:?}");
}

/// Simulators that send at the same time do not disturb one another.
#[test]
fn each_simulator_has_its_own_clock() {
    let now = 1_798_000_000 * 1_000_000;
    let mut clocks = SimulatorClocks::default();
    let ahead = |minutes: i64| minutes * 60_000_000;
    // Ahead by 29 and behind by 29 minutes, then a little farther than half an hour.
    for (site, application, first, then) in [(1, 1, 29, 31), (1, 2, -29, -31), (2, 1, 0, 0)] {
        for minutes in [first, then] {
            let timestamp = timestamp_of(now + ahead(minutes), false);
            let moment = clocks.moment(site, application, timestamp, clock(now));
            assert!((moment - now - ahead(minutes)).abs() <= 1, "{site}.{application}: {minutes} minutes");
        }
    }
}

#[test]
fn a_simulator_too_far_from_the_clock_is_given_the_nearest_hour_again() {
    let mut now = 1_798_000_000 * 1_000_000;
    let mut clocks = SimulatorClocks::default();
    // A timestamp that never changes, which some simulators send: the date must not stay behind.
    let mut farthest = 0;
    for _ in 0..600 {
        let moment = clocks.moment(1, 1, 0, clock(now));
        assert_eq!(moment.rem_euclid(HOUR), 0);
        farthest = farthest.max((moment - now).abs());
        now += 60_000_000;
    }
    assert!((HOUR / 2..=HOUR / 4 * 3).contains(&farthest), "{farthest}");

    // The clock of the gateway was wrong by years, and is corrected: the dates follow at once.
    let years = 3 * 365 * 24 * HOUR;
    let timestamp = timestamp_of(now, false);
    assert!((clocks.moment(2, 2, timestamp, clock(now - years)) - (now - years)).abs() <= 1);
    assert!((clocks.moment(2, 2, timestamp, clock(now)) - now).abs() <= 1);
}

#[test]
fn a_clock_that_becomes_absolute_is_compared_again() {
    let now = 1_798_000_000 * 1_000_000 + 45 * 60_000_000;
    let mut clocks = SimulatorClocks::default();
    // A relative clock goes from 29 to 31 minutes ahead; the first absolute timestamp, the same but for its lowest
    // bit, is that of a clock not known yet, for which 29 minutes behind is nearer.
    clocks.moment(1, 1, timestamp_of(now + 29 * 60_000_000, false), clock(now));
    let same = clocks.moment(1, 1, timestamp_of(now + 31 * 60_000_000, false), clock(now));
    assert!((same - now - 31 * 60_000_000).abs() <= 1, "the same clock");
    let absolute = clocks.moment(1, 1, timestamp_of(now + 31 * 60_000_000, true), clock(now));
    assert!((absolute - now + 29 * 60_000_000).abs() <= 1, "another clock, 29 minutes behind");
}

#[test]
fn the_simulators_remembered_are_the_last_heard() {
    let now = 1_798_000_000 * 1_000_000;
    let mut clocks = SimulatorClocks::default();
    assert!(clocks.is_empty());
    let at = |minutes: i64| timestamp_of(now + minutes * 60_000_000, false);
    // 29 minutes ahead, one after the other, the first one heard again in the end.
    for simulator in 0..4096 {
        clocks.moment(simulator, 0, at(29), clock(now + i64::from(simulator)));
    }
    clocks.moment(0, 0, at(29), clock(now + 5000));
    assert_eq!(clocks.len(), 4096);
    clocks.moment(9999, 0, at(29), clock(now + 5001));
    assert_eq!(clocks.len(), 4096, "one was forgotten");
    // Those still known keep their distance past the half hour; the one forgotten is taken for a new one.
    let mut ahead = |simulator| clocks.moment(simulator, 0, at(31), clock(now)) > now;
    assert!(ahead(0), "heard again");
    assert!(ahead(2));
    assert!(ahead(4095));
    assert!(!ahead(1), "the one not heard for the longest time");
}

/// DIS to the RPR FOM 3.0 and back, for every kind of timestamp: the same 32 bits.
#[test]
fn a_timestamp_comes_back_as_it_was() {
    let mut clocks = SimulatorClocks::default();
    let mut number: u32 = 1;
    let edges = [0, 1, 2, 3, u32::MAX, u32::MAX - 1, u32::MAX / 2, u32::MAX / 2 + 1];
    let spread = (0..200_000).map(|_| {
        number = number.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        number
    });
    for (minute, timestamp) in edges.into_iter().chain(spread).enumerate() {
        let now = UNIX_EPOCH + Duration::from_secs(1_798_000_000 + 60 * minute as u64);
        let moment = clocks.moment(3, 4, timestamp, now);
        let tag = UserTag { timestamp: moment, is_absolute: timestamp & 1 == 1 };
        let read = UserTag::read(&tag.to_bytes()).expect("a tag");
        assert_eq!(timestamp_of(read.timestamp, read.is_absolute), timestamp);
        assert!((moment - microseconds(now)).abs() <= HOUR / 4 * 3);
    }
}

/// The dates of a federation are what it says: before 1970, or as far as the datatype goes.
#[test]
fn any_date_has_a_timestamp() {
    let quarter = |moment| past_the_hour(timestamp_of(moment, false)).0.as_secs_f64();
    assert_eq!(quarter(HOUR / 4), 900.0);
    assert_eq!(quarter(-HOUR / 4), 2700.0, "a quarter of an hour before 1970");
    for moment in [i64::MIN, i64::MIN + 1, -1, 0, i64::MAX - 1, i64::MAX] {
        for expected in [i64::MIN, -1, 0, i64::MAX] {
            let near = moment_near(timestamp_of(moment, true), expected);
            assert!(near.abs_diff(expected) <= HOUR as u64 / 2, "{moment} near {expected}: {near}");
        }
    }
}

/// The clock of the gateway gives the same timestamp both ways, to the unit.
#[test]
fn the_two_ways_to_a_timestamp_agree() {
    for micros in [0, 1, 250_000, 1_799_999_999, 3_599_999_999] {
        let now = clock(1_798_000_000_000_000 / HOUR * HOUR + micros);
        let (direct, through) = (timestamp_at(now, false), timestamp_of(microseconds(now), false));
        assert!((direct >> 1).abs_diff(through >> 1) <= 1, "{micros}: {direct} and {through}");
    }
}

#[test]
fn a_tag_is_the_one_of_the_vectors() {
    let vectors = crate::rpr_fom_3::vectors();
    for (name, tag) in [
        ("tag.absolute", UserTag { timestamp: 1_767_128_400_123_456, is_absolute: true }),
        ("tag.relative", UserTag { timestamp: -2, is_absolute: false }),
    ] {
        let (datatype, octets) = &vectors[name];
        assert_eq!(*datatype, "RPRUserDefinedTag");
        assert_eq!(tag.to_bytes().as_ref(), octets, "{name}");
        assert_eq!(UserTag::read(octets), Some(tag), "{name}");
    }
}
