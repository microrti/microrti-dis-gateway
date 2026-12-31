//! Against the real RPR FOM 2.0 modules, which are not in this repository: the directory named by the
//! environment variable `MICRORTI_RPR_FOM_DIR` holds them (RPR-Foundation_v2.0.xml, RPR-Base_v2.0.xml...).
//!
//! ```text
//! MICRORTI_RPR_FOM_DIR=/path/to/RPR-FOM-v2.0 \
//!     cargo test -p microrti-dis-gateway --test integration rpr_fom:: -- --ignored
//! ```
//!
//! `MICRORTI_RPR_FOM_3_DIR` names the modules of the RPR FOM 3.0 in the same way.
//!
//! For each version a test checks that the datatypes of the attributes and parameters the gateway knows have,
//! in the FOM, the layout its encoders produce. The others run the gateway with the modules: it works with
//! those of version 2.0 and refuses those of version 3.0.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use microrti_dis_gateway::dis::mapping;
use microrti_dis_gateway::dis::pdu::Body;
use microrti_dis_gateway::dis::wire::EntityId;
use microrti_dis_gateway::rpr::datatypes::{
    BeamAntenna, EntityIdentifier, EntityTypeStruct, MarkingStruct, Vector32, WorldLocation,
};
use microrti_dis_gateway::rpr::names::attributes_of;
use microrti_dis_gateway::rpr::v3::appearance::{self, States};
use microrti_dis_gateway::rpr::v3::datatypes as v3;
use microrti_dis_gateway::rpr::v3::parameters::VariableParameters;
use microrti_dis_gateway::rpr::{
    AttributeName, EntityAttributes, InteractionClass, ObjectClass, RprVersion, attr,
};
use microrti_encoding::Encode;

use crate::common::{Harness, TestFederate, ground_vehicle};
use crate::entities::aircraft;
use crate::fom_version::values_3;

/// The directories of the modules of each version.
const VERSION_2: &str = "MICRORTI_RPR_FOM_DIR";
const VERSION_3: &str = "MICRORTI_RPR_FOM_3_DIR";

/// The XML modules in the directory an environment variable names.
fn modules_in(variable: &str) -> Vec<PathBuf> {
    let directory = std::env::var_os(variable).unwrap_or_else(|| panic!("{variable} names no directory"));
    let mut files: Vec<PathBuf> = std::fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("read {variable}: {error}"))
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|extension| extension == "xml"))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no XML module in {variable}");
    files
}

/// The datatypes of the modules, reduced to what decides their octets.
#[derive(Default)]
struct Datatypes {
    /// Simple and enumerated datatypes: their representation.
    representation: BTreeMap<String, String>,
    /// Fixed records: field datatypes in order.
    records: BTreeMap<String, Vec<String>>,
    /// Fixed records: field names in order.
    fields: BTreeMap<String, Vec<String>>,
    /// Arrays: encoding, element datatype, cardinality.
    arrays: BTreeMap<String, (String, String, String)>,
    /// Variant records: discriminant datatype, alternatives by enumerator name.
    variants: BTreeMap<String, (String, BTreeMap<String, String>)>,
    /// Enumerators: value by enumerated datatype and enumerator name.
    enumerators: BTreeMap<(String, String), String>,
    /// Basic datatypes: size and endianness.
    basic: BTreeMap<String, (String, String)>,
    /// The full names of the object and interaction classes.
    classes: BTreeSet<String>,
    /// Attribute datatypes by class short name and attribute name.
    attributes: BTreeMap<(String, String), String>,
    /// Parameter datatypes by interaction class short name and parameter name.
    parameters: BTreeMap<(String, String), String>,
}

fn child<'a>(node: roxmltree::Node<'a, 'a>, name: &str) -> Option<String> {
    node.children()
        .find(|c| c.tag_name().name() == name)
        .and_then(|c| c.text())
        .map(|text| text.trim().to_owned())
}

fn load(variable: &str) -> Datatypes {
    let mut types = Datatypes::default();
    for path in modules_in(variable) {
        let text = std::fs::read_to_string(&path).expect("read a module");
        let document = roxmltree::Document::parse(&text).expect("parse a module");
        for node in document.descendants() {
            let Some(name) = child(node, "name") else { continue };
            if ["objectClass", "interactionClass"].contains(&node.tag_name().name()) {
                let mut path: Vec<String> =
                    node.ancestors().filter_map(|class| child(class, "name")).collect();
                path.reverse();
                types.classes.insert(path.join("."));
            }
            match node.tag_name().name() {
                "basicData" => {
                    types.basic.insert(
                        name,
                        (child(node, "size").unwrap_or_default(), child(node, "endian").unwrap_or_default()),
                    );
                }
                "simpleData" | "enumeratedData" => {
                    types
                        .representation
                        .insert(name.clone(), child(node, "representation").unwrap_or_default());
                    for enumerator in node.children().filter(|c| c.tag_name().name() == "enumerator") {
                        let key = (name.clone(), child(enumerator, "name").unwrap_or_default());
                        types.enumerators.insert(key, child(enumerator, "value").unwrap_or_default());
                    }
                }
                "arrayData" => {
                    let array = (
                        child(node, "encoding").unwrap_or_default(),
                        child(node, "dataType").unwrap_or_default(),
                        child(node, "cardinality").unwrap_or_default(),
                    );
                    types.arrays.insert(name, array);
                }
                "fixedRecordData" => {
                    let fields = |what: &str| {
                        node.children()
                            .filter(|c| c.tag_name().name() == "field")
                            .map(|field| child(field, what).unwrap_or_default())
                            .collect()
                    };
                    types.records.insert(name.clone(), fields("dataType"));
                    types.fields.insert(name, fields("name"));
                }
                "variantRecordData" => {
                    let alternatives = node
                        .children()
                        .filter(|c| c.tag_name().name() == "alternative")
                        .map(|a| {
                            (
                                child(a, "enumerator").unwrap_or_default(),
                                child(a, "dataType").unwrap_or_default(),
                            )
                        })
                        .collect();
                    types.variants.insert(name, (child(node, "dataType").unwrap_or_default(), alternatives));
                }
                "objectClass" => {
                    for attribute in node.children().filter(|c| c.tag_name().name() == "attribute") {
                        let key = (name.clone(), child(attribute, "name").unwrap_or_default());
                        types.attributes.insert(key, child(attribute, "dataType").unwrap_or_default());
                    }
                }
                "interactionClass" => {
                    for parameter in node.children().filter(|c| c.tag_name().name() == "parameter") {
                        let key = (name.clone(), child(parameter, "name").unwrap_or_default());
                        types.parameters.insert(key, child(parameter, "dataType").unwrap_or_default());
                    }
                }
                _ => {}
            }
        }
    }
    types
}

impl Datatypes {
    /// The octet layout of a datatype as a list of basic representations; arrays and variant records
    /// appear as `array(<encoding> of <element layout>)` and `variant(<name>)`.
    fn layout(&self, name: &str) -> Vec<String> {
        // The basic and simple datatypes of the standard MIM, which the RPR modules use without defining.
        const STANDARD: [&str; 9] = [
            "HLAoctet",
            "HLAoctetPairBE",
            "HLAinteger16BE",
            "HLAinteger32BE",
            "HLAinteger64BE",
            "HLAfloat32BE",
            "HLAfloat64BE",
            "HLAASCIIchar",
            "HLAunicodeChar",
        ];
        if self.basic.contains_key(name) || STANDARD.contains(&name) {
            return vec![name.to_owned()];
        }
        if let Some(representation) = self.representation.get(name) {
            return self.layout(representation);
        }
        if let Some(fields) = self.records.get(name) {
            return fields.iter().flat_map(|field| self.layout(field)).collect();
        }
        if let Some((encoding, element, cardinality)) = self.arrays.get(name) {
            if encoding == "HLAfixedArray" {
                let count: usize = cardinality.parse().unwrap_or(0);
                return (0..count).flat_map(|_| self.layout(element)).collect();
            }
            return vec![format!("array({encoding} of {})", self.layout(element).join(" "))];
        }
        if self.variants.contains_key(name) {
            return vec![format!("variant({name})")];
        }
        vec![format!("unknown({name})")]
    }

    fn attribute(&self, class: &str, attribute: &str) -> Vec<String> {
        let datatype = self.attributes.get(&(class.to_owned(), attribute.to_owned()));
        self.layout(datatype.unwrap_or_else(|| panic!("no attribute {class}.{attribute}")))
    }

    fn parameter(&self, class: &str, parameter: &str) -> Vec<String> {
        let datatype = self.parameters.get(&(class.to_owned(), parameter.to_owned()));
        self.layout(datatype.unwrap_or_else(|| panic!("no parameter {class}.{parameter}")))
    }

    /// The alternatives of a variant record by discriminant value, as layouts.
    fn alternatives(&self, name: &str) -> (Vec<String>, BTreeMap<u32, Vec<String>>) {
        let (discriminant, alternatives) =
            self.variants.get(name).unwrap_or_else(|| panic!("no variant {name}"));
        let by_value = alternatives
            .iter()
            .flat_map(|(enumerators, datatype)| enumerators.split(',').map(move |e| (e.trim(), datatype)))
            .map(|(enumerator, datatype)| {
                let value =
                    self.enumerators.get(&(discriminant.clone(), enumerator.to_owned())).expect("enumerator");
                (value.parse().expect("a number"), self.layout(datatype))
            })
            .collect();
        (self.layout(discriminant), by_value)
    }

    /// The octet boundary value of a datatype (IEEE 1516.2-2025, 4.14.8 and after).
    fn boundary(&self, name: &str) -> usize {
        let largest = |names: &mut dyn Iterator<Item = &String>| names.map(|name| self.boundary(name)).max();
        if let Some((size, _)) = self.basic.get(name) {
            size.parse::<usize>().expect("a size") / 8
        } else if let Some(representation) = self.representation.get(name) {
            self.boundary(representation)
        } else if let Some(fields) = self.records.get(name) {
            largest(&mut fields.iter()).expect("a field")
        } else if let Some((encoding, element, _)) = self.arrays.get(name) {
            self.boundary(element).max(if encoding == "HLAvariableArray" { 4 } else { 1 })
        } else if let Some((discriminant, alternatives)) = self.variants.get(name) {
            self.boundary(discriminant).max(largest(&mut alternatives.values()).expect("an alternative"))
        } else {
            match name {
                "HLAoctet" | "HLAbyte" => 1,
                "HLAunicodeChar" => 2,
                "HLAinteger32BE" | "HLAfloat32BE" => 4,
                "HLAfloat64BE" | "HLAinteger64BE" | "HLAinteger64Time" => 8,
                _ => panic!("no datatype {name}"),
            }
        }
    }
}

fn repeat(item: &str, count: usize) -> Vec<String> {
    vec![item.to_owned(); count]
}

fn list(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}

const U8: &str = "HLAoctet";
/// The octet of the RPR FOM 3.0.
const U8_3: &str = "RPRunsignedInteger8BE";
const U16: &str = "RPRunsignedInteger16BE";
const U32: &str = "RPRunsignedInteger32BE";
const U64: &str = "RPRunsignedInteger64BE";
const F32: &str = "HLAfloat32BE";
const F64: &str = "HLAfloat64BE";
const NAME: &str = "array(RPRnullTerminatedArray of HLAASCIIchar)";

#[test]
#[ignore = "needs the RPR FOM 2.0 modules: set MICRORTI_RPR_FOM_DIR, run with --ignored"]
fn the_rpr_datatypes_have_the_layouts_the_gateway_encodes() {
    let types = load(VERSION_2);
    for (name, size) in [("RPRunsignedInteger8BE", "8"), (U16, "16"), (U32, "32"), (U64, "64")] {
        let (actual, endian) = &types.basic[name];
        assert_eq!((actual.as_str(), endian.as_str()), (size, "Big"), "{name}");
    }
    let vector = repeat(F32, 3);
    let entity_type = list(&[U8, U8, U16, U8, U8, U8, U8]);
    let spatial_base = [repeat(F64, 3), list(&[U8]), vector.clone()].concat();

    // BaseEntity, PhysicalEntity, Platform, Lifeform.
    assert_eq!(types.attribute("BaseEntity", "EntityIdentifier"), repeat(U16, 3));
    assert_eq!(types.attribute("BaseEntity", "EntityType"), entity_type);
    assert_eq!(types.attribute("PhysicalEntity", "AlternateEntityType"), entity_type);
    assert_eq!(types.attribute("PhysicalEntity", "ForceIdentifier"), list(&[U8]));
    assert_eq!(types.attribute("PhysicalEntity", "Marking"), repeat(U8, 12));
    for attribute in ["DamageState", "CamouflageType", "TrailingEffectsCode"] {
        assert_eq!(types.attribute("PhysicalEntity", attribute), list(&[U32]), "{attribute}");
    }
    assert_eq!(types.attribute("Platform", "HatchState"), list(&[U32]));
    for attribute in ["StanceCode", "PrimaryWeaponState", "SecondaryWeaponState", "ComplianceState"] {
        assert_eq!(types.attribute("Lifeform", attribute), list(&[U32]), "{attribute}");
    }
    for flag in microrti_dis_gateway::rpr::Flag::ALL {
        let attribute = flag.attribute();
        assert_eq!(types.attribute(attribute.class.short_name(), attribute.name), list(&[U8]), "{attribute}");
    }
    assert_eq!(types.attribute("BaseEntity", "Spatial"), ["variant(SpatialVariantStruct)"]);
    let (discriminant, spatial) = types.alternatives("SpatialVariantStruct");
    assert_eq!(discriminant, [U8]);
    let shapes = [
        (1, vec![]),
        (2, vec![vector.clone()]),
        (3, vec![vector.clone(), vector.clone()]),
        (4, vec![vector.clone(), vector.clone(), vector.clone()]),
        (5, vec![vector.clone(), vector.clone()]),
    ];
    for (algorithm, extra) in shapes {
        let expected = [spatial_base.clone(), extra.concat()].concat();
        assert_eq!(spatial[&algorithm], expected, "dead reckoning algorithm {algorithm}");
    }
    for algorithm in 2..=5 {
        assert_eq!(spatial[&(algorithm + 4)], spatial[&algorithm], "the body-axis twin of {algorithm}");
    }
    assert!(!spatial.contains_key(&0), "no alternative for Other");
    let parts = types.attribute("PhysicalEntity", "ArticulatedParametersArray");
    assert_eq!(
        parts,
        ["array(RPRlengthlessArray of HLAoctet RPRunsignedInteger16BE variant(ParameterValueVariantStruct))"]
    );
    let (discriminant, values) = types.alternatives("ParameterValueVariantStruct");
    assert_eq!(discriminant, [U32]);
    assert_eq!(values[&0], list(&[U32, U32, F32]));
    assert_eq!(values[&1], [list(&[U32]), entity_type.clone()].concat());

    // Radios.
    assert_eq!(types.attribute("EmbeddedSystem", "EntityIdentifier"), repeat(U16, 3));
    assert_eq!(types.attribute("EmbeddedSystem", "HostObjectIdentifier"), [NAME]);
    assert_eq!(types.attribute("EmbeddedSystem", "RelativePosition"), vector);
    for (attribute, layout) in [
        ("CryptographicMode", list(&[U32])),
        ("CryptoSystem", list(&[U16])),
        ("EncryptionKeyIdentifier", list(&[U16])),
        ("Frequency", list(&[U64])),
        ("FrequencyBandwidth", list(&[F32])),
        ("RadioIndex", list(&[U16])),
        ("RadioInputSource", list(&[U8])),
        ("RadioSystemType", list(&[U8, U8, U16, U8, U8, U16])),
        ("RFModulationSystemType", list(&[U16])),
        ("StreamTag", list(&[U64])),
        ("TimeHopInUse", list(&[U8])),
        ("TransmittedPower", list(&[F32])),
        ("TransmitterOperationalStatus", list(&[U8])),
        ("WorldLocation", repeat(F64, 3)),
    ] {
        assert_eq!(types.attribute("RadioTransmitter", attribute), layout, "RadioTransmitter.{attribute}");
    }
    let (discriminant, modulation) = types.alternatives("RFModulationTypeVariantStruct");
    assert_eq!(discriminant, [U16]);
    assert_eq!(modulation.keys().copied().collect::<Vec<_>>(), [1, 2, 3, 4, 5, 6]);
    assert!(modulation.values().all(|layout| layout == &list(&[U16])));
    let (discriminant, spread) = types.alternatives("SpreadSpectrumVariantStruct");
    assert_eq!(discriminant, [U16]);
    assert_eq!(
        spread[&1],
        list(&["HLAinteger16BE", "HLAinteger16BE", "HLAinteger16BE", "HLAinteger16BE", "HLAinteger32BE"])
    );
    let (discriminant, patterns) = types.alternatives("AntennaPatternVariantStruct");
    assert_eq!(discriminant, [U32]);
    assert_eq!(patterns[&1], [vector.clone(), list(&[F32, F32, U8, F32, F32, F32])].concat());
    for (attribute, layout) in [
        ("RadioIndex", list(&[U16])),
        ("ReceivedPower", list(&[F32])),
        ("ReceivedTransmitterIdentifier", list(&[NAME])),
        ("ReceiverOperationalStatus", list(&[U16])),
    ] {
        assert_eq!(types.attribute("RadioReceiver", attribute), layout, "RadioReceiver.{attribute}");
    }

    // Interactions.
    let event = list(&[U16, NAME]);
    for (parameter, layout) in [
        ("EventIdentifier", event.clone()),
        ("FireControlSolutionRange", list(&[F32])),
        ("FireMissionIndex", list(&[U32])),
        ("FiringLocation", repeat(F64, 3)),
        ("FiringObjectIdentifier", list(&[NAME])),
        ("FuseType", list(&[U16])),
        ("InitialVelocityVector", vector.clone()),
        ("MunitionObjectIdentifier", list(&[NAME])),
        ("MunitionType", entity_type.clone()),
        ("QuantityFired", list(&[U16])),
        ("RateOfFire", list(&[U16])),
        ("TargetObjectIdentifier", list(&[NAME])),
        ("WarheadType", list(&[U16])),
    ] {
        assert_eq!(types.parameter("WeaponFire", parameter), layout, "WeaponFire.{parameter}");
    }
    assert_eq!(types.parameter("MunitionDetonation", "ArticulatedPartData"), parts);
    assert_eq!(types.parameter("MunitionDetonation", "DetonationResultCode"), list(&[U8]));
    assert_eq!(types.parameter("MunitionDetonation", "RelativeDetonationLocation"), vector);
    assert_eq!(types.parameter("MunitionDetonation", "FinalVelocityVector"), vector);
    assert_eq!(
        types.parameter("EncodedAudioRadioSignal", "AudioData"),
        list(&[U64, U32, U32, U16, U32, "array(RPRlengthlessArray of HLAoctet)"])
    );
    for class in ["RawBinaryRadioSignal", "ApplicationSpecificRadioSignal"] {
        assert_eq!(types.parameter(class, "HostRadioIndex"), [NAME]);
        assert_eq!(types.parameter(class, "DataRate"), list(&[U32]));
        assert_eq!(types.parameter(class, "SignalDataLength"), list(&[U16]));
        assert_eq!(types.parameter(class, "SignalData"), ["array(RPRlengthlessArray of HLAoctet)"]);
        assert_eq!(types.parameter(class, "TacticalDataLinkType"), list(&[U16]));
        assert_eq!(types.parameter(class, "TDLMessageCount"), list(&[U16]));
    }
    assert_eq!(types.parameter("ApplicationSpecificRadioSignal", "UserProtocolID"), list(&[U32]));
    for parameter in ["DatabaseIndex", "Duration", "StartOffset"] {
        assert_eq!(types.parameter("DatabaseIndexRadioSignal", parameter), list(&[U32]), "{parameter}");
    }
}

/// What the gateway takes an attribute or a parameter of the RPR FOM 3.0 for: a constructed datatype, or the
/// kind of number of a simple or enumerated one.
fn datatype_3(name: &str) -> &'static str {
    match name {
        "EntityType" | "AlternateEntityType" | "MunitionType" | "ExpendableType" | "ExplodingObjectType" => {
            "EntityTypeStruct"
        }
        "EntityIdentifier" => "EntityIdentifierStruct",
        "Spatial" => "SpatialVariantStruct",
        "Marking" => "MarkingStruct",
        "VariableParametersArray" => "VariableParameterVariantStructArray",
        "RelativePosition" | "RelativeDetonationLocation" => "RelativePositionStruct",
        "WorldLocation" | "FiringLocation" | "DetonationLocation" => "LocationStruct",
        "InitialVelocityVector" | "FinalVelocityVector" => "VelocityVectorStruct",
        "EventIdentifier" => "EventIdentifierStruct",
        "AntennaPatternData" => "AntennaPatternVariantStruct",
        "HighFidelityHAVEQUICKData" => "HighFidelityHAVEQUICKStructArray",
        "RadioSystemType" => "RadioTypeStruct",
        "RFModulationSystemParameters" => "RFModulationSystemParametersVariantStruct",
        "RFModulationType" => "RFModulationTypeVariantStruct",
        "AudioData" => "AudioDataTypeStruct",
        "SignalData" => "SignalDataArray",
        "HostRadioIndex" | "ReceivedTransmitterIdentifier" => "RTIobjectId",
        name if name.ends_with("ObjectIdentifier") => "RTIobjectId",
        "ForceIdentifier"
        | "LVCIndicator"
        | "CryptographicMode"
        | "RadioInputSource"
        | "RadioAttachedIndicator"
        | "TransmitterOperationalStatus"
        | "DetonationResultCode" => U8_3,
        "FrequencyHopInUse" | "PseudoNoiseInUse" | "TimeHopInUse" => U8,
        "CryptoSystem"
        | "EncryptionKeyIdentifier"
        | "RadioIndex"
        | "ReceiverOperationalStatus"
        | "WarheadType"
        | "FuseType"
        | "QuantityFired"
        | "RateOfFire"
        | "ExplosiveMaterial"
        | "SignalDataLength"
        | "TacticalDataLinkType"
        | "TDLMessageCount" => U16,
        "FireMissionIndex" | "DataRate" | "UserProtocolID" | "DatabaseIndex" | "Duration" | "StartOffset" => {
            U32
        }
        "Frequency" | "StreamTag" => U64,
        "FrequencyBandwidth" | "Power" | "ReceivedPower" | "FireControlSolutionRange" | "ExplosiveForce" => {
            F32
        }
        _ => panic!("{name}: a datatype to check"),
    }
}

#[test]
#[ignore = "needs the RPR FOM 3.0 modules: set MICRORTI_RPR_FOM_3_DIR, run with --ignored"]
fn the_rpr_fom_3_datatypes_have_the_layouts_the_gateway_encodes() {
    let types = load(VERSION_3);
    let vectors = crate::rpr_fom_3::vectors();
    let with_vectors: BTreeSet<&str> = vectors.values().map(|(datatype, _)| *datatype).collect();
    for (name, size) in [(U8_3, "8"), (U16, "16"), (U32, "32"), (U64, "64")] {
        let (actual, endian) = &types.basic[name];
        assert_eq!((actual.as_str(), endian.as_str()), (size, "Big"), "{name}");
    }

    // Every name the gateway knows is there, with the datatype it takes it for, which has vectors.
    let known = |datatype: &str, name: &str, place: &str| {
        let expected = datatype_3(name);
        if [U8, U8_3, U16, U32, U64, F32].contains(&expected) {
            assert_eq!(types.layout(datatype), [expected], "{place}.{name}");
        } else {
            assert_eq!(datatype, expected, "{place}.{name}");
            assert!(with_vectors.contains(datatype), "{datatype}, of {place}.{name}, has no vector");
        }
    };
    let (mut checked, mut states) = (0, 0);
    for class in ObjectClass::all(RprVersion::V3) {
        let place = class.short_name();
        assert!(types.classes.contains(&class.name()), "no object class {}", class.name());
        // The attributes that carry the DIS appearance: one octet each.
        let appearance: BTreeSet<AttributeName> = (0..=5)
            .flat_map(|domain| appearance::split(*class, domain, States::default()).into_keys())
            .collect();
        for attribute in attributes_of(RprVersion::V3, *class).iter().filter(|a| a.class == *class) {
            let datatype = types.attributes.get(&(place.to_owned(), attribute.name.to_owned()));
            let datatype = datatype.unwrap_or_else(|| panic!("no attribute {attribute}"));
            if appearance.contains(attribute) {
                let layout = types.layout(datatype);
                assert!(layout == [U8] || layout == [U8_3], "{attribute}: {datatype}");
                states += 1;
            } else {
                known(datatype, attribute.name, place);
                checked += 1;
            }
        }
    }
    assert_eq!(states, 239, "attributes of the appearance and of the capabilities");
    for class in InteractionClass::all(RprVersion::V3) {
        let name = class.name(RprVersion::V3);
        assert!(types.classes.contains(name), "no interaction class {name}");
        let ancestors: Vec<&str> = name.split('.').collect();
        for parameter in class.parameters(RprVersion::V3) {
            let datatype = ancestors
                .iter()
                .find_map(|class| types.parameters.get(&((*class).to_owned(), (*parameter).to_owned())));
            known(datatype.unwrap_or_else(|| panic!("no parameter {name}.{parameter}")), parameter, name);
            checked += 1;
        }
        // Nothing of an interaction is left out.
        let all = types.parameters.keys().filter(|(class, _)| ancestors.contains(&class.as_str())).count();
        assert_eq!(class.parameters(RprVersion::V3).len(), all, "{name}: the parameters of the FOM");
    }
    // 3 of BaseEntity, 5 of PhysicalEntity, 3 of EmbeddedSystem, 20 and 5 of the radios; 57 of the events, 20 of
    // the signals.
    assert_eq!(checked, 36 + 77, "names checked");

    // The constructed datatypes, field by field.
    let vector = repeat(F32, 3);
    let entity_type = list(&[U8_3, U8_3, U16, U8_3, U8_3, U8_3, U8_3]);
    const NAME_3: &str = "array(HLAvariableArray of HLAunicodeChar)";
    let octets = format!("array(HLAvariableArray of {U8})");
    let net = list(&[U16, U8_3, U8_3]);
    let quick = [net.clone(), list(&[U8_3, "HLAinteger32BE"]), repeat(U32, 6)].concat();
    for (datatype, layout) in [
        ("EntityTypeStruct", entity_type.clone()),
        ("RadioTypeStruct", entity_type.clone()),
        ("EntityIdentifierStruct", repeat(U16, 3)),
        ("MarkingStruct", [list(&[U8_3]), repeat(U8, 11)].concat()),
        ("RelativePositionStruct", vector.clone()),
        ("VelocityVectorStruct", vector.clone()),
        ("LocationStruct", repeat(F64, 3)),
        ("RTIobjectId", list(&[NAME_3])),
        ("EventIdentifierStruct", list(&[U16, NAME_3])),
        ("HighFidelityHAVEQUICKStruct", quick),
        ("SignalDataArray", vec![octets.clone()]),
        ("AudioDataTypeStruct", [list(&[U64, U16, U32, U16, U32]), vec![octets]].concat()),
    ] {
        assert_eq!(types.layout(datatype), layout, "{datatype}");
    }
    let (encoding, element, _) = &types.arrays["HighFidelityHAVEQUICKStructArray"];
    assert_eq!((encoding.as_str(), element.as_str()), ("HLAvariableArray", "HighFidelityHAVEQUICKStruct"));
    let (encoding, element, _) = &types.arrays["VariableParameterVariantStructArray"];
    assert_eq!((encoding.as_str(), element.as_str()), ("HLAvariableArray", "VariableParameterVariantStruct"));

    // The variant records.
    let other = "variant(DeadReckoningParametersVariantStruct)";
    let begins = [repeat(F64, 3), list(&[U8]), vector.clone()].concat();
    let spatial = |vectors: usize| [begins.clone(), repeat(F32, 3 * vectors), list(&[other])].concat();
    let spatials = [(1, 0), (2, 1), (3, 2), (4, 3), (5, 2), (6, 1), (7, 2), (8, 3), (9, 2)];
    let detail = |major| (major, list(&[U16]));
    let basic = [net, list(&[U16, U32])].concat();
    let sincgars = list(&[U16, U16, U16, U8_3, U8_3, "HLAinteger32BE", U16]);
    let beam = [vector.clone(), list(&[F32, F32, U8_3, F32, F32, F32])].concat();
    for (datatype, discriminant, expected) in [
        ("SpatialVariantStruct", U8_3, spatials.map(|(number, vectors)| (number, spatial(vectors))).to_vec()),
        (
            "DeadReckoningParametersVariantStruct",
            U8_3,
            vec![(0, vec![]), (1, vector.clone()), (2, list(&[U16, F32, F32, F32]))],
        ),
        ("RFModulationTypeVariantStruct", U16, (0..=8).map(detail).collect()),
        (
            "RFModulationSystemParametersVariantStruct",
            U16,
            vec![(1, vec![]), (2, basic.clone()), (3, basic.clone()), (4, basic), (6, sincgars)],
        ),
        ("AntennaPatternVariantStruct", U16, vec![(0, vec![]), (1, beam)]),
        (
            "VariableParameterVariantStruct",
            U8_3,
            vec![
                (0, list(&[U8_3, U16, U32, U8_3, F32])),
                (1, [list(&[U8_3, U16, U32]), entity_type.clone()].concat()),
                (2, list(&[U8_3, U8_3, NAME_3, U16, U16])),
                (3, [list(&[U8_3]), entity_type.clone()].concat()),
                (4, list(&[U8_3, U8_3, U8_3, NAME_3, U16, U8_3, U8_3, U16])),
            ],
        ),
    ] {
        let (actual, alternatives) = types.alternatives(datatype);
        assert_eq!(actual, [discriminant], "{datatype}");
        assert_eq!(alternatives, expected.into_iter().collect(), "{datatype}");
    }
    // The order of the two vectors of an algorithm that has two.
    for (datatype, fields) in [
        ("SpatialRPStruct", ["VelocityVector", "AngularVelocity"].as_slice()),
        ("SpatialFVStruct", &["VelocityVector", "AccelerationVector"]),
        ("SpatialRVStruct", &["VelocityVector", "AccelerationVector", "AngularVelocity"]),
    ] {
        assert_eq!(&types.fields[datatype][3..3 + fields.len()], fields, "{datatype}");
    }

    // The padding: it follows from the octet boundary values.
    fn boundary<T: Encode>() -> usize {
        T::OCTET_BOUNDARY
    }
    for (datatype, value) in [
        ("EntityTypeStruct", boundary::<EntityTypeStruct>()),
        ("RadioTypeStruct", boundary::<v3::RadioType>()),
        ("EntityIdentifierStruct", boundary::<EntityIdentifier>()),
        ("MarkingStruct", boundary::<MarkingStruct>()),
        ("RelativePositionStruct", boundary::<Vector32>()),
        ("LocationStruct", boundary::<WorldLocation>()),
        ("RTIobjectId", boundary::<String>()),
        ("EventIdentifierStruct", boundary::<v3::EventIdentifier>()),
        ("SpatialVariantStruct", boundary::<v3::SpatialVariant>()),
        ("DeadReckoningParametersVariantStruct", boundary::<v3::OtherParameters>()),
        ("ScaledWorldOrientationQuaternionStruct", boundary::<v3::ScaledQuaternion>()),
        ("RFModulationTypeVariantStruct", boundary::<v3::ModulationType>()),
        ("RFModulationSystemParametersVariantStruct", boundary::<v3::ModulationSystem>()),
        ("CCTTSINCGARSModulationStruct", boundary::<v3::CcttSincgars>()),
        ("BasicHAVEQUICKModulationStruct", boundary::<v3::BasicHaveQuick>()),
        ("NETIDStruct", boundary::<v3::NetId>()),
        ("HighFidelityHAVEQUICKStruct", boundary::<v3::HighFidelityHaveQuick>()),
        ("HighFidelityHAVEQUICKStructArray", boundary::<Vec<v3::HighFidelityHaveQuick>>()),
        ("AntennaPatternVariantStruct", boundary::<v3::AntennaPattern>()),
        ("BeamAntennaStruct", boundary::<BeamAntenna>()),
        ("AudioDataTypeStruct", boundary::<v3::AudioData>()),
        ("VariableParameterVariantStructArray", boundary::<VariableParameters>()),
    ] {
        assert_eq!(value, types.boundary(datatype), "octet boundary value of {datatype}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs the RPR FOM 2.0 modules: set MICRORTI_RPR_FOM_DIR, run with --ignored"]
async fn the_gateway_runs_on_the_rpr_fom_modules() {
    let files: Vec<String> = modules_in(VERSION_2).iter().map(|path| path.display().to_string()).collect();
    let harness = Harness::start(|config| config.hla.fom_modules = files).await;
    // The test federate fails if any class, attribute or parameter the gateway uses is missing.
    let federate = harness.federate();
    let state = ground_vehicle(EntityId::new(10, 20, 30));
    harness.send(&Body::EntityState(state.clone()), 6).await;
    let (object, class) = federate.discovered("dis.10.20.30").expect("discovered");
    assert_eq!(class, ObjectClass::GroundVehicle);
    let values = federate.reflected_with(&object, class, attr::SPATIAL).expect("reflected");
    let (attributes, issues) = EntityAttributes::decode(&values);
    assert!(issues.is_empty());
    assert_eq!(mapping::entity_state(&attributes, false), Some(state));
    federate.register(ObjectClass::Aircraft, &aircraft(50.0).encode(ObjectClass::Aircraft));
    harness
        .receive(|pdu, _| matches!(&pdu.body, Body::EntityState(s) if s.entity_id == EntityId::new(5, 6, 7)))
        .await
        .expect("the federation entity reaches DIS");
    harness.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs the RPR FOM 3.0 modules: set MICRORTI_RPR_FOM_3_DIR, run with --ignored"]
async fn the_gateway_runs_on_the_rpr_fom_3_modules() {
    let files: Vec<String> = modules_in(VERSION_3).iter().map(|path| path.display().to_string()).collect();
    let harness = Harness::start(|config| config.hla.fom_modules = files).await;
    let embedded = harness.embedded.clone().expect("embedded");
    // The test federate fails if any class, attribute or parameter the gateway uses is missing.
    let federate = TestFederate::join_as(embedded.ambassador(), &harness.federation, RprVersion::V3, "test");
    let state = ground_vehicle(EntityId::new(10, 20, 30));
    harness.send(&Body::EntityState(state), 7).await;
    let (object, class) = federate.discovered("dis.10.20.30").expect("discovered");
    assert_eq!(class, ObjectClass::GroundVehicle);
    federate.reflected_with(&object, class, attr::SPATIAL).expect("reflected");
    let (class, values) = values_3(&ground_vehicle(EntityId::new(5, 6, 7)));
    federate.register(class, &values);
    harness
        .receive(|pdu, _| matches!(&pdu.body, Body::EntityState(s) if s.entity_id == EntityId::new(5, 6, 7)))
        .await
        .expect("the federation entity reaches DIS");
    harness.stop().await;
}
