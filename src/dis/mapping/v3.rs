//! The entities of DIS to the RPR FOM 3.0 and back, as [the parent module](super) for the RPR FOM 2.0.
//!
//! What the RPR FOM 3.0 cannot carry is lost on the way: the appearance bits no attribute has, the capabilities
//! above bit 9, the PDU status but for its LVC indicator, what a dead reckoning algorithm does not use, the
//! variable parameter records of a type DIS 7 does not define.
//!
//! An entity names others (the parent it separated from, one it is associated with) by an identifier in DIS and by an
//! object instance name in the federation: the functions below take what turns one into the other. An empty name, and
//! one that no object has, are no identifier.

use std::collections::BTreeMap;

use crate::rpr::datatypes::{EntityTypeStruct, MarkingStruct};
use crate::rpr::v3::appearance::{self, States};
use crate::rpr::v3::datatypes::{OtherParameters, ScaledQuaternion, SpatialVariant};
use crate::rpr::v3::entity::EntityAttributes;
use crate::rpr::v3::parameters::VariableParameter as Parameter;
use crate::rpr::{AttributeName, ObjectClass};

use super::super::appearance::{DEACTIVATED, FROZEN};
use super::super::legacy::{AppearanceLayout, Legacy};
use super::super::pdu::{DeadReckoningParameters, EntityState, Marking};
use super::super::wire::{
    EntityId, EntityType, Orientation, Reader, VariableParameter, Vec3f32, WireError, Writer,
};

pub mod loss;
pub mod radio;
pub mod warfare;

pub use loss::Loss;

/// The bits of the PDU status of an Entity State that hold the LVC indicator.
const LVC_SHIFT: u8 = 1;
const LVC_MASK: u8 = 0b11;

/// Length of the other parameters of dead reckoning.
const OTHER_PARAMETERS_LEN: usize = 15;

/// The last type of other parameters of dead reckoning, and of variable parameter records, that DIS 7 and the RPR FOM
/// 3.0 define.
const LAST_OTHER_PARAMETERS: u8 = 2;
const LAST_VARIABLE_PARAMETER: u8 = 4;

/// The other parameters of dead reckoning: their type, then what this type has. A type DIS does not define is
/// nothing.
fn other_parameters(octets: &[u8; OTHER_PARAMETERS_LEN]) -> OtherParameters {
    let mut reader = Reader::new(octets);
    let mut read = || {
        let kind = reader.u8()?;
        let scaled_0 = reader.u16()?;
        let vector = Vec3f32::read(&mut reader)?;
        Ok::<_, WireError>((kind, scaled_0, vector))
    };
    match read() {
        Ok((1, _, angles)) => OtherParameters::LocalEulerAngles(angles.into()),
        Ok((2, scaled_0, Vec3f32 { x, y, z })) => {
            OtherParameters::WorldQuaternion(ScaledQuaternion { scaled_0, x, y, z })
        }
        _ => OtherParameters::None,
    }
}

fn other_parameters_to_dis(other: &OtherParameters) -> [u8; OTHER_PARAMETERS_LEN] {
    let (kind, scaled_0, vector) = match other {
        OtherParameters::LocalEulerAngles(angles) => (1, 0, (*angles).into()),
        OtherParameters::WorldQuaternion(q) => (2, q.scaled_0, Vec3f32::new(q.x, q.y, q.z)),
        OtherParameters::None | OtherParameters::Other(_) => (0, 0, Vec3f32::default()),
    };
    let mut writer = Writer::with_capacity(OTHER_PARAMETERS_LEN);
    writer.u8(kind);
    writer.u16(scaled_0);
    vector.write(&mut writer);
    let mut octets = [0; OTHER_PARAMETERS_LEN];
    let written = writer.into_bytes();
    let length = written.len().min(OTHER_PARAMETERS_LEN);
    octets[..length].copy_from_slice(&written[..length]);
    octets
}

/// The type class of an articulated part is a multiple of 32, its type metric what is below.
const METRIC: u32 = 0x1F;

/// A variable parameter record; none if DIS 7 does not define its type.
pub fn variable_parameter(
    record: &VariableParameter,
    name_of: &dyn Fn(EntityId) -> String,
) -> Option<Parameter> {
    let mut reader = Reader::new(&record.data);
    let reader = &mut reader;
    // The record always has its 15 octets, more than any type reads.
    let mut read = || -> Result<Option<Parameter>, WireError> {
        Ok(Some(match record.record_type {
            0 => {
                let (change, attached_to, parameter) = (reader.u8()?, reader.u16()?, reader.u32()?);
                Parameter::ArticulatedPart {
                    change,
                    attached_to,
                    class: parameter & !METRIC,
                    metric: (parameter & METRIC) as u8,
                    value: reader.f32()?,
                }
            }
            1 => Parameter::AttachedPart {
                detached: reader.u8()?,
                attached_to: reader.u16()?,
                station: reader.u32()?,
                part_type: EntityType::read(reader)?.into(),
            },
            2 => {
                let (reason, pre_entity) = (reader.u8()?, reader.u8()?);
                reader.skip(1)?;
                let parent = name_of(EntityId::read(reader)?);
                reader.skip(2)?;
                Parameter::Separation {
                    reason,
                    pre_entity,
                    parent,
                    station: reader.u16()?,
                    station_number: reader.u16()?,
                }
            }
            3 => {
                Parameter::EntityType { change: reader.u8()?, entity_type: EntityType::read(reader)?.into() }
            }
            4 => Parameter::Association {
                change: reader.u8()?,
                status: reader.u8()?,
                association: reader.u8()?,
                object: name_of(EntityId::read(reader)?),
                own_station: reader.u16()?,
                connection: reader.u8()?,
                group_member: reader.u8()?,
                group: reader.u16()?,
            },
            _ => return Ok(None),
        }))
    };
    read().ok().flatten()
}

/// The record of a variable parameter; none if the RPR FOM 3.0 does not define its type.
pub fn variable_parameter_to_dis(
    parameter: &Parameter,
    id_of: &dyn Fn(&str) -> Option<EntityId>,
) -> Option<VariableParameter> {
    let mut writer = Writer::with_capacity(VariableParameter::LEN);
    let entity_type = |value: &EntityTypeStruct, writer: &mut Writer| EntityType::from(*value).write(writer);
    match parameter {
        Parameter::ArticulatedPart { change, attached_to, class, metric, value } => {
            writer.u8(*change);
            writer.u16(*attached_to);
            writer.u32(class.wrapping_add(u32::from(*metric)));
            writer.f32(*value);
        }
        Parameter::AttachedPart { detached, attached_to, station, part_type } => {
            writer.u8(*detached);
            writer.u16(*attached_to);
            writer.u32(*station);
            entity_type(part_type, &mut writer);
        }
        Parameter::Separation { reason, pre_entity, parent, station, station_number } => {
            writer.u8(*reason);
            writer.u8(*pre_entity);
            writer.zeros(1);
            id_of(parent).unwrap_or(EntityId::NONE).write(&mut writer);
            writer.zeros(2);
            writer.u16(*station);
            writer.u16(*station_number);
        }
        Parameter::EntityType { change, entity_type: value } => {
            writer.u8(*change);
            entity_type(value, &mut writer);
        }
        Parameter::Association {
            change,
            status,
            association,
            object,
            own_station,
            connection,
            group_member,
            group,
        } => {
            writer.u8(*change);
            writer.u8(*status);
            writer.u8(*association);
            id_of(object).unwrap_or(EntityId::NONE).write(&mut writer);
            writer.u16(*own_station);
            writer.u8(*connection);
            writer.u8(*group_member);
            writer.u16(*group);
        }
        Parameter::Other(_) => return None,
    }
    let mut data = [0; VariableParameter::LEN - 1];
    data.iter_mut().zip(writer.into_bytes()).for_each(|(to, octet)| *to = octet);
    Some(VariableParameter { record_type: parameter.record_type(), data })
}

/// The class whose attributes have the bits of a layout.
fn class_of_layout(layout: AppearanceLayout) -> ObjectClass {
    match layout {
        AppearanceLayout::LandPlatform => ObjectClass::GroundVehicle,
        AppearanceLayout::AirPlatform => ObjectClass::Aircraft,
        AppearanceLayout::SurfacePlatform => ObjectClass::SurfaceVessel,
        AppearanceLayout::SubsurfacePlatform => ObjectClass::SubmersibleVessel,
        AppearanceLayout::SpacePlatform => ObjectClass::Spacecraft,
        AppearanceLayout::Munition => ObjectClass::Munition,
        AppearanceLayout::LifeForm => ObjectClass::Human,
        AppearanceLayout::CulturalFeature => ObjectClass::CulturalFeature,
        AppearanceLayout::Supply => ObjectClass::Supplies,
        AppearanceLayout::Expendable => ObjectClass::Expendables,
        AppearanceLayout::SensorEmitter => ObjectClass::Sensor,
        // A class without attributes of the appearance.
        AppearanceLayout::Other => ObjectClass::PhysicalEntity,
    }
}

/// The attributes of an Entity State, for an object of `class`; `status` is the PDU status of its header.
pub fn entity_attributes(
    pdu: &EntityState,
    status: u8,
    class: ObjectClass,
    legacy: &Legacy,
    name_of: &dyn Fn(EntityId) -> String,
) -> EntityAttributes {
    let sender = pdu.entity_id.address;
    let marking = legacy.marking(sender, &pdu.marking);
    let motion = super::spatial(
        legacy.dead_reckoning(sender, pdu.dead_reckoning.algorithm),
        pdu.location,
        pdu.appearance & FROZEN != 0,
        pdu.orientation,
        pdu.velocity,
        Some(&pdu.dead_reckoning),
    );
    EntityAttributes {
        entity_type: Some(pdu.entity_type.into()),
        entity_identifier: Some(pdu.entity_id.into()),
        spatial: Some(SpatialVariant { motion, other: other_parameters(&pdu.dead_reckoning.other) }),
        alternate_entity_type: Some(pdu.alternative_type.into()),
        force_identifier: Some(pdu.force_id),
        marking: Some(MarkingStruct { encoding: marking.character_set, data: marking.octets }),
        lvc_indicator: Some((status >> LVC_SHIFT) & LVC_MASK),
        variable_parameters: Some(
            pdu.variable_parameters.iter().filter_map(|record| variable_parameter(record, name_of)).collect(),
        ),
        appearance: split_appearance(pdu, class, legacy),
    }
}

/// The attributes of the appearance and of the capabilities, laid out as the sender does.
fn split_appearance(pdu: &EntityState, class: ObjectClass, legacy: &Legacy) -> BTreeMap<AttributeName, u8> {
    let states = States { appearance: pdu.appearance, capabilities: pdu.capabilities };
    let domain = pdu.entity_type.domain;
    match legacy.profile(pdu.entity_id.address).appearance_layout {
        Some(layout) => appearance::split_as(class, domain, class_of_layout(layout), states),
        None => appearance::split(class, domain, states),
    }
}

/// The Entity State of the attributes of an object of `class`, and its PDU status; `None` without an identifier,
/// a type and a location. With `deactivated` the appearance says the entity leaves.
pub fn entity_state(
    attributes: &EntityAttributes,
    class: ObjectClass,
    deactivated: bool,
    id_of: &dyn Fn(&str) -> Option<EntityId>,
) -> Option<(EntityState, u8)> {
    let entity_id: EntityId = attributes.entity_identifier?.into();
    let entity_type: EntityType = attributes.entity_type?.into();
    let SpatialVariant { motion, other } = attributes.spatial.filter(|s| s.motion.has_location())?;
    let States { mut appearance, capabilities } =
        appearance::join(class, entity_type.domain, &attributes.appearance);
    if motion.is_frozen {
        appearance |= FROZEN;
    }
    if deactivated {
        appearance |= DEACTIVATED;
    }
    let marking = attributes.marking.unwrap_or_default();
    let state = EntityState {
        entity_id,
        force_id: attributes.force_identifier.unwrap_or(0),
        entity_type,
        alternative_type: attributes.alternate_entity_type.map_or(entity_type, Into::into),
        velocity: motion.velocity.into(),
        location: motion.world_location.into(),
        orientation: Orientation::from(motion.orientation),
        appearance,
        dead_reckoning: DeadReckoningParameters {
            algorithm: motion.algorithm,
            other: other_parameters_to_dis(&other),
            acceleration: motion.acceleration.into(),
            angular_velocity: motion.angular_velocity.into(),
        },
        marking: Marking { character_set: marking.encoding, octets: marking.data },
        capabilities,
        variable_parameters: attributes
            .variable_parameters
            .iter()
            .flatten()
            .filter_map(|parameter| variable_parameter_to_dis(parameter, id_of))
            .collect(),
    };
    let lvc = attributes.lvc_indicator.filter(|value| *value <= LVC_MASK).unwrap_or(0);
    Some((state, lvc << LVC_SHIFT))
}
