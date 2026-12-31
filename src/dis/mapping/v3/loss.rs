//! What is dropped or changed on the way, for want of a place on the other side, and may surprise: the core counts
//! it and logs it once.

use std::fmt;

use crate::rpr::ObjectClass;
use crate::rpr::v3::appearance;
use crate::rpr::v3::parameters::VariableParameter as Parameter;

use super::super::super::appearance::{DEACTIVATED, FROZEN};
use super::super::super::legacy::Legacy;
use super::super::super::pdu::{EntityState, Marking};
use super::super::super::wire::{EntityType, VariableParameter};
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
