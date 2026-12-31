//! The Fire and Detonation PDUs to the interactions of the RPR FOM 3.0 and back.
//!
//! The PDU status of DIS 7 tells what was fired or detonated, and so the class: in bit 4 for a fire, in bits 4 and
//! 5 for a detonation. The descriptor of the PDU then is that of a munition, of an expendable (a type alone) or of
//! an explosion (a type, an explosive material and a force): [`MunitionDescriptor`] holds the octets of each.
//!
//! An event of DIS is a simulation and a number; of the RPR FOM, a number and the object that issued it. The object
//! is the firing entity when the simulation of the event is its own; else it is named `dis.<site>.<application>.0`,
//! the name of no entity, which keeps the simulation (the standard says nothing of this case).
//!
//! What the RPR FOM 3.0 cannot carry is lost on the way: the PDU status but for its type indicator, and the second
//! of the two entities of a non-munition explosion.

use crate::rpr::v3::datatypes::EventIdentifier;
use crate::rpr::v3::warfare::{Detonated, Detonation, Fire, Fired};

use super::super::super::pdu;
use super::super::super::wire::{EntityId, MunitionDescriptor, SimulationAddress};
use super::{variable_parameter, variable_parameter_to_dis};

/// Where the type indicator is in the PDU status.
const INDICATOR_SHIFT: u8 = 4;
const FIRE_INDICATOR: u8 = 0b01;
const DETONATION_INDICATOR: u8 = 0b11;
/// The values of the indicator of a detonation; that of a fire has the first two.
const EXPENDABLE: u8 = 1;
const EXPLOSION: u8 = 2;

/// The indicator of a Detonation PDU: 0 a munition, 1 an expendable, 2 another explosion, 3 not defined.
pub fn detonation_indicator(status: u8) -> u8 {
    (status >> INDICATOR_SHIFT) & DETONATION_INDICATOR
}

fn event_identifier(
    event: EntityId,
    firing: EntityId,
    name_of: &dyn Fn(EntityId) -> String,
) -> EventIdentifier {
    let SimulationAddress { site, application } = event.address;
    let issuing_object =
        if event.address == firing.address { name_of(firing) } else { format!("dis.{site}.{application}.0") };
    EventIdentifier { count: event.number, issuing_object }
}

/// The DIS event: that of the simulation of the object that issued it, else of the firing entity.
fn event_to_dis(
    event: &EventIdentifier,
    firing: EntityId,
    issuer: &dyn Fn(&str) -> Option<EntityId>,
) -> EntityId {
    let address = issuer(&event.issuing_object).map_or(firing.address, |id| id.address);
    EntityId { address, number: event.count }
}

/// The interaction of a Fire PDU; `status` is that of its header, `name_of` names the entities.
pub fn fire(pdu: &pdu::Fire, status: u8, name_of: &dyn Fn(EntityId) -> String) -> Fire {
    let descriptor = &pdu.descriptor;
    let fired = if (status >> INDICATOR_SHIFT) & FIRE_INDICATOR == EXPENDABLE {
        Fired::Expendable {
            expendable_object: name_of(pdu.munition),
            expendable_type: descriptor.munition_type.into(),
        }
    } else {
        Fired::Weapon {
            munition_object: name_of(pdu.munition),
            munition_type: descriptor.munition_type.into(),
            warhead_type: descriptor.warhead,
            fuse_type: descriptor.fuse,
            quantity_fired: descriptor.quantity,
            rate_of_fire: descriptor.rate,
        }
    };
    Fire {
        event_identifier: event_identifier(pdu.event, pdu.firing, name_of),
        firing_object: name_of(pdu.firing),
        target_object: name_of(pdu.target),
        fire_mission_index: pdu.fire_mission_index,
        firing_location: pdu.location.into(),
        initial_velocity: pdu.velocity.into(),
        fire_control_solution_range: pdu.range,
        fired,
    }
}

/// The Fire PDU of an interaction, and its PDU status; `id_of` identifies the named entities, `issuer` the object
/// that issued the event.
pub fn fire_to_dis(
    fire: &Fire,
    id_of: &dyn Fn(&str) -> Option<EntityId>,
    issuer: &dyn Fn(&str) -> Option<EntityId>,
) -> (pdu::Fire, u8) {
    let id = |name: &str| id_of(name).unwrap_or(EntityId::NONE);
    let firing = id(&fire.firing_object);
    let (status, munition, descriptor) = match &fire.fired {
        Fired::Weapon {
            munition_object,
            munition_type,
            warhead_type,
            fuse_type,
            quantity_fired,
            rate_of_fire,
        } => {
            let descriptor = MunitionDescriptor {
                munition_type: (*munition_type).into(),
                warhead: *warhead_type,
                fuse: *fuse_type,
                quantity: *quantity_fired,
                rate: *rate_of_fire,
            };
            (0, id(munition_object), descriptor)
        }
        Fired::Expendable { expendable_object, expendable_type } => {
            let descriptor = MunitionDescriptor {
                munition_type: (*expendable_type).into(),
                ..MunitionDescriptor::default()
            };
            (EXPENDABLE << INDICATOR_SHIFT, id(expendable_object), descriptor)
        }
    };
    let pdu = pdu::Fire {
        firing,
        target: id(&fire.target_object),
        munition,
        event: event_to_dis(&fire.event_identifier, firing, issuer),
        fire_mission_index: fire.fire_mission_index,
        location: fire.firing_location.into(),
        descriptor,
        velocity: fire.initial_velocity.into(),
        range: fire.fire_control_solution_range,
    };
    (pdu, status)
}

/// The interaction of a Detonation PDU. An explosion has one entity besides its source: the target of the PDU,
/// else the exploding one.
pub fn detonation(pdu: &pdu::Detonation, status: u8, name_of: &dyn Fn(EntityId) -> String) -> Detonation {
    let descriptor = &pdu.descriptor;
    let kind = descriptor.munition_type.into();
    let detonated = match detonation_indicator(status) {
        EXPENDABLE => Detonated::Expendable {
            launching_object: name_of(pdu.firing),
            threat_object: name_of(pdu.target),
            expendable_object: name_of(pdu.munition),
            expendable_type: kind,
        },
        EXPLOSION => Detonated::Explosion {
            source_object: name_of(pdu.firing),
            exploded_object: name_of(if pdu.target.is_none() { pdu.munition } else { pdu.target }),
            exploding_type: kind,
            explosive_material: descriptor.warhead,
            // The force takes the octets of the quantity and of the rate.
            explosive_force: f32::from_bits(
                u32::from(descriptor.quantity) << 16 | u32::from(descriptor.rate),
            ),
        },
        _ => Detonated::Munition {
            firing_object: name_of(pdu.firing),
            target_object: name_of(pdu.target),
            munition_object: name_of(pdu.munition),
            munition_type: kind,
            warhead_type: descriptor.warhead,
            fuse_type: descriptor.fuse,
            quantity_fired: descriptor.quantity,
            rate_of_fire: descriptor.rate,
        },
    };
    Detonation {
        event_identifier: event_identifier(pdu.event, pdu.firing, name_of),
        final_velocity: pdu.velocity.into(),
        detonation_location: pdu.location.into(),
        relative_detonation_location: pdu.relative_location.into(),
        detonation_result_code: pdu.result,
        variable_parameters: pdu
            .variable_parameters
            .iter()
            .filter_map(|record| variable_parameter(record, name_of))
            .collect(),
        detonated,
    }
}

/// The Detonation PDU of an interaction, and its PDU status, as [`fire_to_dis`].
pub fn detonation_to_dis(
    detonation: &Detonation,
    id_of: &dyn Fn(&str) -> Option<EntityId>,
    issuer: &dyn Fn(&str) -> Option<EntityId>,
) -> (pdu::Detonation, u8) {
    let id = |name: &str| id_of(name).unwrap_or(EntityId::NONE);
    let (indicator, firing, target, munition, descriptor) = match &detonation.detonated {
        Detonated::Munition {
            firing_object,
            target_object,
            munition_object,
            munition_type,
            warhead_type,
            fuse_type,
            quantity_fired,
            rate_of_fire,
        } => {
            let descriptor = MunitionDescriptor {
                munition_type: (*munition_type).into(),
                warhead: *warhead_type,
                fuse: *fuse_type,
                quantity: *quantity_fired,
                rate: *rate_of_fire,
            };
            (0, id(firing_object), id(target_object), id(munition_object), descriptor)
        }
        Detonated::Expendable { launching_object, threat_object, expendable_object, expendable_type } => {
            let descriptor = MunitionDescriptor {
                munition_type: (*expendable_type).into(),
                ..MunitionDescriptor::default()
            };
            (EXPENDABLE, id(launching_object), id(threat_object), id(expendable_object), descriptor)
        }
        Detonated::Explosion {
            source_object,
            exploded_object,
            exploding_type,
            explosive_material,
            explosive_force,
        } => {
            let force = explosive_force.to_bits();
            let descriptor = MunitionDescriptor {
                munition_type: (*exploding_type).into(),
                warhead: *explosive_material,
                fuse: 0,
                quantity: (force >> 16) as u16,
                rate: force as u16,
            };
            (EXPLOSION, id(source_object), id(exploded_object), EntityId::NONE, descriptor)
        }
    };
    let pdu = pdu::Detonation {
        firing,
        target,
        munition,
        event: event_to_dis(&detonation.event_identifier, firing, issuer),
        velocity: detonation.final_velocity.into(),
        location: detonation.detonation_location.into(),
        descriptor,
        relative_location: detonation.relative_detonation_location.into(),
        result: detonation.detonation_result_code,
        variable_parameters: detonation
            .variable_parameters
            .iter()
            .filter_map(|parameter| variable_parameter_to_dis(parameter, id_of))
            .collect(),
    };
    (pdu, indicator << INDICATOR_SHIFT)
}
