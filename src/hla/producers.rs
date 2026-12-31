//! Who produced what the federation says: the second defence against loops on the RPR FOM 3.0, whose user-supplied
//! tag has no room for the mark of version 2.0.
//!
//! What a federate of a gateway's type produces never goes to DIS. The type of a federate comes from the Management
//! Object Model, which may say it after the federate has spoken: until then nothing of it goes to DIS. Its
//! attribute values are held, the latest of each winning, and its interactions, the oldest giving way; what is held
//! and then dropped is counted.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::{Duration, Instant};

use microrti_client::{Bytes, FederateHandle, ObjectInstanceHandle};

use crate::bridge::HlaEvent;
use crate::rpr::{AttributeValues, InteractionClass, ParameterValues};

/// How long an interaction may wait for the type of its producer: an older one is no news any more.
const PATIENCE: Duration = Duration::from_secs(5);

/// How many interactions of one producer of unknown type are held.
const CAPACITY: usize = 256;

/// The events to hand on, and how many held ones were dropped.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Release {
    pub events: Vec<HlaEvent>,
    pub dropped: u64,
}

impl Release {
    fn of(event: HlaEvent) -> Self {
        Release { events: vec![event], dropped: 0 }
    }
}

/// What a federate of unknown type has said.
#[derive(Debug)]
struct Held {
    since: Instant,
    reflected: Vec<(ObjectInstanceHandle, AttributeValues, Bytes)>,
    received: VecDeque<(Instant, InteractionClass, ParameterValues, Bytes)>,
    warned: bool,
}

impl Held {
    fn len(&self) -> u64 {
        (self.reflected.len() + self.received.len()) as u64
    }
}

/// What is known of the producers.
#[derive(Debug)]
pub(super) struct Producers {
    /// The federate types of gateways.
    gateways: BTreeSet<String>,
    /// The federates whose type is known: whether it is that of a gateway.
    known: BTreeMap<FederateHandle, bool>,
    held: BTreeMap<FederateHandle, Held>,
    /// Who discovered objects of unknown producers belong to.
    discovered: BTreeMap<ObjectInstanceHandle, FederateHandle>,
}

impl Producers {
    pub fn new(gateways: BTreeSet<String>) -> Self {
        Producers { gateways, known: BTreeMap::new(), held: BTreeMap::new(), discovered: BTreeMap::new() }
    }

    fn held(&mut self, producer: FederateHandle, now: Instant) -> &mut Held {
        let held = self.held.entry(producer).or_insert_with(|| Held {
            since: now,
            reflected: Vec::new(),
            received: VecDeque::new(),
            warned: false,
        });
        if !held.warned && now.saturating_duration_since(held.since) > PATIENCE {
            held.warned = true;
            tracing::warn!(
                "the Management Object Model does not say the type of a federate: nothing of what it produces \
                 goes to DIS (it may be a gateway)"
            );
        }
        held
    }

    /// An object was discovered, which the core has been told of.
    pub fn discovered(&mut self, object: &ObjectInstanceHandle, producer: &FederateHandle) -> Release {
        match self.known.get(producer) {
            Some(true) => Release::of(HlaEvent::OtherGateway { object: Some(object.clone()) }),
            Some(false) => Release::default(),
            None => {
                self.discovered.insert(object.clone(), producer.clone());
                Release::default()
            }
        }
    }

    pub fn reflected(
        &mut self,
        producer: &FederateHandle,
        object: ObjectInstanceHandle,
        values: AttributeValues,
        tag: Bytes,
        now: Instant,
    ) -> Release {
        match self.known.get(producer) {
            Some(true) => Release::of(HlaEvent::OtherGateway { object: Some(object) }),
            Some(false) => Release::of(HlaEvent::Reflected { object, values, tag }),
            None => {
                let held = self.held(producer.clone(), now);
                match held.reflected.iter_mut().find(|(known, ..)| *known == object) {
                    Some((_, known, last)) => {
                        known.extend(values);
                        *last = tag;
                    }
                    None => held.reflected.push((object, values, tag)),
                }
                Release::default()
            }
        }
    }

    pub fn received(
        &mut self,
        producer: &FederateHandle,
        class: InteractionClass,
        values: ParameterValues,
        tag: Bytes,
        now: Instant,
    ) -> Release {
        match self.known.get(producer) {
            Some(true) => Release::of(HlaEvent::OtherGateway { object: None }),
            Some(false) => Release::of(HlaEvent::Received { class, values, tag }),
            None => {
                let held = self.held(producer.clone(), now);
                held.received.push_back((now, class, values, tag));
                // Those nobody would take any more, and the oldest when there is no room.
                let mut dropped = 0;
                while held.received.len() > CAPACITY
                    || held
                        .received
                        .front()
                        .is_some_and(|(since, ..)| now.saturating_duration_since(*since) > PATIENCE)
                {
                    held.received.pop_front();
                    dropped += 1;
                }
                Release { events: Vec::new(), dropped }
            }
        }
    }

    /// An object is gone: what was held of it has no object any more.
    pub fn removed(&mut self, object: &ObjectInstanceHandle) -> Release {
        let mut dropped = 0;
        for held in self.held.values_mut() {
            let before = held.reflected.len();
            held.reflected.retain(|(known, ..)| known != object);
            dropped += (before - held.reflected.len()) as u64;
        }
        self.discovered.remove(object);
        Release { events: Vec::new(), dropped }
    }

    /// The Management Object Model says the type of a federate.
    pub fn learned(&mut self, federate: FederateHandle, federate_type: &str, now: Instant) -> Release {
        let gateway = self.gateways.contains(federate_type);
        self.known.insert(federate.clone(), gateway);
        let mut release = Release::default();
        let theirs: Vec<ObjectInstanceHandle> = self
            .discovered
            .iter()
            .filter(|(_, producer)| **producer == federate)
            .map(|(object, _)| object.clone())
            .collect();
        for object in theirs {
            self.discovered.remove(&object);
            if gateway {
                release.events.push(HlaEvent::OtherGateway { object: Some(object) });
            }
        }
        let Some(held) = self.held.remove(&federate) else { return release };
        if gateway {
            release.dropped = held.len();
            let interactions = held.received.iter().map(|_| HlaEvent::OtherGateway { object: None });
            release.events.extend(interactions);
            return release;
        }
        for (object, values, tag) in held.reflected {
            release.events.push(HlaEvent::Reflected { object, values, tag });
        }
        for (since, class, values, tag) in held.received {
            if now.saturating_duration_since(since) > PATIENCE {
                release.dropped += 1;
            } else {
                release.events.push(HlaEvent::Received { class, values, tag });
            }
        }
        release
    }

    /// A federate left before the Management Object Model said its type.
    pub fn left(&mut self, federate: &FederateHandle) -> Release {
        let dropped = self.held.remove(federate).map_or(0, |held| held.len());
        self.discovered.retain(|_, producer| producer != federate);
        Release { events: Vec::new(), dropped }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn federate(number: u8) -> FederateHandle {
        FederateHandle::from_encoded(vec![number])
    }

    fn object(number: u8) -> ObjectInstanceHandle {
        ObjectInstanceHandle::from_encoded(vec![number])
    }

    fn producers() -> Producers {
        Producers::new(BTreeSet::from(["gateway".to_owned()]))
    }

    fn values(name: &str, value: u8) -> AttributeValues {
        let attribute = if name == "Spatial" { crate::rpr::attr::SPATIAL } else { crate::rpr::attr::MARKING };
        AttributeValues::from([(attribute, Bytes::from(vec![value]))])
    }

    fn say(producers: &mut Producers, who: u8, at: Instant) -> Release {
        let class = InteractionClass::WeaponFire;
        producers.received(&federate(who), class, ParameterValues::new(), Bytes::from(vec![who]), at)
    }

    fn said(who: u8) -> HlaEvent {
        let class = InteractionClass::WeaponFire;
        HlaEvent::Received { class, values: ParameterValues::new(), tag: Bytes::from(vec![who]) }
    }

    fn reflected(number: u8, values: AttributeValues, tag: u8) -> HlaEvent {
        HlaEvent::Reflected { object: object(number), values, tag: Bytes::from(vec![tag]) }
    }

    fn other(number: u8) -> HlaEvent {
        HlaEvent::OtherGateway { object: Some(object(number)) }
    }

    #[test]
    fn what_an_unknown_producer_says_waits_and_is_handed_on_once_it_is_a_simulator() {
        let (mut p, at) = (producers(), Instant::now());
        assert_eq!(p.discovered(&object(1), &federate(1)), Release::default());
        for (value, tag, name) in [(1, 1, "Spatial"), (2, 2, "Marking"), (3, 3, "Spatial")] {
            let release =
                p.reflected(&federate(1), object(1), values(name, value), Bytes::from(vec![tag]), at);
            assert_eq!(release, Release::default());
        }
        assert_eq!(say(&mut p, 1, at), Release::default());
        let release = p.learned(federate(1), "simulator", at);
        let mut merged = values("Spatial", 3);
        merged.extend(values("Marking", 2));
        assert_eq!(release, Release { events: vec![reflected(1, merged, 3), said(1)], dropped: 0 });
        // Now known, it is heard at once.
        assert_eq!(say(&mut p, 1, at), Release::of(said(1)));
        let release = p.reflected(&federate(1), object(1), values("Marking", 4), Bytes::from(vec![4]), at);
        assert_eq!(release, Release::of(reflected(1, values("Marking", 4), 4)));
    }

    #[test]
    fn what_a_gateway_says_never_goes_on_and_what_was_held_is_counted() {
        let (mut p, at) = (producers(), Instant::now());
        p.discovered(&object(1), &federate(1));
        p.discovered(&object(2), &federate(2));
        p.reflected(&federate(1), object(1), values("Spatial", 1), Bytes::new(), at);
        say(&mut p, 1, at);
        let release = p.learned(federate(1), "gateway", at);
        let interaction = HlaEvent::OtherGateway { object: None };
        assert_eq!(release, Release { events: vec![other(1), interaction.clone()], dropped: 2 });
        assert_eq!(say(&mut p, 1, at), Release::of(interaction));
        assert_eq!(p.discovered(&object(3), &federate(1)), Release::of(other(3)));
        let release = p.reflected(&federate(1), object(3), values("Spatial", 1), Bytes::new(), at);
        assert_eq!(release, Release::of(other(3)));
    }

    #[test]
    fn what_is_held_too_long_too_much_or_for_nothing_is_dropped_and_counted() {
        let (mut p, at) = (producers(), Instant::now());
        // Older than the patience: dropped when the type is learned, the newer one handed on.
        say(&mut p, 1, at);
        say(&mut p, 1, at + PATIENCE);
        let release = p.learned(federate(1), "simulator", at + PATIENCE + Duration::from_millis(1));
        assert_eq!(release, Release { events: vec![said(1)], dropped: 1 });
        // Or dropped as soon as something else of the same producer is held.
        say(&mut p, 4, at);
        assert_eq!(say(&mut p, 4, at + PATIENCE).dropped, 0);
        assert_eq!(say(&mut p, 4, at + PATIENCE + Duration::from_millis(1)).dropped, 1);
        // More than there is room for: the oldest goes.
        let dropped: u64 = (0..CAPACITY + 3).map(|_| say(&mut p, 2, at).dropped).sum();
        assert_eq!(dropped, 3);
        assert_eq!(p.learned(federate(2), "simulator", at).events.len(), CAPACITY);
        // The object removed, or the federate gone.
        p.reflected(&federate(3), object(3), values("Spatial", 1), Bytes::new(), at);
        p.reflected(&federate(3), object(4), values("Spatial", 1), Bytes::new(), at);
        say(&mut p, 3, at);
        assert_eq!(p.removed(&object(3)).dropped, 1);
        assert_eq!(p.left(&federate(3)).dropped, 2);
        assert_eq!(p.learned(federate(3), "simulator", at), Release::default());
    }
}
