//! Fire and detonation (munition, expendable, explosion) on the RPR FOM 3.0: the core alone, against values
//! calculated by another program (`data/rpr-fom-3.0-warfare.txt`), and the PDU status against open-dis-rust.

use std::collections::BTreeMap;
use std::net::SocketAddr;

use microrti_client::Bytes;
use microrti_dis_gateway::bridge::{Bridge, BridgeConfig, HlaCommand, HlaEvent, Moment, Output};
use microrti_dis_gateway::dis::frame::{PduHeader, SplitOptions, split};
use microrti_dis_gateway::dis::mapping::v3::Loss;
use microrti_dis_gateway::dis::pdu::{self, Body, Detonation, Fire};
use microrti_dis_gateway::dis::wire::{EntityId, EntityType, MunitionDescriptor, Vec3f32, Vec3f64};
use microrti_dis_gateway::rpr::RprVersion::V3;
use microrti_dis_gateway::rpr::v3::datatypes::EventIdentifier;
use microrti_dis_gateway::rpr::v3::tag::UserTag;
use microrti_dis_gateway::rpr::{InteractionClass, ParameterValues};
use open_dis_rust::records as od;
use open_dis_rust::siso::enums as en;
use open_dis_rust::warfare as od_warfare;
use open_dis_rust::{AnyPdu, Pdu as _};

use crate::common::{encode, ground_vehicle};
use crate::entities_3::{bridge, connected, discover, entity, entity_states, handle, hear, octets, start};
use crate::reference::Numbers;

const WARFARE: &str = include_str!("data/rpr-fom-3.0-warfare.txt");

/// A case of the file.
struct Witness {
    /// `fire`, `detonation` or `from`.
    kind: &'static str,
    title: &'static str,
    dis: Vec<u8>,
    class: InteractionClass,
    values: ParameterValues,
    back: Vec<u8>,
    lost: Vec<Loss>,
}

fn class(name: &str) -> InteractionClass {
    let known = InteractionClass::all(V3).iter().find(|class| class.name(V3) == name);
    *known.unwrap_or_else(|| panic!("no class {name}"))
}

fn parameter(class: InteractionClass, name: &str) -> &'static str {
    let known = class.parameters(V3).iter().find(|known| **known == name);
    known.unwrap_or_else(|| panic!("no parameter {name} of {class}"))
}

fn loss(word: &str) -> Loss {
    match word.split_once(':') {
        Some(("parameter", kind)) => Loss::VariableParameter(kind.parse().expect("a type")),
        Some(("dti", value)) => Loss::DetonationType(value.parse().expect("an indicator")),
        None if word == "lvc" => Loss::EventLvc,
        None if word == "exploding" => Loss::ExplodingEntity,
        _ => panic!("{word}"),
    }
}

fn witnesses() -> Vec<Witness> {
    let mut cases = Vec::<Witness>::new();
    for line in WARFARE.lines().filter(|line| !line.starts_with('#')) {
        let words: Vec<&'static str> = line.trim_start().split(' ').collect();
        match (words[0], cases.last_mut()) {
            (kind @ ("fire" | "detonation" | "from"), _) => cases.push(Witness {
                kind,
                title: words[1],
                dis: Vec::new(),
                class: InteractionClass::WeaponFire,
                values: ParameterValues::new(),
                back: Vec::new(),
                lost: Vec::new(),
            }),
            ("dis", Some(case)) => case.dis = octets(words[1]),
            ("class", Some(case)) => case.class = class(words[1]),
            ("param", Some(case)) => {
                case.values.insert(parameter(case.class, words[1]), Bytes::from(octets(words[2])));
            }
            ("back", Some(case)) => case.back = octets(words[1]),
            ("lost", Some(case)) => {
                case.lost = words[1..].iter().filter(|word| **word != "-").map(|word| loss(word)).collect();
            }
            _ => panic!("{line}"),
        }
    }
    cases
}

fn source() -> SocketAddr {
    "192.0.2.1:3000".parse().expect("an address")
}

/// The PDUs and the commands of the core since the last call.
fn drain(bridge: &mut Bridge) -> (Vec<Vec<u8>>, Vec<HlaCommand>) {
    let (mut pdus, mut commands) = (Vec::new(), Vec::new());
    for output in bridge.drain() {
        match output {
            Output::Dis(octets) => pdus.push(octets),
            Output::Hla(command) => commands.push(command),
        }
    }
    (pdus, commands)
}

/// The one interaction a PDU becomes.
fn said(bridge: &mut Bridge, datagram: &[u8], at: Moment) -> (InteractionClass, ParameterValues, Bytes) {
    bridge.on_datagram(datagram, source(), at);
    match drain(bridge) {
        (pdus, commands) if pdus.is_empty() => match <[HlaCommand; 1]>::try_from(commands) {
            Ok([HlaCommand::Send { class, values, tag }]) => (class, values, tag),
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
}

/// The PDUs an interaction of another federate becomes.
fn heard_from_the_federation(
    bridge: &mut Bridge,
    class: InteractionClass,
    values: &ParameterValues,
    tag: Bytes,
) -> Vec<Vec<u8>> {
    bridge.on_hla(HlaEvent::Received { class, values: values.clone(), tag }, start());
    drain(bridge).0
}

fn read(octets: &[u8]) -> (PduHeader, Body) {
    let cut = split(octets, &SplitOptions::default());
    let decoded = pdu::decode(&cut.frames[0]).expect("a PDU").expect("a translated one");
    (cut.frames[0].header, decoded.body)
}

fn counted(bridge: &Bridge) -> Vec<(Loss, u64)> {
    bridge.stats().not_carried.iter().map(|(loss, count)| (*loss, *count)).collect()
}

#[test]
fn every_fire_and_detonation_has_the_parameters_of_the_other_program_and_comes_back() {
    let mut cases = BTreeMap::new();
    for case in witnesses().iter().filter(|case| case.kind != "from") {
        let title = case.title;
        let mut bridge = bridge();
        let (class, values, tag) = said(&mut bridge, &case.dis, start());
        assert_eq!(class, case.class, "{title}");
        assert_eq!(values, case.values, "{title}");
        let dated = UserTag::read(&tag).expect("a tag of the RPR FOM 3.0");
        assert!(dated.is_absolute, "{title}");
        let mut lost: Vec<(Loss, u64)> = case.lost.iter().map(|loss| (*loss, 1)).collect();
        lost.sort_unstable();
        assert_eq!(counted(&bridge), lost, "{title}");
        assert_eq!(bridge.stats().interactions_out, 1);

        let mut bridge = connected(BridgeConfig::default(), start());
        let pdus = heard_from_the_federation(&mut bridge, class, &values, tag);
        assert_eq!(pdus, std::slice::from_ref(&case.back), "{title}");
        assert_eq!((counted(&bridge), bridge.stats().unknown_names), (Vec::new(), 0), "{title}");
        *cases.entry(class).or_insert(0) += 1;
    }
    assert_eq!(cases.len(), 5, "{cases:?}");
    assert!(cases.values().all(|count| *count >= 3), "{cases:?}");
}

#[test]
fn absent_parameters_have_their_default_values() {
    let mut seen = 0;
    for case in witnesses().iter().filter(|case| case.kind == "from") {
        let pdus = heard_from_the_federation(&mut bridge(), case.class, &case.values, Bytes::new());
        let [mut sent] = <[Vec<u8>; 1]>::try_from(pdus).expect(case.title);
        // Without a tag, the time is that of the gateway.
        sent[4..8].copy_from_slice(&case.back[4..8]);
        assert_eq!(sent, case.back, "{}", case.title);
        seen += 1;
    }
    assert_eq!(seen, 6);
}

fn od_header(status: od::PduStatus) -> od::PduHeader {
    let mut header = od::PduHeader::new(od::ExerciseIdentifier::new(1));
    header.pdu_status = status;
    header
}

/// The indicator of the PDU status, set and read by open-dis-rust.
#[test]
fn the_indicator_of_the_pdu_status_is_that_of_open_dis_rust() {
    use InteractionClass::{ExpendableBurst, ExpendableFire, Explosion, MunitionDetonation, WeaponFire};
    let fires =
        [(en::FireTypeIndicator::Munition, WeaponFire), (en::FireTypeIndicator::Expendable, ExpendableFire)];
    for (indicator, class) in fires {
        let mut status = od::PduStatus::default();
        status.set_fti(indicator);
        let mut fire = od_warfare::FirePdu::default();
        *fire.header_mut() = od_header(status);
        let (said_class, values, tag) = said(&mut bridge(), &fire.to_bytes().expect("a Fire PDU"), start());
        assert_eq!(said_class, class);
        let pdus = heard_from_the_federation(&mut bridge(), class, &values, tag);
        let mut octets = pdus[0].as_slice();
        let AnyPdu::Fire(back) = AnyPdu::deserialize(&mut octets).expect("open-dis-rust reads it") else {
            panic!("not a Fire PDU")
        };
        assert_eq!(back.header().pdu_status.fti(), indicator);
    }
    let detonations = [
        (en::DetonationTypeIndicator::Munition, MunitionDetonation),
        (en::DetonationTypeIndicator::Expendable, ExpendableBurst),
        (en::DetonationTypeIndicator::NonMunitionExplosion, Explosion),
    ];
    for (indicator, class) in detonations {
        let mut status = od::PduStatus::default();
        status.set_dti(indicator);
        let mut detonation = od_warfare::DetonationPdu::default();
        *detonation.header_mut() = od_header(status);
        let octets = detonation.to_bytes().expect("a Detonation PDU");
        let (said_class, values, tag) = said(&mut bridge(), &octets, start());
        assert_eq!(said_class, class);
        let pdus = heard_from_the_federation(&mut bridge(), class, &values, tag);
        let mut octets = pdus[0].as_slice();
        let AnyPdu::Detonation(back) = AnyPdu::deserialize(&mut octets).expect("open-dis-rust reads it")
        else {
            panic!("not a Detonation PDU")
        };
        assert_eq!(back.header().pdu_status.dti(), Some(indicator));
    }
}

fn descriptor() -> MunitionDescriptor {
    let munition_type = EntityType { kind: 2, domain: 2, country: 225, category: 1, ..EntityType::default() };
    MunitionDescriptor { munition_type, warhead: 1000, fuse: 1000, quantity: 1, rate: 0 }
}

fn fire(firing: EntityId, target: EntityId) -> Fire {
    Fire {
        firing,
        target,
        munition: EntityId::NONE,
        event: EntityId { address: firing.address, number: 9 },
        fire_mission_index: 0,
        location: Vec3f64::new(1.0, 2.0, 3.0),
        descriptor: descriptor(),
        velocity: Vec3f32::new(1.0, 0.0, 0.0),
        range: 0.0,
    }
}

fn explosion(firing: EntityId, target: EntityId) -> Detonation {
    Detonation {
        firing,
        target,
        munition: EntityId::NONE,
        event: EntityId { address: firing.address, number: 10 },
        velocity: Vec3f32::default(),
        location: Vec3f64::new(1.0, 2.0, 3.0),
        descriptor: MunitionDescriptor { warhead: 3, fuse: 0, quantity: 0x4120, rate: 0, ..descriptor() },
        relative_location: Vec3f32::default(),
        result: 0,
        variable_parameters: Vec::new(),
    }
}

/// A PDU of DIS 7 with this status.
fn datagram(body: &Body, status: u8) -> Vec<u8> {
    let mut octets = encode(body, 7, 1);
    octets[10] = status;
    octets
}

fn name(values: &ParameterValues, parameter: &str) -> String {
    microrti_dis_gateway::rpr::encoding::from_bytes(&values[parameter]).expect("a name")
}

fn event(values: &ParameterValues) -> EventIdentifier {
    microrti_dis_gateway::rpr::encoding::from_bytes(&values["EventIdentifier"]).expect("an event")
}

fn text(value: &str) -> Bytes {
    microrti_dis_gateway::rpr::encoding::to_bytes(&value.to_owned())
}

fn issued(count: u16, object: &str) -> Bytes {
    let event = EventIdentifier { count, issuing_object: object.to_owned() };
    microrti_dis_gateway::rpr::encoding::to_bytes(&event)
}

/// A core that knows an entity of DIS, 1.2.3, and one of the federation, `hla-2`, 7.8.9.
fn with_two_entities() -> Bridge {
    let mut bridge = bridge();
    hear(&mut bridge, &ground_vehicle(EntityId::new(1, 2, 3)), start());
    let mut other = entity(1, 1, 1);
    other.entity_id = EntityId::new(7, 8, 9);
    let registered = hear(&mut self::bridge(), &other, start());
    let [HlaCommand::Register { class, values, .. }] = &registered[..] else { panic!("{registered:?}") };
    discover(&mut bridge, 2, *class, values, Bytes::new(), start());
    assert_eq!(entity_states(&mut bridge).len(), 1);
    bridge
}

#[test]
fn entities_are_named_as_the_federation_knows_them() {
    let mut bridge = with_two_entities();
    let body = Body::Fire(fire(EntityId::new(1, 2, 3), EntityId::new(7, 8, 9)));
    let (_, values, _) = said(&mut bridge, &datagram(&body, 0), start());
    assert_eq!(name(&values, "FiringObjectIdentifier"), "dis.1.2.3");
    assert_eq!(name(&values, "TargetObjectIdentifier"), "hla-2");
    assert_eq!(event(&values).issuing_object, "dis.1.2.3");

    // The other way: the federation entity fires at the DIS one, at one that is unknown, and at names of no entity.
    let values = |firing: &str, target: &str, issuer: &str| {
        let mut values = values.clone();
        values.insert("FiringObjectIdentifier", text(firing));
        values.insert("TargetObjectIdentifier", text(target));
        values.insert("EventIdentifier", issued(12, issuer));
        values
    };
    let sent = |bridge: &mut Bridge, values: ParameterValues| {
        let pdus = heard_from_the_federation(bridge, InteractionClass::WeaponFire, &values, Bytes::new());
        let [pdu] = &pdus[..] else { panic!("{pdus:?}") };
        let Body::Fire(fire) = read(pdu).1 else { panic!("not a Fire PDU") };
        (fire.firing, fire.target, fire.event)
    };
    let shooter = EntityId::new(7, 8, 9);
    // A DIS event identifier: a simulation and a number.
    let on_dis = EntityId::new(7, 8, 12);
    assert_eq!(
        sent(&mut bridge, values("hla-2", "dis.9.9.9", "hla-2")),
        (shooter, EntityId::new(9, 9, 9), on_dis)
    );
    assert_eq!(bridge.stats().unknown_names, 0);
    assert_eq!(sent(&mut bridge, values("hla-2", "Blue-7", "hla-2")), (shooter, EntityId::NONE, on_dis));
    assert_eq!(bridge.stats().unknown_names, 1);
    // An issuer without a DIS identifier: the event is that of the simulation of the firing entity.
    assert_eq!(sent(&mut bridge, values("hla-2", "", "Blue-7")), (shooter, EntityId::NONE, on_dis));
    assert_eq!(sent(&mut bridge, values("hla-2", "", "")), (shooter, EntityId::NONE, on_dis));
    // Another simulation issued it.
    let other = EntityId::new(5, 6, 12);
    assert_eq!(sent(&mut bridge, values("hla-2", "", "dis.5.6.0")), (shooter, EntityId::NONE, other));
}

/// An event of an entity that the other side owns does not come back to it.
#[test]
fn events_are_not_sent_back_to_where_their_entity_lives() {
    let mut bridge = with_two_entities();
    // DIS speaks of the federation entity.
    for body in [
        Body::Fire(fire(EntityId::new(7, 8, 9), EntityId::NONE)),
        Body::Detonation(explosion(EntityId::new(7, 8, 9), EntityId::NONE)),
    ] {
        bridge.on_datagram(&datagram(&body, 0x20), source(), start());
        assert_eq!(drain(&mut bridge), (Vec::new(), Vec::new()));
    }
    assert_eq!(bridge.stats().owned_by_federation, 2);
    // The federation speaks of the DIS entity.
    let case = |title: &str| witnesses().into_iter().find(|case| case.title == title).expect("a case");
    for title in ["small-arms", "flare", "impact", "flare-burst", "explosion-of-the-target"] {
        let case = case(title);
        let pdus = heard_from_the_federation(&mut bridge, case.class, &case.values, Bytes::new());
        assert!(pdus.is_empty(), "{title}");
    }
    assert_eq!(bridge.stats().owned_by_federation, 7);
    // An explosion without a source is that of no DIS entity, even when what exploded is one.
    let case = case("explosion-without-source");
    assert_eq!(heard_from_the_federation(&mut bridge, case.class, &case.values, Bytes::new()).len(), 1);
}

/// An explosion is about what exploded, which its simulation says, not about what caused it (IEEE 1278.1-2012, 5.4.4;
/// SISO-STD-001-2025, 7.13.2.7): what one side destroys of the other is news to it.
#[test]
fn an_explosion_crosses_when_what_exploded_is_of_the_side_that_says_it() {
    let mut bridge = with_two_entities();
    let (dis, federation) = (EntityId::new(1, 2, 3), EntityId::new(7, 8, 9));
    // DIS says that its entity exploded, because of the federation's.
    let body = Body::Detonation(explosion(federation, dis));
    let (class, values, _) = said(&mut bridge, &datagram(&body, 0x20), start());
    assert_eq!(class, InteractionClass::Explosion);
    assert_eq!(name(&values, "SourceObjectIdentifier"), "hla-2");
    assert_eq!(name(&values, "ExplodedObjectIdentifier"), "dis.1.2.3");
    // The federation says that its entity exploded, because of the DIS one.
    let case = witnesses().into_iter().find(|case| case.title == "explosion-of-the-target").expect("a case");
    let mut values = case.values.clone();
    values.insert("SourceObjectIdentifier", text("dis.1.2.3"));
    values.insert("ExplodedObjectIdentifier", text("hla-2"));
    let pdus = heard_from_the_federation(&mut bridge, case.class, &values, Bytes::new());
    let [sent] = &pdus[..] else { panic!("{pdus:?}") };
    let (header, Body::Detonation(sent)) = read(sent) else { panic!("not a Detonation PDU") };
    assert_eq!((header.status, sent.firing, sent.target), (0x20, dis, federation));
    assert_eq!(bridge.stats().owned_by_federation, 0);
    // The exploding entity says what exploded when there is no target.
    let bare = Detonation { munition: dis, ..explosion(federation, EntityId::NONE) };
    let (class, _, _) = said(&mut bridge, &datagram(&Body::Detonation(bare), 0x20), start());
    assert_eq!(class, InteractionClass::Explosion);
    // All of the federation: what the gateway, or another, sent there.
    let echo = Body::Detonation(explosion(federation, federation));
    bridge.on_datagram(&datagram(&echo, 0x20), source(), start());
    assert_eq!(drain(&mut bridge), (Vec::new(), Vec::new()));
    assert_eq!(bridge.stats().owned_by_federation, 1);
    // What a gateway brought from DIS is not of the federation: its explosion is on DIS already.
    bridge.on_hla(HlaEvent::OtherGateway { object: Some(handle(2)) }, start());
    assert!(heard_from_the_federation(&mut bridge, case.class, &values, Bytes::new()).is_empty());
    assert_eq!(bridge.stats().owned_by_federation, 2);
}

#[test]
fn nothing_of_the_warfare_crosses_when_it_is_switched_off() {
    let mut config = BridgeConfig::default();
    config.translate.warfare = false;
    let mut bridge = connected(config, start());
    for case in witnesses() {
        if case.kind != "from" {
            bridge.on_datagram(&case.dis, source(), start());
        }
        assert!(heard_from_the_federation(&mut bridge, case.class, &case.values, Bytes::new()).is_empty());
        assert_eq!(drain(&mut bridge).1, []);
    }
}

/// DIS 6 has no PDU status: an expendable and an explosion lose their indicator, and the descriptor of an explosion,
/// which would be read as that of a munition, keeps its type alone.
#[test]
fn dis_6_gets_no_indicator_and_nothing_of_an_explosive() {
    let config = BridgeConfig { output_version: 6, ..BridgeConfig::default() };
    for case in witnesses().iter().filter(|case| case.title.starts_with("explosion-of-the")) {
        let mut bridge = connected(config.clone(), start());
        let pdus = heard_from_the_federation(&mut bridge, case.class, &case.values, Bytes::new());
        let [pdu] = &pdus[..] else { panic!("{pdus:?}") };
        let (header, Body::Detonation(detonation)) = read(pdu) else { panic!("not a Detonation PDU") };
        assert_eq!(header.status, 0);
        assert_eq!(pdu[10], 0);
        let expected = MunitionDescriptor {
            warhead: 0,
            fuse: 0,
            quantity: 0,
            rate: 0,
            munition_type: detonation.descriptor.munition_type,
        };
        assert_eq!(detonation.descriptor, expected);
        assert_eq!(counted(&bridge), [(Loss::ExplosionInDis6, 1)]);
    }
    let case = witnesses().into_iter().find(|case| case.title == "flare").expect("a case");
    let mut bridge = connected(config, start());
    let pdus = heard_from_the_federation(&mut bridge, case.class, &case.values, Bytes::new());
    assert_eq!(pdus[0][10], 0);
    assert_eq!(counted(&bridge), []);
}

/// Parameters of the wrong length are counted and take their default value.
#[test]
fn a_parameter_that_cannot_be_read_takes_its_default_value() {
    let case = witnesses().into_iter().find(|case| case.title == "small-arms").expect("a case");
    let mut values = case.values.clone();
    values.insert("QuantityFired", Bytes::from_static(&[0]));
    let mut bridge = bridge();
    let pdus = heard_from_the_federation(&mut bridge, case.class, &values, Bytes::new());
    let Body::Fire(fire) = read(&pdus[0]).1 else { panic!("not a Fire PDU") };
    assert_eq!(fire.descriptor.quantity, 1);
    assert_eq!(bridge.stats().unreadable_values, 1);
}

/// The PDUs and the parameters of the file with some octets changed: no panic, and the next event goes through.
#[test]
fn damaged_events_never_stop_the_core() {
    let cases = witnesses();
    let mut numbers = Numbers(1278);
    let damage = |octets: &[u8], numbers: &mut Numbers| {
        let mut octets = octets.to_vec();
        for _ in 0..1 + numbers.next() % 4 {
            if !octets.is_empty() {
                let place = numbers.next() as usize % octets.len();
                octets[place] = numbers.next() as u8;
            }
        }
        if numbers.next().is_multiple_of(8) && !octets.is_empty() {
            octets.truncate(numbers.next() as usize % octets.len());
        }
        octets
    };
    let (mut said_count, mut sent) = (0, 0);
    for _ in 0..200 {
        let mut bridge = bridge();
        for case in &cases {
            if case.kind != "from" {
                bridge.on_datagram(&damage(&case.dis, &mut numbers), source(), start());
            }
            said_count += drain(&mut bridge).1.len();
            let damaged = case.values.iter().map(|(name, value)| {
                let whole = numbers.next().is_multiple_of(2);
                (*name, if whole { value.clone() } else { Bytes::from(damage(value, &mut numbers)) })
            });
            let values: ParameterValues = damaged.collect();
            sent += heard_from_the_federation(&mut bridge, case.class, &values, Bytes::new()).len();
        }
        let after = said(&mut bridge, &cases[0].dis, start());
        assert_eq!(after.0, InteractionClass::WeaponFire);
    }
    assert!(said_count > 5_000 && sent > 5_000, "{said_count} said, {sent} sent to DIS");
}
