//! Radios (transmitters, receivers, signals) on the RPR FOM 3.0: the core alone, against values calculated by another
//! program (`data/rpr-fom-3.0-radio.txt`).

use std::net::SocketAddr;

use microrti_client::Bytes;
use microrti_dis_gateway::bridge::{Bridge, BridgeConfig, HlaCommand, HlaEvent, Moment, Output};
use microrti_dis_gateway::dis::frame::{SplitOptions, split};
use microrti_dis_gateway::dis::mapping::v3::Loss;
use microrti_dis_gateway::dis::pdu::{self, Body};
use microrti_dis_gateway::rpr::RprVersion::V3;
use microrti_dis_gateway::rpr::v3::radio::{
    ReceiverAttributes, TransmitterAttributes, signal_of, signal_values,
};
use microrti_dis_gateway::rpr::v3::tag::UserTag;
use microrti_dis_gateway::rpr::{AttributeValues, InteractionClass, ObjectClass, ParameterValues};

use crate::entities_3::{bridge, connected, discover, handle, octets, start};

const RADIO: &str = include_str!("data/rpr-fom-3.0-radio.txt");

/// A case of the file.
#[derive(Default)]
struct Witness {
    /// `transmitter`, `receiver`, `signal`, `shared`, `from` or `from-signal`.
    kind: &'static str,
    title: &'static str,
    dis: Vec<u8>,
    /// The attributes of the objects, one set for each.
    objects: Vec<Vec<(&'static str, Vec<u8>)>>,
    class: Option<InteractionClass>,
    values: ParameterValues,
    back: Vec<Vec<u8>>,
    lost: Vec<Loss>,
}

fn class(name: &str) -> InteractionClass {
    let known = InteractionClass::all(V3).iter().find(|class| class.name(V3) == name);
    *known.unwrap_or_else(|| panic!("no class {name}"))
}

fn loss(word: &str) -> Loss {
    let (word, number) = word.split_once(':').unwrap_or((word, "0"));
    let number: u32 = number.parse().expect("a number");
    let short = || u16::try_from(number).expect("16 bits");
    match word {
        "lvc" => Loss::RadioLvc,
        "attached" => Loss::AttachedIndicator,
        "spread" => Loss::SpreadSpectrum,
        "detail" => Loss::ModulationDetail,
        "antenna" => Loss::AntennaPattern(short()),
        "modulation" => Loss::ModulationParameters(short()),
        "vtp" => Loss::TransmitterRecord(number),
        "signal" => Loss::SignalFields,
        "samples" => Loss::SampleCount,
        _ => panic!("{word}"),
    }
}

fn witnesses() -> Vec<Witness> {
    let mut cases = Vec::<Witness>::new();
    for line in RADIO.lines().filter(|line| !line.starts_with('#')) {
        let words: Vec<&'static str> = line.trim_start().split(' ').collect();
        match (words[0], cases.last_mut()) {
            (kind @ ("receiver" | "signal" | "shared" | "from" | "from-signal"), _) => {
                cases.push(Witness { kind, title: words[1], ..Witness::default() });
            }
            // Also the line that opens each transmitter of a `shared` case, which has no title.
            ("transmitter", case) => match (words.get(1), case) {
                (Some(title), _) => {
                    cases.push(Witness { kind: "transmitter", title, ..Witness::default() });
                }
                (None, Some(case)) => case.objects.push(Vec::new()),
                (None, None) => panic!("{line}"),
            },
            ("dis", Some(case)) => case.dis = octets(words[1]),
            ("attr", Some(case)) => {
                if case.objects.is_empty() {
                    case.objects.push(Vec::new());
                }
                case.objects.last_mut().expect("one").push((words[1], octets(words[2])));
            }
            ("class", Some(case)) => case.class = Some(class(words[1])),
            ("param", Some(case)) => {
                let class = case.class.expect("a class before its parameters");
                let known = class.parameters(V3).iter().find(|known| **known == words[1]);
                let name = known.unwrap_or_else(|| panic!("no parameter {} of {class}", words[1]));
                case.values.insert(name, Bytes::from(octets(words[2])));
            }
            ("back", Some(case)) => case.back.push(octets(words[1])),
            ("lost", Some(case)) => {
                case.lost = words[1..].iter().filter(|word| **word != "-").map(|word| loss(word)).collect();
            }
            _ => panic!("{line}"),
        }
    }
    cases
}

fn case(title: &str) -> Witness {
    witnesses().into_iter().find(|case| case.title == title).expect(title)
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

/// The one command a PDU gives.
fn said(bridge: &mut Bridge, datagram: &[u8], at: Moment) -> HlaCommand {
    bridge.on_datagram(datagram, source(), at);
    match drain(bridge) {
        (pdus, commands) if pdus.is_empty() => match <[HlaCommand; 1]>::try_from(commands) {
            Ok([command]) => command,
            Err(commands) => panic!("{commands:?}"),
        },
        other => panic!("{other:?}"),
    }
}

/// The tag of an update of the time the vectors are dated by.
fn tag(at: Moment) -> Bytes {
    let case = case("generic");
    let HlaCommand::Register { tag, .. } = said(&mut bridge(), &case.dis, at) else { panic!("no object") };
    tag
}

fn object_class(kind: &str) -> ObjectClass {
    if kind == "receiver" { ObjectClass::RadioReceiver } else { ObjectClass::RadioTransmitter }
}

fn attributes(class: ObjectClass, given: &[(&str, Vec<u8>)]) -> AttributeValues {
    let known = microrti_dis_gateway::rpr::names::attributes_of(V3, class);
    given
        .iter()
        .map(|(name, value)| {
            let attribute = known.iter().find(|attribute| attribute.name == *name);
            let attribute = attribute.unwrap_or_else(|| panic!("no attribute {name} of {class}"));
            (*attribute, Bytes::from(value.clone()))
        })
        .collect()
}

fn counted(bridge: &Bridge) -> Vec<(Loss, u64)> {
    bridge.stats().not_carried.iter().map(|(loss, count)| (*loss, *count)).collect()
}

fn once(losses: &[Loss]) -> Vec<(Loss, u64)> {
    let mut lost: Vec<(Loss, u64)> = losses.iter().map(|loss| (*loss, 1)).collect();
    lost.sort_unstable();
    lost
}

/// The PDU with the time of another one: a PDU the gateway dates itself.
fn dated_as(mut pdu: Vec<u8>, other: &[u8]) -> Vec<u8> {
    pdu[4..8].copy_from_slice(&other[4..8]);
    pdu
}

#[test]
fn every_transmitter_and_receiver_has_the_attributes_of_the_other_program_and_comes_back() {
    let mut seen = [0, 0];
    let cases = witnesses();
    for case in cases.iter().filter(|case| ["transmitter", "receiver"].contains(&case.kind)) {
        let title = case.title;
        let class = object_class(case.kind);
        let expected = attributes(class, &case.objects[0]);
        let mut from_dis = bridge();
        let command = said(&mut from_dis, &case.dis, start());
        let HlaCommand::Register { class: registered, values, tag, .. } = command else {
            panic!("{title}: {command:?}");
        };
        assert_eq!(registered, class, "{title}");
        let names = |values: &AttributeValues| values.keys().map(|name| name.name).collect::<Vec<_>>();
        assert_eq!(names(&values), names(&expected), "{title}");
        for (name, value) in &expected {
            assert_eq!(&values[name], value, "{title}: {}", name.name);
        }
        assert_eq!(counted(&from_dis), once(&case.lost), "{title}");
        assert!(UserTag::read(&tag).expect("a tag of the RPR FOM 3.0").is_absolute, "{title}");

        // The typed view reads all of them and writes the same.
        let (again, issues) = match class {
            ObjectClass::RadioReceiver => {
                let (view, issues) = ReceiverAttributes::decode(&values);
                (view.encode(), issues.len())
            }
            _ => {
                let (view, issues) = TransmitterAttributes::decode(&values);
                (view.encode(), issues.len())
            }
        };
        assert_eq!((again, issues), (values.clone(), 0), "{title}");

        let mut to_dis = connected(BridgeConfig::default(), start());
        discover(&mut to_dis, 1, class, &expected, tag, start());
        let (pdus, _) = drain(&mut to_dis);
        assert_eq!(pdus, case.back, "{title}");
        assert_eq!((counted(&to_dis), to_dis.stats().unknown_names), (Vec::new(), 0), "{title}");
        seen[usize::from(case.kind == "receiver")] += 1;
    }
    assert!(seen[0] >= 60 && seen[1] >= 6, "{seen:?}");
}

#[test]
fn every_signal_has_the_parameters_of_the_other_program_and_comes_back() {
    let mut seen = std::collections::BTreeMap::new();
    for case in witnesses().iter().filter(|case| case.kind == "signal") {
        let title = case.title;
        let class = case.class.expect("a class");
        let mut from_dis = bridge();
        let command = said(&mut from_dis, &case.dis, start());
        let HlaCommand::Send { class: sent, values, tag } = command else { panic!("{title}: {command:?}") };
        assert_eq!((sent, &values), (class, &case.values), "{title}");
        assert_eq!(counted(&from_dis), once(&case.lost), "{title}");
        let (signal, issues) = signal_of(class, &values).expect("a signal");
        assert_eq!((signal_values(&signal), issues.len()), (values.clone(), 0), "{title}");

        let mut to_dis = connected(BridgeConfig::default(), start());
        to_dis.on_hla(HlaEvent::Received { class, values, tag }, start());
        assert_eq!(drain(&mut to_dis).0, case.back, "{title}");
        assert_eq!(counted(&to_dis), Vec::new(), "{title}");
        *seen.entry(class).or_insert(0) += 1;
    }
    assert_eq!(seen.len(), 4, "{seen:?}");
}

/// A core of the gateway with the two transmitters of one stream, those of the other program, with the statuses given.
fn two_on_one_stream(statuses: [u8; 2]) -> (Bridge, Witness) {
    let case = case("one-stream-two-transmitters");
    let mut bridge = connected(BridgeConfig::default(), start());
    for (number, (given, status)) in (1..).zip(case.objects.iter().zip(statuses)) {
        let mut values = attributes(ObjectClass::RadioTransmitter, given);
        let operational = values.keys().find(|name| name.name == "TransmitterOperationalStatus").copied();
        values.insert(operational.expect("a status"), Bytes::from(vec![status]));
        discover(&mut bridge, number, ObjectClass::RadioTransmitter, &values, tag(start()), start());
    }
    drain(&mut bridge);
    (bridge, case)
}

/// The radios, by their host's site, that the PDUs of an audio signal say they come from.
fn heard_from(bridge: &mut Bridge, case: &Witness) -> Vec<u16> {
    let class = case.class.expect("a class");
    bridge.on_hla(HlaEvent::Received { class, values: case.values.clone(), tag: tag(start()) }, start());
    let (pdus, _) = drain(bridge);
    pdus.iter()
        .map(|octets| {
            let cut = split(octets, &SplitOptions::default());
            let Some(Body::Signal(signal)) = pdu::decode(&cut.frames[0]).expect("a PDU").map(|d| d.body)
            else {
                panic!("not a Signal PDU")
            };
            signal.entity_id.address.site
        })
        .collect()
}

#[test]
fn audio_goes_out_from_every_transmitter_of_its_stream() {
    let (mut bridge, case) = two_on_one_stream([2, 2]);
    let class = case.class.expect("a class");
    bridge.on_hla(HlaEvent::Received { class, values: case.values.clone(), tag: tag(start()) }, start());
    assert_eq!(drain(&mut bridge).0, case.back);
}

#[test]
fn only_those_of_its_stream_that_transmit_send_the_audio() {
    let (mut bridge, case) = two_on_one_stream([1, 2]);
    assert_eq!(heard_from(&mut bridge, &case), [4]);
    let (mut bridge, case) = two_on_one_stream([2, 0]);
    assert_eq!(heard_from(&mut bridge, &case), [1]);
    // None says it transmits: the tag of several radios is that of none of them.
    let (mut bridge, case) = two_on_one_stream([1, 0]);
    assert_eq!(heard_from(&mut bridge, &case), Vec::<u16>::new());
    assert_eq!(counted(&bridge), [(Loss::SharedStream, 1)]);
}

#[test]
fn a_transmitter_that_leaves_its_stream_no_longer_sends_it() {
    let (mut bridge, case) = two_on_one_stream([2, 2]);
    let given = attributes(ObjectClass::RadioTransmitter, &case.objects[0]);
    let stream = *given.keys().find(|name| name.name == "StreamTag").expect("a stream tag");
    let elsewhere = AttributeValues::from([(stream, Bytes::from(vec![9; 8]))]);
    bridge.on_hla(HlaEvent::Reflected { object: handle(1), values: elsewhere, tag: tag(start()) }, start());
    drain(&mut bridge);
    assert_eq!(heard_from(&mut bridge, &case), [4]);
    // Removed, the other one leaves nothing that has the tag, which is then read as DIS makes it: from the radio's
    // own identifier.
    bridge.on_hla(HlaEvent::Removed { object: handle(2) }, start());
    drain(&mut bridge);
    assert_eq!(heard_from(&mut bridge, &case), [0x0102]);
}

#[test]
fn what_another_federate_leaves_out_has_its_default_value_and_too_many_samples_are_cut() {
    let minimal = case("minimal-transmitter");
    let mut bridge = bridge();
    let values = attributes(ObjectClass::RadioTransmitter, &minimal.objects[0]);
    discover(&mut bridge, 1, ObjectClass::RadioTransmitter, &values, Bytes::new(), start());
    let (pdus, _) = drain(&mut bridge);
    let pdus: Vec<_> = pdus.into_iter().map(|pdu| dated_as(pdu, &minimal.back[0])).collect();
    assert_eq!(pdus, minimal.back);
    assert_eq!(counted(&bridge), Vec::new());

    let many = case("too-many-samples");
    let mut bridge = connected(BridgeConfig::default(), start());
    let values = attributes(ObjectClass::RadioTransmitter, &many.objects[0]);
    discover(&mut bridge, 1, ObjectClass::RadioTransmitter, &values, tag(start()), start());
    drain(&mut bridge);
    let class = many.class.expect("a class");
    bridge.on_hla(HlaEvent::Received { class, values: many.values.clone(), tag: tag(start()) }, start());
    assert_eq!(drain(&mut bridge).0, many.back);
    assert_eq!(counted(&bridge), once(&many.lost));
}

/// A transmitter that leaves says in a last PDU that it is off.
#[test]
fn a_transmitter_that_leaves_is_said_off() {
    let case = case("generic");
    let mut bridge = bridge();
    let values = attributes(ObjectClass::RadioTransmitter, &case.objects[0]);
    discover(&mut bridge, 1, ObjectClass::RadioTransmitter, &values, tag(start()), start());
    drain(&mut bridge);
    bridge.on_hla(HlaEvent::Removed { object: handle(1) }, start());
    let (pdus, _) = drain(&mut bridge);
    let [last] = &pdus[..] else { panic!("{pdus:?}") };
    let mut off = case.back[0].clone();
    off[28] = 0;
    assert_eq!(dated_as(last.clone(), &off), off);
}

/// DIS 6 has no variable records: the High Fidelity HAVE QUICK ones do not go, and are counted.
#[test]
fn dis_6_has_no_high_fidelity_record() {
    let case = case("two-high-fidelity-records");
    let config = BridgeConfig { output_version: 6, ..BridgeConfig::default() };
    let mut bridge = connected(config, start());
    let values = attributes(ObjectClass::RadioTransmitter, &case.objects[0]);
    discover(&mut bridge, 1, ObjectClass::RadioTransmitter, &values, tag(start()), start());
    let (pdus, _) = drain(&mut bridge);
    let [sent] = &pdus[..] else { panic!("{pdus:?}") };
    // Two records of 40 octets less, and no count of them.
    assert_eq!(sent.len(), case.back[0].len() - 80);
    assert_eq!(sent[30..32], [0, 0]);
    assert_eq!(sent[32..], case.back[0][32..sent.len()]);
    assert_eq!(counted(&bridge), [(Loss::HighFidelityInDis6, 1)]);
}

/// Before DIS 7 the clear channel field of the CCTT SINCGARS record follows the key.
#[test]
fn dis_6_gets_the_older_layout_of_the_cctt_sincgars_record() {
    let parameters = |octets: &[u8]| {
        let cut = split(octets, &SplitOptions::default());
        let Some(Body::Transmitter(sent)) = pdu::decode(&cut.frames[0]).expect("a PDU").map(|d| d.body)
        else {
            panic!("not a Transmitter PDU")
        };
        sent.modulation_parameters
    };
    // The case is a PDU of DIS 6, with a clear channel set.
    let case = case("cctt-sincgars-dis-6");
    assert_eq!(case.dis[0], 6);
    let config = BridgeConfig { output_version: 6, ..BridgeConfig::default() };
    let mut bridge = connected(config, start());
    let values = attributes(ObjectClass::RadioTransmitter, &case.objects[0]);
    discover(&mut bridge, 1, ObjectClass::RadioTransmitter, &values, tag(start()), start());
    let (pdus, _) = drain(&mut bridge);
    let [sent] = &pdus[..] else { panic!("{pdus:?}") };
    assert_eq!(parameters(sent), parameters(&case.dis));
    assert_ne!(parameters(sent), parameters(&case.back[0]));
}

/// What DIS says of its own radios does not come back to it from the federation.
#[test]
fn the_signals_of_a_dis_transmitter_are_not_sent_back() {
    let transmitter = case("generic");
    let mut bridge = bridge();
    said(&mut bridge, &transmitter.dis, start());
    let signal = case("raw");
    let class = signal.class.expect("a class");
    bridge.on_hla(HlaEvent::Received { class, values: signal.values.clone(), tag: tag(start()) }, start());
    assert_eq!(drain(&mut bridge).0, Vec::<Vec<u8>>::new());
    assert_eq!(bridge.stats().owned_by_federation, 1);
}

#[test]
fn radios_switched_off_go_neither_way() {
    let mut config = BridgeConfig::default();
    config.translate.radio = false;
    let mut bridge = connected(config, start());
    for title in ["generic", "hearing", "raw"] {
        bridge.on_datagram(&case(title).dis, source(), start());
    }
    let signal = case("raw");
    let class = signal.class.expect("a class");
    bridge.on_hla(HlaEvent::Received { class, values: signal.values, tag: tag(start()) }, start());
    let values = attributes(ObjectClass::RadioTransmitter, &case("generic").objects[0]);
    discover(&mut bridge, 1, ObjectClass::RadioTransmitter, &values, tag(start()), start());
    let (pdus, commands) = drain(&mut bridge);
    assert!(pdus.is_empty() && commands.is_empty(), "{pdus:?} {commands:?}");
    assert_eq!(bridge.stats().switched_off, 3);
}
