//! The entities on the RPR FOM 3.0: the core alone, against values calculated by another program
//! (`data/rpr-fom-3.0-entities.txt`, `data/rpr-fom-3.0-motion.txt`).

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::time::{Duration, Instant, SystemTime};

use microrti_client::{Bytes, ObjectInstanceHandle};
use microrti_dis_gateway::bridge::{Bridge, BridgeConfig, HlaCommand, HlaEvent, Moment, ObjectKey, Output};
use microrti_dis_gateway::dis::appearance::{DEACTIVATED, FROZEN};
use microrti_dis_gateway::dis::frame::{PduHeader, SplitOptions, split};
use microrti_dis_gateway::dis::legacy::{AppearanceLayout, Legacy, SenderProfile};
use microrti_dis_gateway::dis::mapping::v3::Loss;
use microrti_dis_gateway::dis::pdu::{self, Body, EntityState, EntityStateUpdate, Marking, Transmitter};
use microrti_dis_gateway::dis::timestamp::{microseconds, timestamp_at};
use microrti_dis_gateway::dis::wire::{
    EntityId, EntityType, Orientation, VariableParameter, Vec3f32, Vec3f64,
};
use microrti_dis_gateway::geo::{
    DeadReckoning, EulerAngles, KinematicState, Vector3, extrapolate_in_body_axes,
};
use microrti_dis_gateway::rpr::RprVersion::{V2, V3};
use microrti_dis_gateway::rpr::encoding::{from_bytes, to_bytes};
use microrti_dis_gateway::rpr::names::attributes_of;
use microrti_dis_gateway::rpr::v3::appearance::{States, join, split as split_states};
use microrti_dis_gateway::rpr::v3::datatypes::{OtherParameters, SpatialVariant};
use microrti_dis_gateway::rpr::v3::names::attr as attr_3;
use microrti_dis_gateway::rpr::v3::parameters::{Layout, VariableParameter as Parameter};
use microrti_dis_gateway::rpr::v3::tag::UserTag;
use microrti_dis_gateway::rpr::{AttributeName, AttributeValues, EntityAttributes, ObjectClass, attr, v3};

use crate::common::{encode, ground_vehicle};
use crate::reference::Numbers;

const ENTITIES: &str = include_str!("data/rpr-fom-3.0-entities.txt");
const MOTION: &str = include_str!("data/rpr-fom-3.0-motion.txt");

pub fn octets(hex: &str) -> Vec<u8> {
    let hex = if hex == "-" { "" } else { hex };
    assert!(hex.len().is_multiple_of(2), "{hex}");
    let octet = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).expect("hexadecimal");
    (0..hex.len()).step_by(2).map(octet).collect()
}

fn class(name: &str) -> ObjectClass {
    let known = ObjectClass::all(V3).iter().find(|class| class.short_name() == name || class.name() == name);
    *known.unwrap_or_else(|| panic!("no class {name}"))
}

fn source() -> SocketAddr {
    "192.0.2.1:3000".parse().expect("an address")
}

/// Ten minutes past an hour.
pub fn start() -> Moment {
    Moment { now: Instant::now(), wall: SystemTime::UNIX_EPOCH + Duration::from_secs(1_798_000_200) }
}

pub fn connected(config: BridgeConfig, at: Moment) -> Bridge {
    let mut bridge = Bridge::new(config);
    bridge.hla_connected(V3, at);
    bridge
}

pub fn bridge() -> Bridge {
    connected(BridgeConfig::default(), start())
}

pub fn handle(number: u8) -> ObjectInstanceHandle {
    ObjectInstanceHandle::from_encoded(vec![0, 0, 0, number])
}

fn commands(bridge: &mut Bridge) -> Vec<HlaCommand> {
    let outputs = bridge.drain().into_iter();
    outputs
        .filter_map(|output| match output {
            Output::Hla(command) => Some(command),
            Output::Dis(_) => None,
        })
        .collect()
}

/// The Entity States sent, with their headers.
pub fn entity_states(bridge: &mut Bridge) -> Vec<(PduHeader, EntityState)> {
    let outputs = bridge.drain().into_iter();
    outputs
        .filter_map(|output| match output {
            Output::Dis(octets) => {
                let cut = split(&octets, &SplitOptions::default());
                match pdu::decode(&cut.frames[0]).ok().flatten()?.body {
                    Body::EntityState(state) => Some((cut.frames[0].header, state)),
                    _ => None,
                }
            }
            Output::Hla(_) => None,
        })
        .collect()
}

pub fn hear(bridge: &mut Bridge, state: &EntityState, at: Moment) -> Vec<HlaCommand> {
    hear_at(bridge, state, timestamp_at(at.wall, true), at)
}

fn hear_at(bridge: &mut Bridge, state: &EntityState, timestamp: u32, at: Moment) -> Vec<HlaCommand> {
    let mut pdu = encode(&Body::EntityState(state.clone()), 7, 1);
    pdu[4..8].copy_from_slice(&timestamp.to_be_bytes());
    bridge.on_datagram(&pdu, source(), at);
    commands(bridge)
}

pub fn discover(
    bridge: &mut Bridge,
    number: u8,
    class: ObjectClass,
    values: &AttributeValues,
    tag: Bytes,
    at: Moment,
) {
    let object = handle(number);
    bridge.on_hla(HlaEvent::Discovered { object: object.clone(), class, name: format!("hla-{number}") }, at);
    bridge.on_hla(HlaEvent::Reflected { object, values: values.clone(), tag }, at);
}

/// The values of an entity made by the gateway from an Entity State, to be sent as those of another federate.
fn values_of(state: &EntityState) -> (ObjectClass, AttributeValues) {
    match &hear(&mut bridge(), state, start())[..] {
        [HlaCommand::Register { class, values, .. }] => (*class, values.clone()),
        other => panic!("{other:?}"),
    }
}

pub fn entity(kind: u8, domain: u8, number: u16) -> EntityState {
    EntityState {
        entity_type: EntityType { kind, domain, country: 225, category: 1, ..EntityType::default() },
        ..ground_vehicle(EntityId::new(1, 2, number))
    }
}

#[test]
fn the_appearance_of_each_class_has_the_values_of_the_other_program() {
    let word = |hex: &str| u32::from_str_radix(hex, 16).expect("32 bits");
    let (mut lines, mut seen) = (0, std::collections::BTreeSet::new());
    for line in ENTITIES.lines() {
        let words: Vec<&str> = line.split(' ').collect();
        let (name, domain, appearance, capabilities, expected) = match words[..] {
            ["default", class, domain, appearance, capabilities] => {
                (class, domain, appearance, capabilities, None)
            }
            ["appearance", class, domain, appearance, capabilities, values, ..] => {
                (class, domain, appearance, capabilities, Some(octets(values)))
            }
            _ => continue,
        };
        let (class, domain) = (class(name), domain.parse().expect("a domain"));
        let states = States { appearance: word(appearance), capabilities: word(capabilities) };
        let Some(expected) = expected else {
            assert_eq!(join(class, domain, &BTreeMap::new()), states, "{line}");
            continue;
        };
        let values = split_states(class, domain, states);
        let by_name: BTreeMap<&str, u8> = values.iter().map(|(name, value)| (name.name, *value)).collect();
        assert_eq!(by_name.values().copied().collect::<Vec<u8>>(), expected, "{line}");
        let back = States { appearance: word(words[6]), capabilities: word(words[7]) };
        assert_eq!(join(class, domain, &values), back, "{line}");
        seen.extend(values.into_keys());
        lines += 1;
    }
    assert_eq!((lines, seen.len()), (231, 239), "lines, attributes");
}

/// An entity of the file.
#[derive(Default)]
struct Witness<'a> {
    class: &'a str,
    dis: Vec<u8>,
    tag: Vec<u8>,
    values: BTreeMap<&'a str, Vec<u8>>,
    /// The attributes of the appearance, in the order of their names.
    appearance: Vec<u8>,
    back: Vec<u8>,
}

fn witnesses() -> (Moment, Vec<Witness<'static>>) {
    let (mut wall, mut entities) = (SystemTime::UNIX_EPOCH, Vec::<Witness<'static>>::new());
    for line in ENTITIES.lines() {
        let words: Vec<&str> = line.trim_start().split(' ').collect();
        match (&words[..], entities.last_mut()) {
            (["now", microseconds], _) => {
                wall += Duration::from_micros(microseconds.parse().expect("a time"))
            }
            (["entity", class, _], _) => entities.push(Witness { class, ..Witness::default() }),
            (["dis", pdu], Some(entity)) => entity.dis = octets(pdu),
            (["tag", tag], Some(entity)) => entity.tag = octets(tag),
            (["value", name, value], Some(entity)) => {
                entity.values.insert(name, octets(value));
            }
            (["appearance", values], Some(entity)) => entity.appearance = octets(values),
            (["back", pdu], Some(entity)) => entity.back = octets(pdu),
            _ => {}
        }
    }
    (Moment { now: Instant::now(), wall }, entities)
}

#[test]
fn whole_entities_go_to_the_federation_and_back_as_the_other_program_says() {
    let (at, entities) = witnesses();
    assert_eq!(entities.len(), 16);
    for (index, witness) in entities.iter().enumerate() {
        // From DIS.
        let mut bridge = connected(BridgeConfig::default(), at);
        bridge.on_datagram(&witness.dis, source(), at);
        let sent = commands(&mut bridge);
        let [HlaCommand::Register { class, values, tag, .. }] = &sent[..] else { panic!("{sent:?}") };
        assert_eq!(class.name(), witness.class);
        assert_eq!(tag.as_ref(), witness.tag, "{class}: the tag");
        let mut appearance = BTreeMap::new();
        let mut left = witness.values.clone();
        for (AttributeName { name, .. }, value) in values {
            match left.remove(name) {
                Some(expected) => assert_eq!(value.as_ref(), expected, "{class}.{name}"),
                None => assert!(appearance.insert(*name, value.to_vec()).is_none()),
            }
        }
        assert!(left.is_empty(), "{class}: not sent: {:?}", left.keys());
        assert_eq!(appearance.into_values().flatten().collect::<Vec<u8>>(), witness.appearance, "{class}");

        // Back to DIS, through another gateway.
        let config = BridgeConfig { output_version: 7, ..BridgeConfig::default() };
        let mut bridge = connected(config, at);
        discover(&mut bridge, index as u8, *class, values, tag.clone(), at);
        let sent = bridge.drain();
        let [Output::Hla(HlaCommand::RequestUpdate { .. }), Output::Dis(pdu)] = &sent[..] else {
            panic!("{class}: {sent:?}")
        };
        assert_eq!(*pdu, witness.back, "{class}");
    }
}

fn distance(a: Vector3, b: Vector3) -> f64 {
    (a - b).norm()
}

#[test]
fn the_motion_is_that_of_the_other_program_for_each_algorithm() {
    let mut algorithms = [0; 10];
    for line in MOTION.lines().filter(|line| !line.starts_with('#')) {
        let numbers: Vec<f64> = line
            .split(' ')
            .filter(|word| *word != "->")
            .map(|word| word.parse().expect("a number"))
            .collect();
        let vector = |at: usize| Vector3::new(numbers[at], numbers[at + 1], numbers[at + 2]);
        let angles =
            |at: usize| EulerAngles { psi: numbers[at], theta: numbers[at + 1], phi: numbers[at + 2] };
        let state = KinematicState {
            position: vector(2),
            orientation: angles(5),
            velocity: vector(8),
            acceleration: vector(11),
            angular_velocity: vector(14),
        };
        let algorithm = DeadReckoning::from_number(numbers[0] as u8);
        let later = extrapolate_in_body_axes(&state, algorithm, numbers[1]);
        assert!(distance(later.position, vector(17)) < 1e-5, "{line}\n{later:?}");
        let turned = later.orientation.to_matrix().rows;
        let expected = angles(20).to_matrix().rows;
        let off = turned.as_flattened().iter().zip(expected.as_flattened()).map(|(a, b)| (a - b).abs());
        assert!(off.fold(0.0, f64::max) < 1e-8, "{line}\n{later:?}");
        assert!(distance(later.velocity, vector(23)) < 1e-9, "{line}\n{later:?}");
        algorithms[usize::from(algorithm.number())] += 1;
    }
    assert_eq!(algorithms, [0, 4, 4, 4, 4, 4, 4, 4, 4, 4]);
}

#[test]
fn a_heartbeat_moves_an_entity_along_its_own_axes() {
    let at = start();
    let mut state = entity(1, 2, 7);
    // Heading along the Y axis of the world, 100 m/s forward.
    state.orientation = Orientation { psi: std::f32::consts::FRAC_PI_2, theta: 0.0, phi: 0.0 };
    state.velocity = Vec3f32::new(100.0, 0.0, 0.0);
    state.appearance &= !FROZEN;
    state.dead_reckoning.algorithm = 6;
    state.dead_reckoning.other = [1, 0, 0, 63, 128, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let sent_later = |state: &EntityState| {
        let (class, values) = values_of(state);
        let mut bridge = bridge();
        discover(&mut bridge, 1, class, &values, Bytes::new(), at);
        assert_eq!(entity_states(&mut bridge)[0].1.location, state.location);
        bridge.on_tick(at.after(Duration::from_secs(5)));
        let sent = entity_states(&mut bridge);
        assert_eq!((sent.len(), bridge.stats().heartbeats), (1, 1));
        sent[0].1.clone()
    };
    let later = sent_later(&state);
    assert!((later.location.x - state.location.x).abs() < 1e-3, "{later:?}");
    assert!((later.location.y - state.location.y - 500.0).abs() < 1e-3, "{later:?}");
    assert_eq!(later.velocity, state.velocity, "in the axes of the entity");
    assert_eq!(later.dead_reckoning.other, state.dead_reckoning.other, "it did not turn");

    // It turns: the angles sent with the last position are no longer its own.
    state.dead_reckoning.algorithm = 7;
    state.dead_reckoning.angular_velocity = Vec3f32::new(0.0, 0.0, 0.1);
    let later = sent_later(&state);
    assert!((later.orientation.psi - state.orientation.psi - 0.5).abs() < 1e-6, "{later:?}");
    assert_eq!(later.dead_reckoning.other, [0; 15]);

    // Frozen, it stays there.
    state.appearance |= FROZEN;
    let later = sent_later(&state);
    assert_eq!((later.location, later.orientation), (state.location, state.orientation));
    assert_eq!(later.dead_reckoning.other, state.dead_reckoning.other);
}

#[test]
fn entities_without_a_class_are_counted_and_not_registered() {
    let mut bridge = bridge();
    let at = start();
    for number in [1, 2, 3] {
        assert_eq!(hear(&mut bridge, &entity(0, 0, number), at), [], "kind 0 (other)");
        assert_eq!(hear(&mut bridge, &entity(0, 0, number), at.after(Duration::from_secs(1))), []);
    }
    assert_eq!(hear(&mut bridge, &entity(10, 1, 4), at), [], "a kind DIS does not have");
    assert_eq!(bridge.stats().without_class, BTreeMap::from([(0, 3), (10, 1)]), "entities, not PDUs");
    assert!(
        bridge.stats().to_string().contains("entities without an object class 4 (kind 0: 3, kind 10: 1)")
    );
    assert_eq!((bridge.stats().registered, bridge.object_counts().0), (0, 0));

    // Its DIS identifier is taken all the same.
    let mut other = entity(1, 2, 1);
    other.entity_id = EntityId::new(1, 2, 1);
    let (class, values) = values_of(&other);
    discover(&mut bridge, 1, class, &values, Bytes::new(), at);
    assert!(entity_states(&mut bridge).is_empty());
    assert_eq!(bridge.stats().conflicts, 1);

    // It says what it is, then no longer.
    let sent = hear(&mut bridge, &entity(1, 1, 2), at);
    assert!(
        matches!(&sent[..], [HlaCommand::Register { class: ObjectClass::GroundVehicle, .. }]),
        "{sent:?}"
    );
    let sent = hear(&mut bridge, &entity(0, 1, 2), at);
    assert!(matches!(&sent[..], [HlaCommand::Delete { .. }]), "{sent:?}");

    // Silent, they are forgotten without a word to the federation.
    bridge.on_tick(at.after(Duration::from_secs(3600)));
    assert_eq!(commands(&mut bridge), []);
    assert_eq!(bridge.stats().timed_out, 4);
    let sent = entity_states(&mut bridge);
    assert!(sent.is_empty(), "drained with the commands: {sent:?}");
}

#[test]
fn only_the_classes_at_the_end_of_the_hierarchy_are_registered() {
    let parents: Vec<ObjectClass> = ObjectClass::all(V3).iter().filter_map(|class| class.parent()).collect();
    let mut registered = 0;
    for kind in 0..=11 {
        for domain in 0..=7 {
            let sent = hear(&mut bridge(), &entity(kind, domain, 1), start());
            if let [HlaCommand::Register { class, .. }] = sent[..] {
                assert!(!parents.contains(&class), "kind {kind}, domain {domain}: {class}");
                registered += 1;
            } else {
                assert!(kind == 0 || kind > 9, "kind {kind}, domain {domain}: {sent:?}");
            }
        }
    }
    assert_eq!(registered, 9 * 8);
}

#[test]
fn an_entity_state_update_sends_what_it_changes_and_keeps_the_rest() {
    for version in [V2, V3] {
        let at = start();
        let mut bridge = Bridge::new(BridgeConfig::default());
        bridge.hla_connected(version, at);
        let mut state = entity(1, 1, 5);
        state.appearance = 0;
        state.dead_reckoning.algorithm = 4;
        state.dead_reckoning.acceleration = Vec3f32::new(1.0, 2.0, 3.0);
        let sent = hear(&mut bridge, &state, at);
        let [HlaCommand::Register { values: before, .. }] = &sent[..] else { panic!("{sent:?}") };
        // Tail lights on, and somewhere else.
        let update = EntityStateUpdate {
            entity_id: state.entity_id,
            velocity: Vec3f32::new(1.0, 1.0, 1.0),
            location: Vec3f64::new(1.0, 2.0, 3.0),
            orientation: state.orientation,
            appearance: 1 << 13,
            variable_parameters: state.variable_parameters.clone(),
        };
        bridge.on_datagram(&encode(&Body::EntityStateUpdate(update), 7, 1), source(), at);
        let sent = commands(&mut bridge);
        let [HlaCommand::Update { values, .. }] = &sent[..] else { panic!("{sent:?}") };
        let names: Vec<&str> = values.keys().map(|attribute| attribute.name).collect();
        assert_eq!(names, ["Spatial", "TailLightsOn"], "{version}");
        let motion = |values: &AttributeValues| match version {
            V2 => from_bytes(&values[&attr::SPATIAL]).expect("a position"),
            V3 => from_bytes::<SpatialVariant>(&values[&attr::SPATIAL]).expect("a position").motion,
        };
        let (before, after) = (motion(before), motion(values));
        assert_eq!((after.algorithm, after.acceleration), (4, before.acceleration), "{version}");
        assert_eq!((after.world_location.x, after.velocity.y), (1.0, 1.0), "{version}");
    }
}

/// The entities of the file with some octets changed, from either side: no panic, and the next entity goes through.
#[test]
fn damaged_entities_never_stop_the_core() {
    let (at, entities) = witnesses();
    let mut numbers = Numbers(1516);
    let damage = |octets: &[u8], numbers: &mut Numbers| {
        let mut octets = octets.to_vec();
        for _ in 0..1 + numbers.next() % 4 {
            let place = numbers.next() as usize % octets.len();
            octets[place] = numbers.next() as u8;
        }
        if numbers.next().is_multiple_of(8) {
            octets.truncate(numbers.next() as usize % octets.len());
        }
        octets
    };
    let (mut registered, mut sent) = (0, 0);
    for round in 0..100_u64 {
        let at = at.after(Duration::from_secs(round));
        let mut bridge = connected(BridgeConfig::default(), at);
        for (index, witness) in entities.iter().enumerate() {
            bridge.on_datagram(&damage(&witness.dis, &mut numbers), source(), at);
            registered += commands(&mut bridge).len();

            let class = class(witness.class);
            let named = witness.values.iter().map(|(name, value)| {
                let attribute = attributes_of(V3, class).into_iter().find(|a| a.name == *name);
                let whole = numbers.next().is_multiple_of(2);
                let value = if whole { value.clone() } else { damage(value, &mut numbers) };
                (attribute.expect("an attribute of the class"), Bytes::from(value))
            });
            let values: AttributeValues = named.collect();
            let tag = Bytes::from(damage(&witness.tag, &mut numbers));
            discover(&mut bridge, index as u8 + 1, class, &values, tag, at);
            bridge.on_tick(at.after(Duration::from_secs(6)));
            sent += entity_states(&mut bridge).len();
        }
        let last = entity(1, 1, 60_000);
        let after = hear(&mut bridge, &last, at.after(Duration::from_secs(6)));
        assert!(matches!(&after[..], [HlaCommand::Register { .. }]), "{after:?}");
    }
    assert!(registered > 500 && sent > 500, "{registered} registered, {sent} sent to DIS");
}

pub fn transmitter(entity_id: EntityId) -> Transmitter {
    Transmitter { entity_id, radio_number: 1, frequency: 121_500_000, ..Transmitter::default() }
}

/// What the federation sees changes with its FOM, from the same PDUs: nothing encoded for one goes to the other.
#[test]
fn the_values_are_made_again_when_the_next_federation_uses_the_other_fom() {
    let at = start();
    let mut bridge = Bridge::new(BridgeConfig::default());
    bridge.hla_connected(V2, at);
    let tank = entity(1, 1, 1);
    let other = entity(0, 0, 2);
    let sent_at = |seconds: u64| at.after(Duration::from_secs(seconds));
    let first_2 = [hear(&mut bridge, &tank, sent_at(0)), hear(&mut bridge, &other, sent_at(1)), {
        let pdu = encode(&Body::Transmitter(transmitter(tank.entity_id)), 7, 1);
        bridge.on_datagram(&pdu, source(), sent_at(2));
        commands(&mut bridge)
    }]
    .concat();
    let described = |commands: &[HlaCommand]| -> Vec<(ObjectKey, ObjectClass, AttributeValues)> {
        let register = |command: &HlaCommand| match command {
            HlaCommand::Register { key, class, values, .. } => (*key, *class, values.clone()),
            other => panic!("{other:?}"),
        };
        commands.iter().map(register).collect()
    };
    let classes = |commands: &[HlaCommand]| -> Vec<ObjectClass> {
        described(commands).into_iter().map(|(_, class, _)| class).collect()
    };
    let expected = [ObjectClass::GroundVehicle, ObjectClass::PhysicalEntity, ObjectClass::RadioTransmitter];
    assert_eq!(classes(&first_2), expected);

    bridge.hla_lost(sent_at(10));
    bridge.hla_connected(V3, sent_at(20));
    let in_3 = commands(&mut bridge);
    let [
        HlaCommand::Register { class: ObjectClass::GroundVehicle, values, tag, .. },
        HlaCommand::Register { class: ObjectClass::RadioTransmitter, values: radio, .. },
    ] = &in_3[..]
    else {
        panic!("{in_3:?}")
    };
    // The radio too is written for the FOM it goes to: its frequency is in both, its modulation system is not.
    assert_eq!(radio[&attr::FREQUENCY], described(&first_2)[2].2[&attr::FREQUENCY]);
    assert!(radio.contains_key(&attr_3::RF_MODULATION_SYSTEM_PARAMETERS));
    assert!(!radio.contains_key(&attr::RF_MODULATION_SYSTEM_TYPE));
    assert_eq!(*values, values_of(&tank).1, "what a gateway that never saw the other FOM sends");
    let date = UserTag::read(tag).expect("a tag").timestamp;
    assert!((date - microseconds(sent_at(0).wall)).abs() <= 1, "the date of the PDU, not of the connection");
    assert_eq!(bridge.stats().without_class, BTreeMap::from([(0, 1)]));
    assert_eq!(bridge.object_counts().0, 2);

    // Asked for its values again, it gives them with their date.
    bridge.on_hla(
        HlaEvent::Registered { key: described(&in_3)[0].0, object: handle(1), name: "dis.1.2.1".into() },
        sent_at(20),
    );
    bridge
        .on_hla(HlaEvent::ProvideUpdate { object: handle(1), attributes: vec![attr::MARKING] }, sent_at(25));
    let sent = commands(&mut bridge);
    let [HlaCommand::Update { values: provided, tag: provided_tag, .. }] = &sent[..] else {
        panic!("{sent:?}")
    };
    assert_eq!((provided.len(), provided_tag), (1, tag));
    assert_eq!(provided[&attr::MARKING], values[&attr::MARKING]);

    bridge.hla_lost(sent_at(30));
    bridge.hla_connected(V2, sent_at(40));
    let again_2 = commands(&mut bridge);
    assert_eq!(described(&again_2), described(&first_2));
}

#[test]
fn the_dates_follow_the_clock_of_each_simulator() {
    let mut bridge = bridge();
    let at = start();
    let mut date = |timestamp: u32, moved: f64, at: Moment| {
        let mut state = entity(1, 1, 1);
        state.location.x += moved;
        match &hear_at(&mut bridge, &state, timestamp, at)[..] {
            [HlaCommand::Register { tag, .. } | HlaCommand::Update { tag, .. }] => {
                UserTag::read(tag).expect("a tag")
            }
            other => panic!("{other:?}"),
        }
    };
    // A simulator whose relative clock is 29 minutes and 59 seconds ahead; its second PDU is a second faster on the
    // network: from the clock of the gateway alone, it would be dated an hour before.
    let of = |at: Moment, seconds: u64| timestamp_at(at.wall + Duration::from_secs(seconds), false);
    let first = date(of(at, 1799), 0.0, at);
    let second = date(of(at, 1811), 1.0, at.after(Duration::from_secs(10)));
    assert!(!first.is_absolute);
    assert!((first.timestamp - microseconds(at.wall) - 1_799_000_000).abs() <= 1);
    assert!((second.timestamp - first.timestamp - 12_000_000).abs() <= 1, "{first:?} {second:?}");
    // Absolute from now on, and on time.
    let third = date(of(at, 20) | 1, 2.0, at.after(Duration::from_secs(20)));
    assert!(third.is_absolute);
    assert!((third.timestamp - microseconds(at.wall) - 20_000_000).abs() <= 1);
    assert_eq!(bridge.stats().hours_chosen_again, 0);
}

#[test]
fn a_clock_that_does_not_run_is_given_another_hour_and_counted() {
    for (version, expected) in [(V3, 1), (V2, 0)] {
        let mut bridge = Bridge::new(BridgeConfig::default());
        let at = start();
        bridge.hla_connected(version, at);
        let stopped = timestamp_at(at.wall, false);
        for minutes in (0..=80).step_by(10) {
            hear_at(&mut bridge, &entity(1, 1, 1), stopped, at.after(Duration::from_secs(60 * minutes)));
        }
        assert_eq!(bridge.stats().hours_chosen_again, expected, "{version}");
        assert!(bridge.stats().to_string().contains(&format!("hours chosen again {expected};")));
    }
}

#[test]
fn the_time_and_the_status_of_a_reflection_go_to_dis() {
    let at = start();
    let (class, mut values) = values_of(&entity(1, 2, 9));
    values.insert(attr_3::LVC_INDICATOR, Bytes::from_static(&[3]));
    let sent = |tag: Bytes, version: u8| {
        let mut bridge = connected(BridgeConfig { output_version: version, ..BridgeConfig::default() }, at);
        discover(&mut bridge, 1, class, &values, tag, at);
        entity_states(&mut bridge)[0].0
    };
    let moment = microseconds(at.wall) - 5_000_000;
    let earlier = |absolute| timestamp_at(at.wall - Duration::from_secs(5), absolute);
    for is_absolute in [false, true] {
        let header = sent(UserTag { timestamp: moment, is_absolute }.to_bytes(), 7);
        assert!(header.timestamp.abs_diff(earlier(is_absolute)) <= 2, "{header:?}");
        assert_eq!(header.timestamp & 1, u32::from(is_absolute));
        assert_eq!(header.status, 3 << 1, "constructive");
    }
    let config = BridgeConfig::default();
    for tag in [&b""[..], b"\0\0\0\0\0\0\0\x01"] {
        let header = sent(Bytes::copy_from_slice(tag), 7);
        assert_eq!(header.timestamp, timestamp_at(at.wall, config.absolute_timestamps), "no date");
    }
    assert_eq!(sent(Bytes::new(), 6).status, 0, "DIS 6 has no status");
}

#[test]
fn attributes_missing_or_unreadable_have_their_default_values() {
    let at = start();
    let (class, all) = values_of(&entity(1, 2, 9));
    let sent = |values: &AttributeValues| {
        let mut bridge = bridge();
        discover(&mut bridge, 1, class, values, Bytes::new(), at);
        let sent = entity_states(&mut bridge);
        assert!(sent.len() <= 1);
        sent.into_iter().next().map(|(header, state)| (header.status, state))
    };
    let needed = [attr::ENTITY_IDENTIFIER, attr::ENTITY_TYPE, attr::SPATIAL];
    let mut values: AttributeValues =
        all.clone().into_iter().filter(|(attribute, _)| needed.contains(attribute)).collect();
    let (status, state) = sent(&values).expect("an Entity State");
    assert_eq!((status, state.force_id, state.capabilities), (0, 0, 0));
    assert_eq!(state.alternative_type, state.entity_type);
    assert_eq!(state.appearance, 1 << 27, "navigation lights: bright unless said otherwise");
    for attribute in needed {
        let mut values = values.clone();
        values.remove(&attribute);
        assert!(sent(&values).is_none(), "without {attribute}");
        values.insert(attribute, Bytes::from_static(&[1]));
        assert!(sent(&values).is_none(), "{attribute} unreadable");
    }
    // Values no attribute has, and octets of another datatype.
    for (attribute, value) in all.keys().zip(std::iter::repeat(Bytes::from_static(&[255; 3]))) {
        if !needed.contains(attribute) {
            values.insert(*attribute, value);
        }
    }
    let (status, state) = sent(&values).expect("an Entity State");
    assert_eq!((status, state.entity_id), (0, EntityId::new(1, 2, 9)));
}

#[test]
fn a_removed_entity_leaves_dis_deactivated() {
    let at = start();
    let mut bridge = bridge();
    let (class, values) = values_of(&entity(1, 3, 9));
    discover(&mut bridge, 1, class, &values, Bytes::new(), at);
    let sent = entity_states(&mut bridge);
    assert_eq!(sent[0].1.appearance & DEACTIVATED, 0);
    bridge.on_hla(HlaEvent::Removed { object: handle(1) }, at);
    let sent = entity_states(&mut bridge);
    assert_eq!(sent[0].1.appearance & DEACTIVATED, DEACTIVATED);
}

#[test]
fn an_appearance_laid_out_for_the_land_is_read_so_for_its_sender() {
    let land = SenderProfile {
        site: 1,
        appearance_layout: Some(AppearanceLayout::LandPlatform),
        ..SenderProfile::default()
    };
    let config = BridgeConfig { legacy: Legacy::new(true, &[land]), ..BridgeConfig::default() };
    let mut bridge = connected(config, start());
    let mut ship = entity(1, 3, 1);
    // On land: damage 2, head lights (12), launcher (16). At sea these are the running lights and the ladder.
    ship.appearance = 2 << 3 | 1 << 12 | 1 << 16;
    let sent = hear(&mut bridge, &ship, start());
    let [HlaCommand::Register { class: ObjectClass::SurfaceVessel, values, .. }] = &sent[..] else {
        panic!("{sent:?}")
    };
    let value =
        |name: &str| values.iter().find(|(attribute, _)| attribute.name == name).map(|(_, v)| v.to_vec());
    assert_eq!(value("Damage"), Some(vec![2]));
    assert_eq!(value("RunningLightsOn"), Some(vec![0]));
    assert_eq!(value("IsAccommodationLadderLowered"), Some(vec![0]));
}

#[test]
fn an_unknown_type_of_other_parameters_is_nothing() {
    let mut state = entity(1, 2, 1);
    state.dead_reckoning.algorithm = 2;
    state.dead_reckoning.other = [9; 15];
    let (_, values) = values_of(&state);
    let spatial: SpatialVariant = from_bytes(&values[&attr::SPATIAL]).expect("a position");
    assert_eq!(spatial.other, OtherParameters::None);
    assert_eq!(to_bytes(&spatial), values[&attr::SPATIAL]);
}

/// The values of the two versions are not interchangeable: the view of one does not read the other as its own.
#[test]
fn nothing_of_the_rpr_fom_2_is_sent_to_a_federation_on_the_rpr_fom_3() {
    let (_, values) = values_of(&entity(1, 1, 1));
    let (as_version_2, _) = EntityAttributes::decode(&values);
    assert!(as_version_2.flags.is_empty(), "{:?}", as_version_2.flags);
    assert_eq!((as_version_2.damage_state, as_version_2.camouflage_type), (None, None));
}

/// Hears an Entity State with this PDU status.
fn hear_with_status(bridge: &mut Bridge, state: &EntityState, status: u8) {
    let mut pdu = encode(&Body::EntityState(state.clone()), 7, 1);
    pdu[10] = status;
    bridge.on_datagram(&pdu, source(), start());
    commands(bridge);
}

/// What one PDU made the core count as not carried.
fn lost(config: BridgeConfig, state: &EntityState, status: u8) -> Vec<(Loss, u64)> {
    let mut bridge = connected(config, start());
    hear_with_status(&mut bridge, state, status);
    bridge.stats().not_carried.iter().map(|(loss, count)| (*loss, *count)).collect()
}

fn record(record_type: u8) -> VariableParameter {
    VariableParameter { record_type, data: [0; 15] }
}

#[test]
fn what_the_federation_has_no_place_for_is_counted() {
    let tank = entity(1, 1, 1);
    let plain = || BridgeConfig::default();
    assert_eq!(lost(plain(), &tank, 0), []);
    for algorithm in [0, 10, 255] {
        let mut state = tank.clone();
        state.dead_reckoning.algorithm = algorithm;
        assert_eq!(lost(plain(), &state, 0), [(Loss::Algorithm(algorithm), 1)]);
    }
    for algorithm in 1..=9 {
        let mut state = tank.clone();
        state.dead_reckoning.algorithm = algorithm;
        assert_eq!(lost(plain(), &state, 0), [], "algorithm {algorithm}");
    }
    // What the profile of a sender says of its algorithm is what counts.
    let forced = |number| {
        let mut config = BridgeConfig::default();
        let profile = SenderProfile { site: 1, dead_reckoning: Some(number), ..SenderProfile::default() };
        config.legacy = Legacy::new(false, &[profile]);
        config
    };
    let mut silent = tank.clone();
    silent.dead_reckoning.algorithm = 0;
    assert_eq!(lost(forced(4), &silent, 0), []);
    assert_eq!(lost(forced(0), &tank, 0), [(Loss::Algorithm(0), 1)]);

    for (kind, expected) in [(2, vec![]), (3, vec![(Loss::OtherParameters(3), 1)])] {
        let mut state = tank.clone();
        state.dead_reckoning.other[0] = kind;
        assert_eq!(lost(plain(), &state, 0), expected);
    }
    let mut state = tank.clone();
    state.variable_parameters = vec![record(4), record(5), record(200), record(5)];
    assert_eq!(
        lost(plain(), &state, 0),
        [(Loss::VariableParameter(5), 2), (Loss::VariableParameter(200), 1)]
    );
}

#[test]
fn what_an_environmental_entity_does_not_carry_is_counted() {
    let mut bare = entity(4, 0, 1);
    bare.force_id = 0;
    bare.marking = Marking::default();
    bare.appearance = 0;
    bare.capabilities = 0;
    bare.variable_parameters = Vec::new();
    bare.alternative_type = bare.entity_type;
    let count = |state: &EntityState, status| {
        let losses = lost(BridgeConfig::default(), state, status);
        assert!(losses.iter().all(|(loss, _)| *loss == Loss::EnvironmentalEntity), "{losses:?}");
        losses.len()
    };
    assert_eq!(count(&bare, 0), 0);
    bare.alternative_type = EntityType::default();
    assert_eq!(count(&bare, 0), 0, "no second type");
    assert_eq!(count(&bare, 1 << 1), 1, "the LVC indicator");
    assert_eq!(count(&EntityState { force_id: 1, ..bare.clone() }, 0), 1);
    let marking = Marking { character_set: Marking::ASCII, octets: *b"SMOKE\0\0\0\0\0\0" };
    assert_eq!(count(&EntityState { marking, ..bare.clone() }, 0), 1);
    let other = EntityType { category: 9, ..bare.entity_type };
    assert_eq!(count(&EntityState { alternative_type: other, ..bare.clone() }, 0), 1);
    let parts = vec![record(0)];
    assert_eq!(count(&EntityState { variable_parameters: parts, ..bare.clone() }, 0), 1);
    assert_eq!(count(&EntityState { capabilities: 1, ..bare.clone() }, 0), 1);
    // The bits of the appearance: those the decision on the fourth gate lists, and no other.
    for bit in (0..32).filter(|bit| *bit != 23) {
        let state = EntityState { appearance: 1 << bit, ..bare.clone() };
        let listed = matches!(bit, 0..=15 | 20 | 22 | 24..=30);
        assert_eq!(count(&state, 0), usize::from(listed), "bit {bit}");
    }
}

#[test]
fn an_update_is_counted_as_an_entity_state_is_and_the_count_is_shown() {
    let mut bridge = bridge();
    let mut state = entity(1, 1, 5);
    state.dead_reckoning.algorithm = 0;
    hear(&mut bridge, &state, start());
    let update = EntityStateUpdate {
        entity_id: state.entity_id,
        velocity: state.velocity,
        location: state.location,
        orientation: state.orientation,
        appearance: state.appearance,
        variable_parameters: vec![record(7)],
    };
    bridge.on_datagram(&encode(&Body::EntityStateUpdate(update), 7, 1), source(), start());
    let expected = BTreeMap::from([(Loss::Algorithm(0), 2), (Loss::VariableParameter(7), 1)]);
    assert_eq!(bridge.stats().not_carried, expected);
    let shown = "not carried 3 (dead reckoning algorithm 0 sent as 2: 2, variable parameters of type 7: 1)";
    assert!(bridge.stats().to_string().contains(shown), "{}", bridge.stats());

    // The RPR FOM 2.0 is as it was: nothing is counted.
    let mut bridge = Bridge::new(BridgeConfig::default());
    bridge.hla_connected(V2, start());
    hear(&mut bridge, &state, start());
    assert_eq!(bridge.stats().not_carried, BTreeMap::new());
}

/// The values of an aircraft of the federation, 1.2.9, that names these objects in associations.
fn naming(names: &[&str], others: &[u8]) -> (ObjectClass, AttributeValues) {
    let (class, values) = values_of(&entity(1, 2, 9));
    let (mut attributes, _) = v3::entity::EntityAttributes::decode(&values);
    let association = |name: &&str| Parameter::Association {
        change: 0,
        status: 0,
        association: 0,
        object: (*name).to_owned(),
        own_station: 0,
        connection: 0,
        group_member: 0,
        group: 0,
    };
    let records = names.iter().map(association).chain(others.iter().map(|kind| Parameter::Other(*kind)));
    attributes.variable_parameters = Some(records.collect());
    (class, attributes.encode(class, Layout::Literal))
}

/// The entity numbers the associations of the first Entity State sent give.
fn associated(bridge: &mut Bridge) -> Vec<(u16, u16, u16)> {
    let sent = entity_states(bridge);
    let records = &sent.first().expect("an Entity State").1.variable_parameters;
    let id = |record: &VariableParameter| {
        let number = |at: usize| u16::from_be_bytes([record.data[at], record.data[at + 1]]);
        (number(3), number(5), number(7))
    };
    records.iter().map(id).collect()
}

#[test]
fn a_name_that_gives_no_identifier_is_counted() {
    let at = start();
    let mut bridge = bridge();
    // An entity of the federation, 7.8.9, known by its name `hla-2`.
    let mut known = entity(1, 1, 1);
    known.entity_id = EntityId::new(7, 8, 9);
    let (class, values) = values_of(&known);
    discover(&mut bridge, 2, class, &values, Bytes::new(), at);
    entity_states(&mut bridge);
    let names = ["hla-2", "dis.9.9.9", "", "Blue-7", "dis.1.2.3.tx1"];
    let (class, values) = naming(&names, &[200]);
    discover(&mut bridge, 1, class, &values, Bytes::new(), at);
    assert_eq!(associated(&mut bridge), [(7, 8, 9), (9, 9, 9), (0, 0, 0), (0, 0, 0), (0, 0, 0)]);
    assert_eq!(bridge.stats().unknown_names, 2, "Blue-7 and the radio");
    assert_eq!(bridge.stats().not_carried, BTreeMap::from([(Loss::VariableParameter(200), 1)]));
    assert!(bridge.stats().to_string().contains("names without a DIS identifier 2"));
    // Each PDU that goes to DIS counts again: here a heartbeat.
    bridge.on_tick(at.after(Duration::from_secs(5)));
    assert_eq!(bridge.stats().unknown_names, 4);
}

/// An entity is named before it is there, from either side.
#[test]
fn an_entity_named_before_it_is_there_keeps_its_name_and_identifier() {
    let at = start();
    // From DIS: the name is the one the entity is registered under when it is heard.
    let mut bridge = bridge();
    let mut state = entity(1, 2, 1);
    state.variable_parameters =
        vec![VariableParameter { record_type: 2, data: [1, 2, 0, 0, 1, 0, 2, 0, 7, 0, 0, 0, 0, 0, 0] }];
    let sent = hear(&mut bridge, &state, at);
    let [HlaCommand::Register { values, .. }] = &sent[..] else { panic!("{sent:?}") };
    let (attributes, _) = v3::entity::EntityAttributes::decode(values);
    let parameters = attributes.variable_parameters.expect("parameters");
    let [Parameter::Separation { parent, .. }] = &parameters[..] else { panic!("{parameters:?}") };
    assert_eq!(parent, "dis.1.2.7");
    let sent = hear(&mut bridge, &entity(1, 1, 7), at);
    assert!(matches!(&sent[..], [HlaCommand::Register { name, .. }] if name == parent), "{sent:?}");

    // From the federation: an object named before it is discovered gives no identifier, then does.
    let (class, values) = naming(&["hla-3"], &[]);
    discover(&mut bridge, 1, class, &values, Bytes::new(), at);
    assert_eq!(associated(&mut bridge), [(0, 0, 0)]);
    let mut late = entity(1, 1, 1);
    late.entity_id = EntityId::new(7, 8, 9);
    let (class, values) = values_of(&late);
    discover(&mut bridge, 3, class, &values, Bytes::new(), at);
    entity_states(&mut bridge);
    bridge.on_tick(at.after(Duration::from_secs(5)));
    let sent = entity_states(&mut bridge);
    let aircraft = sent.iter().find(|(_, state)| state.entity_id.number == 9).expect("its heartbeat");
    assert_eq!(aircraft.1.variable_parameters[0].data[3..9], [0, 7, 0, 8, 0, 9]);
}

/// A value another federate encodes wrongly is not passed over in silence: here a `Spatial` without the padding after
/// its discriminant of no other parameters (IEEE 1516.2-2025, 4.14.10.2), which keeps the entity off DIS.
#[test]
fn an_unreadable_value_of_a_federation_object_is_counted() {
    let at = start();
    let (class, values) = values_of(&entity(1, 2, 9));
    let mut short = values.clone();
    let spatial = short[&attr::SPATIAL].clone();
    short.insert(attr::SPATIAL, spatial.slice(..spatial.len() - 3));
    let mut bridge = bridge();
    discover(&mut bridge, 1, class, &short, Bytes::new(), at);
    assert!(entity_states(&mut bridge).is_empty());
    assert_eq!(bridge.stats().unreadable_values, 1);
    bridge.on_hla(HlaEvent::Reflected { object: handle(1), values, tag: Bytes::new() }, at);
    assert_eq!(entity_states(&mut bridge).len(), 1);
    assert_eq!(bridge.stats().unreadable_values, 1);
}
