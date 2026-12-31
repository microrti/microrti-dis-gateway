//! What the federate counts of its dealings with the RTI, for the log and for tests.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Counters of the federate since the gateway started, whatever the number of sessions with the RTI.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct FederateStats {
    /// Commands waiting for the RTI now, the one being carried out included.
    pub waiting: u64,
    /// Synchronization points achieved.
    pub points_achieved: u64,
    /// Federation saves this federate was instructed to take part in and declined.
    pub saves_declined: u64,
    /// Federation restorations this federate was instructed to take part in and declined.
    pub restorations_declined: u64,
    /// Attempts to join refused because the federation execution was being saved or restored.
    pub joins_deferred: u64,
    /// Commands kept back while the federation execution was being saved or restored, and carried out after.
    pub deferred: u64,
    /// Interactions dropped because too many waited for the RTI.
    pub interactions_dropped: u64,
    /// Services the RTI refused, whose effect is lost.
    pub failed_services: u64,
    /// What was held until the type of its producer was known, and then dropped: on the RPR FOM 3.0 nothing of a
    /// federate goes to DIS before it is known not to be a gateway.
    pub held_dropped: u64,
}

impl fmt::Display for FederateStats {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "RTI: synchronization points achieved {}, saves declined {}, restorations declined {}, joins \
             deferred {}, commands deferred {}, interactions dropped {}, services failed {}, held for an unknown \
             producer and dropped {}",
            self.points_achieved,
            self.saves_declined,
            self.restorations_declined,
            self.joins_deferred,
            self.deferred,
            self.interactions_dropped,
            self.failed_services,
            self.held_dropped,
        )
    }
}

#[derive(Debug, Default)]
struct Counts {
    waiting: AtomicU64,
    points_achieved: AtomicU64,
    saves_declined: AtomicU64,
    restorations_declined: AtomicU64,
    joins_deferred: AtomicU64,
    deferred: AtomicU64,
    interactions_dropped: AtomicU64,
    failed_services: AtomicU64,
    held_dropped: AtomicU64,
}

/// The live counters behind [`FederateStats`]: a handle that can be cloned and read while the gateway runs.
#[derive(Clone, Debug, Default)]
pub struct FederateCounters(Arc<Counts>);

impl FederateCounters {
    /// The counters now.
    pub fn snapshot(&self) -> FederateStats {
        let read = |counter: &AtomicU64| counter.load(Ordering::SeqCst);
        let counts = &*self.0;
        FederateStats {
            waiting: read(&counts.waiting),
            points_achieved: read(&counts.points_achieved),
            saves_declined: read(&counts.saves_declined),
            restorations_declined: read(&counts.restorations_declined),
            joins_deferred: read(&counts.joins_deferred),
            deferred: read(&counts.deferred),
            interactions_dropped: read(&counts.interactions_dropped),
            failed_services: read(&counts.failed_services),
            held_dropped: read(&counts.held_dropped),
        }
    }

    pub(super) fn point_achieved(&self) {
        self.0.points_achieved.fetch_add(1, Ordering::SeqCst);
    }

    pub(super) fn save_declined(&self) {
        self.0.saves_declined.fetch_add(1, Ordering::SeqCst);
    }

    pub(super) fn restoration_declined(&self) {
        self.0.restorations_declined.fetch_add(1, Ordering::SeqCst);
    }

    pub(super) fn join_deferred(&self) {
        self.0.joins_deferred.fetch_add(1, Ordering::SeqCst);
    }

    pub(super) fn deferred(&self, commands: usize) {
        self.0.deferred.fetch_add(commands as u64, Ordering::SeqCst);
    }

    /// Counts a dropped interaction; how many there are now.
    pub(super) fn interaction_dropped(&self) -> u64 {
        self.0.interactions_dropped.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Counts a failed service; how many there are now.
    pub(super) fn service_failed(&self) -> u64 {
        self.0.failed_services.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub(super) fn held_dropped(&self, how_many: u64) {
        self.0.held_dropped.fetch_add(how_many, Ordering::SeqCst);
    }

    /// Counts a command handed over.
    pub(super) fn waits(&self) {
        self.0.waiting.fetch_add(1, Ordering::SeqCst);
    }

    /// Counts commands that wait no more: carried out, merged into another one or dropped.
    pub(super) fn settled(&self, commands: usize) {
        self.0.waiting.fetch_sub(commands as u64, Ordering::SeqCst);
    }
}
