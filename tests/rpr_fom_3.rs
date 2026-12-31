//! The datatypes of the RPR FOM 3.0 against values encoded by another program: `data/rpr-fom-3.0-vectors.txt`
//! comes from a script that reads the XML modules and follows IEEE 1516.2-2025, 4.14, and shares nothing with
//! this crate.

use std::collections::BTreeMap;
use std::fmt::Debug;

use microrti_encoding::{
    Decode, Encode, HLAfloat32BE, HLAoctet, HLAunsignedInteger16BE, HLAunsignedInteger32BE,
    HLAunsignedInteger64BE,
};

use microrti_dis_gateway::rpr::RprVersion::V3;
use microrti_dis_gateway::rpr::datatypes::{
    BeamAntenna, EntityIdentifier, EntityTypeStruct, MarkingStruct, Spatial, Vector32, WorldLocation,
};
use microrti_dis_gateway::rpr::encoding::{from_bytes, to_bytes};
use microrti_dis_gateway::rpr::names::attributes_of;
use microrti_dis_gateway::rpr::v3::datatypes::{
    AntennaPattern, AudioData, BasicHaveQuick, CcttSincgars, EventIdentifier, HighFidelityHaveQuick,
    ModulationSystem, ModulationType, NetId, OtherParameters, RadioType, ScaledQuaternion, SpatialVariant,
};
use microrti_dis_gateway::rpr::v3::parameters::VariableParameters;
use microrti_dis_gateway::rpr::{InteractionClass, ObjectClass};

use crate::reference::Numbers;

/// The vectors: datatype and octets by name.
pub fn vectors() -> BTreeMap<&'static str, (&'static str, Vec<u8>)> {
    include_str!("data/rpr-fom-3.0-vectors.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            let mut words = line.split('\t');
            let mut word = || words.next().expect("name, datatype, octets");
            let (name, datatype, hex) = (word(), word(), word());
            assert!(hex.len().is_multiple_of(2), "{line}");
            let octets = (0..hex.len())
                .step_by(2)
                .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).expect("hexadecimal"))
                .collect();
            (name, (datatype, octets))
        })
        .collect()
}

/// Checks values against the vectors, and in the end that no vector was forgotten.
struct Check {
    left: BTreeMap<&'static str, (&'static str, Vec<u8>)>,
}

impl Check {
    fn value<T: Encode + Decode + PartialEq + Debug>(&mut self, name: &str, datatype: &str, value: T) {
        let (expected, octets) = self.left.remove(name).unwrap_or_else(|| panic!("no vector {name}"));
        assert_eq!(datatype, expected, "{name}");
        assert_eq!(to_bytes(&value).as_ref(), octets, "{name}: {value:?}");
        assert_eq!(from_bytes::<T>(&octets).as_ref(), Ok(&value), "{name}");
        for length in 0..octets.len() {
            assert!(from_bytes::<T>(&octets[..length]).is_err(), "{name}: cut to {length} octets");
        }
    }
}

const LOCATION: WorldLocation = WorldLocation { x: 4_006_740.25, y: -3_362_050.5, z: 3_637_870.125 };
const ORIENTATION: Vector32 = Vector32 { x: 1.5, y: -0.25, z: 0.75 };
const VELOCITY: Vector32 = Vector32 { x: 10.5, y: -20.25, z: 30.0 };
const NET: NetId = NetId { number: 999, frequency_table: 1, mode: 2 };

/// The position of the vectors, with the fields the algorithm carries.
fn motion(algorithm: u8, is_frozen: bool) -> Spatial {
    let [velocity, acceleration, angular_velocity] = match algorithm {
        1 => [false, false, false],
        2 | 6 => [true, false, false],
        3 | 7 => [true, false, true],
        4 | 8 => [true, true, true],
        5 | 9 => [true, true, false],
        _ => return Spatial { algorithm, ..Spatial::default() },
    };
    let only = |carried: bool, vector: Vector32| if carried { vector } else { Vector32::default() };
    Spatial {
        algorithm,
        world_location: LOCATION,
        is_frozen,
        orientation: ORIENTATION,
        velocity: only(velocity, VELOCITY),
        acceleration: only(acceleration, Vector32 { x: 0.5, y: -1.5, z: 9.75 }),
        angular_velocity: only(angular_velocity, Vector32 { x: 0.125, y: -0.0625, z: 0.25 }),
    }
}

#[test]
fn every_datatype_has_the_octets_of_the_vectors() {
    let mut check = Check { left: vectors() };

    // Positions: each algorithm with each kind of other parameters.
    const SPATIAL: &str = "SpatialVariantStruct";
    let others = [
        ("none", OtherParameters::None),
        ("euler", OtherParameters::LocalEulerAngles(Vector32 { x: 0.5, y: -0.5, z: 0.25 })),
        (
            "quaternion",
            OtherParameters::WorldQuaternion(ScaledQuaternion {
                scaled_0: 32768,
                x: 0.5,
                y: -0.25,
                z: 0.125,
            }),
        ),
    ];
    let algorithms = [
        ("static", 1, false),
        ("fpw", 2, true),
        ("rpw", 3, false),
        ("rvw", 4, true),
        ("fvw", 5, false),
        ("fpb", 6, true),
        ("rpb", 7, false),
        ("rvb", 8, true),
        ("fvb", 9, false),
    ];
    for (kind, other) in others {
        for (algorithm, number, is_frozen) in algorithms {
            let value = SpatialVariant { motion: motion(number, is_frozen), other };
            check.value(&format!("spatial.{algorithm}.{kind}"), SPATIAL, value);
        }
    }
    for (name, algorithm) in [("other", 0), ("cpc", 10), ("unlisted", 200)] {
        let value = SpatialVariant { motion: motion(algorithm, false), other: OtherParameters::None };
        assert!(!value.motion.has_location());
        check.value(&format!("spatial.{name}"), SPATIAL, value);
    }
    let value = SpatialVariant { motion: motion(1, false), other: OtherParameters::Other(3) };
    check.value("spatial.static.unlisted", SPATIAL, value);
    let value = SpatialVariant { motion: motion(4, true), other: OtherParameters::Other(255) };
    check.value("spatial.rvw.unlisted", SPATIAL, value);

    // Entities and events.
    let kind = EntityTypeStruct {
        kind: 1,
        domain: 2,
        country: 225,
        category: 3,
        subcategory: 4,
        specific: 5,
        extra: 6,
    };
    check.value("entity_type", "EntityTypeStruct", kind);
    let identifier = EntityIdentifier { site: 10, application: 20, number: 30 };
    check.value("entity_identifier", "EntityIdentifierStruct", identifier);
    let marking = |encoding, text: &[u8]| {
        let mut data = [0; 11];
        data[..text.len()].copy_from_slice(text);
        MarkingStruct { encoding, data }
    };
    check.value("marking.ascii", "MarkingStruct", marking(1, b"EAGLE 7"));
    check.value("marking.utf8", "MarkingStruct", marking(4, "\u{c9}t\u{e9}-\u{e9}".as_bytes()));
    check.value("object_id.empty", "RTIobjectId", String::new());
    check.value("object_id.ascii", "RTIobjectId", "dis.10.20.30".to_owned());
    check.value("object_id.unicode", "RTIobjectId", "\u{e9}\u{6771}\u{1f680}".to_owned());
    check.value("event.empty", "EventIdentifierStruct", EventIdentifier { count: 7, ..Default::default() });
    let event = EventIdentifier { count: 65535, issuing_object: "dis.1.2.3".to_owned() };
    check.value("event.named", "EventIdentifierStruct", event);
    check.value("relative_position", "RelativePositionStruct", Vector32 { x: 1.5, y: -2.5, z: 0.25 });
    check.value("velocity", "VelocityVectorStruct", VELOCITY);
    check.value("location", "LocationStruct", LOCATION);

    // Radios.
    let radio =
        RadioType { kind: 7, domain: 2, country: 225, category: 3, subcategory: 11, specific: 7, extra: 2 };
    check.value("radio_type", "RadioTypeStruct", radio);
    let modulations = [
        ("no_statement", 0, 9),
        ("amplitude", 1, 2),
        ("amplitude_and_angle", 2, 1),
        ("angle", 3, 4),
        ("combination", 4, 1),
        ("pulse", 5, 3),
        ("unmodulated", 6, 1),
        ("carrier_phase_shift_modulation_cpsm", 7, 0),
        ("satcom", 8, 1),
        ("unlisted", 9, 0),
    ];
    for (name, major, detail) in modulations {
        let value = ModulationType { major, detail };
        check.value(&format!("modulation.{name}"), "RFModulationTypeVariantStruct", value);
    }
    let quick = BasicHaveQuick { net: NET, word_of_day_index: 4660, time_of_day: 305_419_896 };
    let sincgars = CcttSincgars {
        net_id: 1,
        hop_set_id: 2,
        lockout_set_id: 3,
        start_of_message: 1,
        clear_channel: 0,
        synchronization_time_offset: -5,
        transmission_security_key: 6,
    };
    let systems = [
        ("other", 0, ModulationSystem::Plain(0)),
        ("generic", 1, ModulationSystem::Plain(1)),
        ("have_quick_i", 2, ModulationSystem::HaveQuick1(quick)),
        ("have_quick_ii", 3, ModulationSystem::HaveQuick2(quick)),
        ("saturn", 4, ModulationSystem::Saturn(quick)),
        ("sincgars", 6, ModulationSystem::CcttSincgars(sincgars)),
        ("link_11", 9, ModulationSystem::Plain(9)),
        ("unlisted", 40000, ModulationSystem::Plain(40000)),
    ];
    for (name, number, value) in systems {
        assert_eq!(value.number(), number);
        check.value(&format!("system.{name}"), "RFModulationSystemParametersVariantStruct", value);
    }
    const ANTENNA: &str = "AntennaPatternVariantStruct";
    let beam = BeamAntenna {
        orientation: ORIENTATION,
        azimuth_beamwidth: 0.5,
        elevation_beamwidth: 0.25,
        reference_system: 2,
        ez: 1.0,
        ex: 0.5,
        phase: -0.125,
    };
    check.value("antenna.isotropic", ANTENNA, AntennaPattern::Isotropic);
    check.value("antenna.beam", ANTENNA, AntennaPattern::Beam(beam));
    check.value("antenna.other", ANTENNA, AntennaPattern::Other(2));
    let first = HighFidelityHaveQuick {
        net: NET,
        time_of_day_transmitted: 1,
        time_of_day_delta: -70000,
        word_1: 200_001,
        word_2: 200_002,
        word_3: 200_003,
        word_4: 200_004,
        word_5: 200_005,
        word_6: 300_006,
    };
    let second = HighFidelityHaveQuick {
        net: NetId { number: 1, frequency_table: 0, mode: 1 },
        time_of_day_transmitted: 0,
        time_of_day_delta: 5,
        word_1: 1,
        word_2: 2,
        word_3: 3,
        word_4: 4,
        word_5: 5,
        word_6: 6,
    };
    for (name, value) in [("none", vec![]), ("one", vec![first]), ("two", vec![first, second])] {
        check.value(&format!("have_quick.{name}"), "HighFidelityHAVEQUICKStructArray", value);
    }
    for samples in [0, 1, 3, 4u8] {
        let audio = AudioData {
            stream_tag: 0x0102_0304_0506_0708,
            encoding_type: 4,
            sample_rate: 16000,
            data_length: 8 * u16::from(samples),
            sample_count: samples.into(),
            data: (250..250 + samples).collect(),
        };
        check.value(&format!("audio.{samples}"), "AudioDataTypeStruct", audio);
    }
    check.value("signal_data", "SignalDataArray", vec![HLAoctet(254), HLAoctet(237), HLAoctet(1)]);
    check.value("frequency", "FrequencyHertzUnsignedInteger64", HLAunsignedInteger64BE(121_500_000));
    check.value("bandwidth", "FrequencyHertzFloat32", HLAfloat32BE(25_000.0));
    check.value("status.receiver", "ReceiverReceiverStateEnum16", HLAunsignedInteger16BE(2));
    check.value("u32", "UnsignedInteger32", HLAunsignedInteger32BE(305_419_896));

    // `parameters_3` checks the others.
    let none = VariableParameters::default();
    check.value("variable_parameters.none", "VariableParameterVariantStructArray", none);

    let left: Vec<&str> = check.left.keys().copied().collect();
    // The tags are checked with the dates (`rpr_time.rs`).
    assert_eq!(left, ["tag.absolute", "tag.relative"], "vectors no value was checked against");
}

/// The gateway names what the FOM declares, no more and no less: `data/rpr-fom-3.0-names.txt` comes from a script
/// that reads the XML modules, not from this crate.
#[test]
fn the_names_are_those_of_the_modules() {
    let sorted = |mut names: Vec<&'static str>| {
        names.sort_unstable();
        names
    };
    let object_classes = ObjectClass::all(V3).iter().map(|class| {
        let own = attributes_of(V3, *class).into_iter().filter(|attribute| attribute.class == *class);
        (class.name(), sorted(own.map(|attribute| attribute.name).collect()))
    });
    let interaction_classes = InteractionClass::all(V3)
        .iter()
        .map(|class| (class.name(V3).to_owned(), sorted(class.parameters(V3).to_vec())));
    let mut left: BTreeMap<String, Vec<&str>> = object_classes.chain(interaction_classes).collect();
    for line in include_str!("data/rpr-fom-3.0-names.txt").lines().filter(|line| !line.starts_with('#')) {
        let mut names = line.split(' ');
        let class = names.next().expect("a class");
        let expected = sorted(names.collect());
        assert_eq!(left.remove(class), Some(expected), "{class}");
    }
    assert!(left.is_empty(), "not in the modules: {left:?}");
}

#[test]
fn a_system_or_a_pattern_given_without_its_parameters_is_still_readable() {
    for system in [2, 3, 4, 6] {
        let written: ModulationSystem = from_bytes(&to_bytes(&ModulationSystem::Plain(system))).unwrap();
        assert_eq!(written.number(), system);
        assert_ne!(written, ModulationSystem::Plain(system), "with parameters");
    }
    let isotropic: AntennaPattern = from_bytes(&to_bytes(&AntennaPattern::Other(0))).unwrap();
    assert_eq!(isotropic, AntennaPattern::Isotropic);
    let beam: AntennaPattern = from_bytes(&to_bytes(&AntennaPattern::Other(1))).unwrap();
    assert_eq!(beam, AntennaPattern::Beam(BeamAntenna::default()));
}

/// Decodes any octets as `T`; what decodes is written the same way every time. The number of values read.
fn any_octets<T: Encode + Decode>(numbers: &mut Numbers) -> u32 {
    let mut read = 0;
    for _ in 0..20_000 {
        let length = numbers.next() % 120;
        // Mostly zeros as often as not: discriminants and counts that mean something.
        let sparse = numbers.next().is_multiple_of(2);
        let octets: Vec<u8> = (0..length)
            .map(|_| match numbers.next() {
                number if !sparse => number as u8,
                number if number % 8 == 0 => (number >> 8) as u8 & 7,
                _ => 0,
            })
            .collect();
        if let Ok(value) = microrti_encoding::decode_from_slice::<T>(&octets) {
            let written = to_bytes(&value);
            let again: T = from_bytes(&written).expect("what the crate wrote");
            assert_eq!(to_bytes(&again), written);
            read += 1;
        }
    }
    read
}

#[test]
fn any_octets_are_read_or_refused_without_a_panic() {
    let mut numbers = Numbers(2025);
    let read = [
        any_octets::<SpatialVariant>(&mut numbers),
        any_octets::<OtherParameters>(&mut numbers),
        any_octets::<EventIdentifier>(&mut numbers),
        any_octets::<ModulationType>(&mut numbers),
        any_octets::<ModulationSystem>(&mut numbers),
        any_octets::<AntennaPattern>(&mut numbers),
        any_octets::<Vec<HighFidelityHaveQuick>>(&mut numbers),
        any_octets::<AudioData>(&mut numbers),
        any_octets::<String>(&mut numbers),
    ];
    assert!(read.iter().all(|read| *read > 100), "values read for each datatype: {read:?}");
}
