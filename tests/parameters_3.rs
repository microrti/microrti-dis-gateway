//! `VariableParametersArray` of the RPR FOM 3.0: articulated and attached parts, separation, entity types and
//! associations, against values calculated by another program (`data/rpr-fom-3.0-parameters.txt`).

use std::collections::BTreeMap;

use microrti_client::Bytes;
use microrti_dis_gateway::bridge::{BridgeConfig, HlaCommand, HlaEvent};
use microrti_dis_gateway::config::Config;
use microrti_dis_gateway::dis::mapping::v3::{variable_parameter, variable_parameter_to_dis};
use microrti_dis_gateway::dis::pdu::EntityState;
use microrti_dis_gateway::dis::wire::{EntityId, Reader, VariableParameter};
use microrti_dis_gateway::rpr::encoding::{from_bytes, to_bytes};
use microrti_dis_gateway::rpr::v3::names::attr::VARIABLE_PARAMETERS;
use microrti_dis_gateway::rpr::v3::parameters::{Layout, VariableParameter as Parameter, VariableParameters};
use microrti_dis_gateway::rpr::{ObjectClass, attr};

use crate::entities_3::{bridge, connected, discover, entity, entity_states, handle, hear, octets, start};
use crate::reference::Numbers;

const PARAMETERS: &str = include_str!("data/rpr-fom-3.0-parameters.txt");

/// An array of the file.
struct Witness {
    title: &'static str,
    records: Vec<VariableParameter>,
    /// The octets by layout, in the order of the file.
    layouts: Vec<(&'static str, Vec<u8>)>,
}

fn witnesses() -> (BTreeMap<EntityId, &'static str>, Vec<Witness>) {
    let (mut names, mut arrays) = (BTreeMap::new(), Vec::<Witness>::new());
    for line in PARAMETERS.lines().filter(|line| !line.starts_with('#')) {
        let words: Vec<&str> = line.trim_start().split(' ').collect();
        match (words[0], arrays.last_mut()) {
            ("names", _) => names.extend(words[1..].iter().map(|word| {
                let (id, name) = word.split_once('=').expect("an identifier and a name");
                let id: Vec<u16> = id.split('.').map(|number| number.parse().expect("a number")).collect();
                (EntityId::new(id[0], id[1], id[2]), name)
            })),
            ("parameters", _) => {
                arrays.push(Witness { title: words[1], records: Vec::new(), layouts: Vec::new() });
            }
            ("dis", Some(array)) => {
                array.records.extend(octets(words[1]).chunks(VariableParameter::LEN).map(record));
            }
            (layout, Some(array)) => array.layouts.push((layout, octets(words[1]))),
            (_, None) => panic!("{line}"),
        }
    }
    (names, arrays)
}

fn record(octets: &[u8]) -> VariableParameter {
    VariableParameter::read(&mut Reader::new(octets)).expect("16 octets")
}

#[test]
fn every_record_has_the_octets_of_the_other_program_in_both_directions() {
    let (names, arrays) = witnesses();
    let name_of = |id: EntityId| match names.get(&id) {
        Some(name) => (*name).to_owned(),
        None if id.is_none() => String::new(),
        None => format!("dis.{}.{}.{}", id.address.site, id.address.application, id.number),
    };
    let id_of = |name: &str| {
        let known = names.iter().find(|(_, known)| **known == name).map(|(id, _)| *id);
        known.unwrap_or(if name == "dis.55.55.55" { EntityId::new(55, 55, 55) } else { EntityId::NONE })
    };
    let (mut types, mut unlisted) = (BTreeMap::new(), 0);
    for Witness { title, records, layouts } in &arrays {
        let parameters: Vec<Parameter> =
            records.iter().filter_map(|record| variable_parameter(record, &name_of)).collect();
        assert_eq!(parameters.len(), records.len(), "{title}");
        let back: Vec<VariableParameter> =
            parameters.iter().filter_map(|parameter| variable_parameter_to_dis(parameter, &id_of)).collect();
        assert_eq!(back, *records, "{title}");
        assert_eq!(
            layouts.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
            ["literal", "apart", "aligned", "extendable"]
        );
        for (layout, octets) in layouts {
            let read: VariableParameters =
                from_bytes(octets).unwrap_or_else(|error| panic!("{title}, {layout}: {error}"));
            let (others, listed): (Vec<_>, Vec<_>) =
                read.records.into_iter().partition(|record| matches!(record, Parameter::Other(_)));
            assert_eq!(listed, parameters, "{title}, {layout}");
            unlisted += others.len();
            assert_eq!(others.len(), usize::from(title.starts_with("unlisted")), "{title}, {layout}");
            assert!(others.iter().all(|other| variable_parameter_to_dis(other, &id_of).is_none()));
            // Cut anywhere, it is not taken for another layout.
            for length in 0..octets.len() {
                let cut = from_bytes::<VariableParameters>(&octets[..length]);
                assert!(cut.is_err(), "{title}, {layout}, cut to {length} octets: {cut:?}");
            }
        }
        if !title.starts_with("unlisted") {
            for (layout, octets) in [(Layout::Literal, &layouts[0].1), (Layout::Aligned, &layouts[2].1)] {
                let written = to_bytes(&VariableParameters { layout, records: parameters.clone() });
                assert_eq!(written.as_ref(), octets, "{title}, {layout:?}");
            }
        }
        for record in records {
            *types.entry(record.record_type).or_insert(0) += 1;
        }
    }
    assert_eq!((arrays.len(), unlisted), (57, 12 * 4));
    assert_eq!(types.keys().copied().collect::<Vec<u8>>(), [0, 1, 2, 3, 4]);
    assert!(types.values().all(|count| *count >= 10), "{types:?}");
}

/// Octets of the file with some of them changed, and any octets: read or refused, never a panic; what is read is written
/// and read again the same.
#[test]
fn damaged_arrays_are_read_or_refused_without_a_panic() {
    let (_, arrays) = witnesses();
    let mut numbers = Numbers(2026);
    let (mut read, mut refused) = (0, 0);
    let mut check = |octets: &[u8]| match from_bytes::<VariableParameters>(octets) {
        Ok(mut parameters) => {
            for layout in [Layout::Literal, Layout::Aligned] {
                parameters.layout = layout;
                let written = to_bytes(&parameters);
                let again: VariableParameters = from_bytes(&written).expect("what the crate wrote");
                assert_eq!(to_bytes(&VariableParameters { layout, ..again }), written);
            }
            read += 1;
        }
        Err(_) => refused += 1,
    };
    for _ in 0..500 {
        for (_, octets) in arrays.iter().flat_map(|array| &array.layouts) {
            let mut octets = octets.clone();
            for _ in 0..1 + numbers.next() % 3 {
                let at = numbers.next() as usize % octets.len();
                octets[at] = numbers.next() as u8;
            }
            if numbers.next().is_multiple_of(8) {
                octets.truncate(numbers.next() as usize % octets.len());
            }
            check(&octets);
        }
        let any: Vec<u8> = (0..numbers.next() % 120).map(|_| numbers.next() as u8).collect();
        check(&any);
        check(&[&[0, 0, 0, 1][..], &any].concat());
    }
    assert!(read > 10_000 && refused > 10_000, "{read} read, {refused} refused");
}

#[test]
fn records_dis_does_not_define_are_dropped() {
    let name_of = |_| String::new();
    for record_type in 5..=255 {
        let record = VariableParameter { record_type, data: [7; 15] };
        assert_eq!(variable_parameter(&record, &name_of), None);
    }
}

/// The records of the array the witness file calls `title`.
fn records(title: &str) -> Vec<VariableParameter> {
    let (_, arrays) = witnesses();
    arrays.into_iter().find(|array| array.title == title).expect("an array of the file").records
}

fn octets_of(title: &str, layout: &str) -> Vec<u8> {
    let (_, arrays) = witnesses();
    let array = arrays.into_iter().find(|array| array.title == title).expect("an array of the file");
    array.layouts.into_iter().find(|(name, _)| *name == layout).expect("a layout").1
}

#[test]
fn the_configuration_chooses_the_layout_written_and_every_layout_is_read() {
    let state = EntityState { variable_parameters: records("gun-on-turret"), ..entity(1, 1, 7) };
    let configured =
        |text: &str| BridgeConfig::from_config(&Config::from_toml(text).expect("a configuration"));
    for (text, layout) in [
        ("", "literal"),
        ("[hla]\nvariable_parameters = \"literal\"\n", "literal"),
        ("[hla]\nvariable_parameters = \"aligned\"\n", "aligned"),
    ] {
        let mut bridge = connected(configured(text), start());
        let sent = hear(&mut bridge, &state, start());
        let [HlaCommand::Register { values, .. }] = &sent[..] else { panic!("{sent:?}") };
        assert_eq!(values[&VARIABLE_PARAMETERS].as_ref(), octets_of("gun-on-turret", layout), "{text}");
    }
    assert!(Config::from_toml("[hla]\nvariable_parameters = \"extendable\"\n").is_err());

    let sent = hear(&mut bridge(), &state, start());
    let [HlaCommand::Register { class, values, .. }] = &sent[..] else { panic!("{sent:?}") };
    for layout in ["literal", "apart", "aligned", "extendable"] {
        let mut values = values.clone();
        values.insert(VARIABLE_PARAMETERS, Bytes::from(octets_of("gun-on-turret", layout)));
        let mut bridge = bridge();
        discover(&mut bridge, 1, *class, &values, Bytes::new(), start());
        assert_eq!(
            entity_states(&mut bridge)[0].1.variable_parameters,
            state.variable_parameters,
            "{layout}"
        );
    }
}

/// The parent of a separation and the other entity of an association, in the array of the last command.
fn names(commands: &[HlaCommand]) -> Vec<String> {
    let [HlaCommand::Register { values, .. } | HlaCommand::Update { values, .. }] = commands else {
        panic!("{commands:?}")
    };
    let array: VariableParameters = from_bytes(&values[&VARIABLE_PARAMETERS]).expect("an array");
    let name = |parameter: Parameter| match parameter {
        Parameter::Separation { parent, .. } => parent,
        Parameter::Association { object, .. } => object,
        other => panic!("{other:?}"),
    };
    array.records.into_iter().map(name).collect()
}

/// A separation from `parent`, then an association with `other`.
fn separated(number: u16, parent: EntityId, other: EntityId) -> EntityState {
    let mut separation = VariableParameter { record_type: 2, data: [0; 15] };
    let mut association = VariableParameter { record_type: 4, data: [0; 15] };
    for (at, value) in [other.address.site, other.address.application, other.number].into_iter().enumerate() {
        association.data[3 + 2 * at..5 + 2 * at].copy_from_slice(&value.to_be_bytes());
    }
    for (at, value) in
        [parent.address.site, parent.address.application, parent.number].into_iter().enumerate()
    {
        separation.data[3 + 2 * at..5 + 2 * at].copy_from_slice(&value.to_be_bytes());
    }
    EntityState { variable_parameters: vec![separation, association], ..entity(2, 1, number) }
}

#[test]
fn entities_are_named_in_the_federation_and_numbered_on_dis() {
    let at = start();
    let mut bridge = bridge();
    // A federation object with a DIS identifier of its own, under a name of its own.
    let blue = EntityState { entity_id: EntityId::new(9, 9, 9), ..entity(1, 2, 1) };
    let sent = hear(&mut crate::entities_3::bridge(), &blue, at);
    let [HlaCommand::Register { class, values, .. }] = &sent[..] else { panic!("{sent:?}") };
    bridge.on_hla(HlaEvent::Discovered { object: handle(1), class: *class, name: "Bleu-é".into() }, at);
    bridge.on_hla(HlaEvent::Reflected { object: handle(1), values: values.clone(), tag: Bytes::new() }, at);
    bridge.drain();

    // Nobody; an entity not heard yet.
    let unheard = EntityId::new(1, 2, 50);
    let sent = hear(&mut bridge, &separated(1, EntityId::NONE, unheard), at);
    assert_eq!(names(&sent), ["", "dis.1.2.50"]);
    // The federation object; the same entity, heard and registered under another name than the one asked for.
    let sent = hear(&mut bridge, &entity(1, 1, 50), at);
    let [HlaCommand::Register { key, .. }] = sent[..] else { panic!("{sent:?}") };
    let renamed = HlaEvent::Registered { key, object: handle(2), name: "HLA-2".into() };
    bridge.on_hla(renamed, at);
    let sent = hear(&mut bridge, &separated(1, blue.entity_id, unheard), at);
    assert_eq!(names(&sent), ["Bleu-é", "HLA-2"]);

    // From the federation: the names of both, of an object of nobody, and a name in the style of the gateway.
    let mut told = |number: u8, names: [&str; 2]| {
        let records = vec![
            Parameter::Separation {
                reason: 1,
                pre_entity: 2,
                parent: names[0].to_owned(),
                station: 3,
                station_number: 4,
            },
            Parameter::Association {
                change: 1,
                status: 2,
                association: 3,
                object: names[1].to_owned(),
                own_station: 4,
                connection: 5,
                group_member: 6,
                group: 7,
            },
        ];
        let sent = hear(&mut crate::entities_3::bridge(), &entity(2, 1, 100 + u16::from(number)), at);
        let [HlaCommand::Register { values, .. }] = &sent[..] else { panic!("{sent:?}") };
        let mut values = values.clone();
        values
            .insert(VARIABLE_PARAMETERS, to_bytes(&VariableParameters { layout: Layout::Aligned, records }));
        discover(&mut bridge, number, ObjectClass::Munition, &values, Bytes::new(), at);
        let parameters = entity_states(&mut bridge).remove(0).1.variable_parameters;
        let id = |record: &VariableParameter| {
            let number = |at: usize| u16::from_be_bytes([record.data[at], record.data[at + 1]]);
            EntityId::new(number(3), number(5), number(7))
        };
        (id(&parameters[0]), id(&parameters[1]))
    };
    assert_eq!(told(3, ["Bleu-é", "HLA-2"]), (blue.entity_id, unheard));
    assert_eq!(told(4, ["", "somebody"]), (EntityId::NONE, EntityId::NONE));
    assert_eq!(told(5, ["dis.4.5.6", "hla-3"]), (EntityId::new(4, 5, 6), EntityId::new(1, 2, 103)));
}

#[test]
fn an_unreadable_array_is_left_out_and_the_entity_still_goes_to_dis() {
    let sent = hear(&mut bridge(), &entity(1, 1, 1), start());
    let [HlaCommand::Register { class, values, .. }] = &sent[..] else { panic!("{sent:?}") };
    let mut values = values.clone();
    // Two elements said, one given.
    let mut octets = octets_of("turret", "literal");
    octets[3] = 2;
    values.insert(VARIABLE_PARAMETERS, Bytes::from(octets));
    let mut bridge = bridge();
    discover(&mut bridge, 1, *class, &values, Bytes::new(), start());
    let sent = entity_states(&mut bridge);
    assert_eq!((sent.len(), sent[0].1.variable_parameters.len()), (1, 0));
    assert!(values.contains_key(&attr::ENTITY_TYPE));
}
