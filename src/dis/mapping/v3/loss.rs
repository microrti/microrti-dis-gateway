//! What is dropped or changed on the way, for want of a place on the other side, and may surprise: the core counts
//! it and logs it once.

use std::fmt;

use crate::rpr::ObjectClass;
use crate::rpr::v3::appearance;
use crate::rpr::v3::parameters::VariableParameter as Parameter;

use super::super::super::appearance::{DEACTIVATED, FROZEN};
use super::super::super::legacy::Legacy;
use super::super::super::pdu::{Detonation, EntityState, Marking};
use super::super::super::wire::{EntityType, VariableParameter};
use super::warfare::detonation_indicator;
use super::{LAST_OTHER_PARAMETERS, LAST_VARIABLE_PARAMETER, LVC_MASK, LVC_SHIFT, split_appearance};

/// Something the other side has no place for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Loss {
    /// An entity's dead reckoning algorithm without an alternative in `SpatialVariantStruct`, sent as 2 (constant
    /// velocity).
    Algorithm(u8),
    /// The type of other parameters of dead reckoning without an alternative in
    /// `DeadReckoningParametersVariantStruct`: they are left out.
    OtherParameters(u8),
    /// The type of a variable parameter record without an alternative in `VariableParameterVariantStruct`, or that
    /// DIS 7 does not define: it is left out.
    VariableParameter(u8),
    /// The force, the marking, the second type, the parts, the live, virtual or constructive indicator, or states of
    /// an environmental entity: its class, `EnvironmentalEntity`, does not derive from `PhysicalEntity`.
    EnvironmentalEntity,
    /// The LVC indicator of a fire or of a detonation: no interaction has a place for it.
    EventLvc,
    /// A detonation type indicator DIS does not define, taken for that of a munition.
    DetonationType(u8),
    /// The exploding entity of a non-munition explosion, for which `Explosion` has no parameter of its own: it has
    /// one for the target and the exploding entity together.
    ExplodingEntity,
    /// The explosive material and force of an explosion sent in DIS 6, which has no descriptor for them.
    ExplosionInDis6,
    /// The LVC indicator of a transmitter, a receiver or a signal: the Communication module has no place for it.
    RadioLvc,
    /// A radio attached indicator DIS does not define, sent as "no statement".
    AttachedIndicator,
    /// Bits of the spread spectrum field that are neither frequency hopping, pseudo noise nor time hopping.
    SpreadSpectrum,
    /// The detail of a major modulation for which `RFModulationTypeVariantStruct` has none.
    ModulationDetail,
    /// The parameters of an antenna pattern of this type, or what of them a beam does not have.
    AntennaPattern(u16),
    /// The modulation parameters of this radio system, or what of them its struct does not have.
    ModulationParameters(u16),
    /// A variable transmitter parameter record of this type, or what of it `HighFidelityHAVEQUICKData` does not have.
    TransmitterRecord(u32),
    /// The High Fidelity HAVE QUICK records of a transmitter sent in DIS 6, which has no variable records.
    HighFidelityInDis6,
    /// Fields of a signal that its interaction class does not have: the data link type of encoded audio, the sample
    /// rate, sample count or further data of the others.
    SignalFields,
    /// A sample count above what the 16-bit field of DIS holds, cut to it.
    SampleCount,
    /// Audio of a stream tag that several radios have, none of which says it transmits: none can be chosen.
    SharedStream,
}

impl Loss {
    /// Whether the two are losses of the same nature, whatever their numbers.
    pub fn is_like(&self, other: &Loss) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}

impl fmt::Display for Loss {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Loss::Algorithm(number) => write!(f, "dead reckoning algorithm {number} sent as 2"),
            Loss::OtherParameters(kind) => write!(f, "dead reckoning parameters of type {kind}"),
            Loss::VariableParameter(kind) => write!(f, "variable parameters of type {kind}"),
            Loss::EnvironmentalEntity => f.write_str("attributes of environmental entities"),
            Loss::EventLvc => f.write_str("the LVC indicator of fires and detonations"),
            Loss::DetonationType(value) => write!(f, "detonation type indicator {value} taken as 0"),
            Loss::ExplodingEntity => f.write_str("the exploding entity of explosions"),
            Loss::ExplosionInDis6 => f.write_str("explosive material and force, in DIS 6"),
            Loss::RadioLvc => f.write_str("the LVC indicator of radios and their signals"),
            Loss::AttachedIndicator => f.write_str("radio attached indicator 3 sent as 0"),
            Loss::SpreadSpectrum => f.write_str("unlisted bits of the spread spectrum field"),
            Loss::ModulationDetail => f.write_str("the detail of an unlisted major modulation"),
            Loss::AntennaPattern(kind) => write!(f, "parameters of antenna patterns of type {kind}"),
            Loss::ModulationParameters(system) => write!(f, "modulation parameters of radio system {system}"),
            Loss::TransmitterRecord(kind) => write!(f, "variable transmitter parameters of type {kind}"),
            Loss::HighFidelityInDis6 => f.write_str("High Fidelity HAVE QUICK records, in DIS 6"),
            Loss::SignalFields => f.write_str("fields of signals their class does not have"),
            Loss::SampleCount => f.write_str("sample counts above 65535, cut"),
            Loss::SharedStream => {
                f.write_str("audio of a shared stream tag while none of its radios transmits")
            }
        }
    }
}

/// The records of a type the RPR FOM 3.0 does not define.
pub fn unlisted_records(records: &[VariableParameter]) -> impl Iterator<Item = Loss> {
    let types = records.iter().map(|record| record.record_type);
    types.filter(|kind| *kind > LAST_VARIABLE_PARAMETER).map(Loss::VariableParameter)
}

/// The parameters of a type DIS 7 does not define.
pub fn unlisted_parameters(parameters: &[Parameter]) -> impl Iterator<Item = Loss> {
    parameters.iter().filter_map(|parameter| match parameter {
        Parameter::Other(kind) => Some(Loss::VariableParameter(*kind)),
        _ => None,
    })
}

/// What the status of a Fire PDU says that no interaction carries.
pub fn of_fire(status: u8) -> Option<Loss> {
    ((status >> LVC_SHIFT) & LVC_MASK != 0).then_some(Loss::EventLvc)
}

/// What a Detonation PDU says that no interaction carries.
pub fn of_detonation(pdu: &Detonation, status: u8) -> Vec<Loss> {
    let indicator = detonation_indicator(status);
    let undefined = (indicator == 3).then_some(Loss::DetonationType(indicator));
    let exploding = (indicator == 2 && !pdu.munition.is_none()).then_some(Loss::ExplodingEntity);
    let losses = of_fire(status).into_iter().chain(undefined).chain(exploding);
    losses.chain(unlisted_records(&pdu.variable_parameters)).collect()
}

/// What an Entity State says that an object of `class` does not carry.
pub fn of_entity_state(pdu: &EntityState, status: u8, class: ObjectClass, legacy: &Legacy) -> Vec<Loss> {
    let sender = pdu.entity_id.address;
    let algorithm = legacy.profile(sender).dead_reckoning.unwrap_or(pdu.dead_reckoning.algorithm);
    let kind = pdu.dead_reckoning.other[0];
    let algorithm =
        (algorithm != legacy.dead_reckoning(sender, algorithm)).then_some(Loss::Algorithm(algorithm));
    let other = (kind > LAST_OTHER_PARAMETERS).then_some(Loss::OtherParameters(kind));
    let losses = algorithm.into_iter().chain(other);
    if class.is_a(ObjectClass::PhysicalEntity) {
        return losses.chain(unlisted_records(&pdu.variable_parameters)).collect();
    }
    let domain = pdu.entity_type.domain;
    let mut kept = appearance::join(class, domain, &split_appearance(pdu, class, legacy));
    kept.appearance |= pdu.appearance & (FROZEN | DEACTIVATED);
    let said = pdu.force_id != 0
        || (status >> LVC_SHIFT) & LVC_MASK != 0
        || pdu.marking.octets != Marking::default().octets
        || ![pdu.entity_type, EntityType::default()].contains(&pdu.alternative_type)
        || !pdu.variable_parameters.is_empty()
        || (kept.appearance, kept.capabilities) != (pdu.appearance, pdu.capabilities);
    losses.chain(said.then_some(Loss::EnvironmentalEntity)).collect()
}
