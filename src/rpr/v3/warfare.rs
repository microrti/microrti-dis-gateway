//! The interactions of the classes `Fire` and `Detonation` of the RPR FOM 3.0 (SISO-STD-001-2025, 7.13.2): a
//! weapon or an expendable fired, a munition detonated, an expendable burst, an explosion.
//!
//! Each class has the parameters of its parent, which [`Fire`] and [`Detonation`] hold, and its own, in
//! [`Fired`] and [`Detonated`]. Entities are named by their object instance; the empty name stands for none.

use microrti_encoding::{HLAfloat32BE, HLAoctet, HLAunsignedInteger16BE, HLAunsignedInteger32BE};

use super::super::datatypes::{EntityTypeStruct, Vector32, WorldLocation};
use super::super::names::InteractionClass;
use super::super::warfare::{ParameterIssue, ParameterReader, ParameterValues, put};
use super::datatypes::EventIdentifier;
use super::parameters::{Layout, VariableParameter, VariableParameters};

/// `WeaponFire` or `ExpendableFire`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fire {
    /// `EventIdentifier`: shared with the detonation that follows.
    pub event_identifier: EventIdentifier,
    /// `FiringObjectIdentifier`.
    pub firing_object: String,
    /// `TargetObjectIdentifier`.
    pub target_object: String,
    /// `FireMissionIndex`.
    pub fire_mission_index: u32,
    /// `FiringLocation`.
    pub firing_location: WorldLocation,
    /// `InitialVelocityVector`.
    pub initial_velocity: Vector32,
    /// `FireControlSolutionRange`, metres.
    pub fire_control_solution_range: f32,
    /// What was fired, which gives the class.
    pub fired: Fired,
}

/// The parameters of a subclass of `Fire`.
#[derive(Clone, Debug, PartialEq)]
pub enum Fired {
    /// `WeaponFire`.
    Weapon {
        /// `MunitionObjectIdentifier`.
        munition_object: String,
        /// `MunitionType`.
        munition_type: EntityTypeStruct,
        /// `WarheadType`.
        warhead_type: u16,
        /// `FuseType`.
        fuse_type: u16,
        /// `QuantityFired`.
        quantity_fired: u16,
        /// `RateOfFire`, rounds per minute.
        rate_of_fire: u16,
    },
    /// `ExpendableFire`.
    Expendable {
        /// `ExpendableObjectIdentifier`.
        expendable_object: String,
        /// `ExpendableType`.
        expendable_type: EntityTypeStruct,
    },
}

impl Default for Fired {
    fn default() -> Self {
        Fired::Weapon {
            munition_object: String::new(),
            munition_type: EntityTypeStruct::default(),
            warhead_type: 0,
            fuse_type: 0,
            // The default of the RPR FOM for this parameter (SISO-STD-001-2025, 7.13.2.2).
            quantity_fired: 1,
            rate_of_fire: 0,
        }
    }
}

/// `MunitionDetonation`, `ExpendableBurst` or `Explosion`.
#[derive(Clone, Debug, PartialEq)]
pub struct Detonation {
    /// `EventIdentifier`.
    pub event_identifier: EventIdentifier,
    /// `FinalVelocityVector`.
    pub final_velocity: Vector32,
    /// `DetonationLocation`.
    pub detonation_location: WorldLocation,
    /// `RelativeDetonationLocation`: relative to the target, in its body axes.
    pub relative_detonation_location: Vector32,
    /// `DetonationResultCode` (`DetonationResultEnum8`).
    pub detonation_result_code: u8,
    /// `VariableParametersArray`.
    pub variable_parameters: Vec<VariableParameter>,
    /// What detonated, which gives the class.
    pub detonated: Detonated,
}

/// The parameters of a subclass of `Detonation`.
#[derive(Clone, Debug, PartialEq)]
pub enum Detonated {
    /// `MunitionDetonation`.
    Munition {
        /// `FiringObjectIdentifier`.
        firing_object: String,
        /// `TargetObjectIdentifier`.
        target_object: String,
        /// `MunitionObjectIdentifier`.
        munition_object: String,
        /// `MunitionType`.
        munition_type: EntityTypeStruct,
        /// `WarheadType`.
        warhead_type: u16,
        /// `FuseType`.
        fuse_type: u16,
        /// `QuantityFired`.
        quantity_fired: u16,
        /// `RateOfFire`.
        rate_of_fire: u16,
    },
    /// `ExpendableBurst`.
    Expendable {
        /// `LaunchingObjectIdentifier`.
        launching_object: String,
        /// `ThreatObjectIdentifier`.
        threat_object: String,
        /// `ExpendableObjectIdentifier`.
        expendable_object: String,
        /// `ExpendableType`.
        expendable_type: EntityTypeStruct,
    },
    /// `Explosion`.
    Explosion {
        /// `SourceObjectIdentifier`: what caused it.
        source_object: String,
        /// `ExplodedObjectIdentifier`: what exploded.
        exploded_object: String,
        /// `ExplodingObjectType`.
        exploding_type: EntityTypeStruct,
        /// `ExplosiveMaterial`.
        explosive_material: u16,
        /// `ExplosiveForce`, kilograms of TNT.
        explosive_force: f32,
    },
}

impl Fire {
    /// The class and the parameter values.
    pub fn encode(&self) -> (InteractionClass, ParameterValues) {
        let mut values = ParameterValues::new();
        let v = &mut values;
        put(v, "EventIdentifier", &self.event_identifier);
        put(v, "FiringObjectIdentifier", &self.firing_object);
        put(v, "TargetObjectIdentifier", &self.target_object);
        put(v, "FireMissionIndex", &HLAunsignedInteger32BE(self.fire_mission_index));
        put(v, "FiringLocation", &self.firing_location);
        put(v, "InitialVelocityVector", &self.initial_velocity);
        put(v, "FireControlSolutionRange", &HLAfloat32BE(self.fire_control_solution_range));
        let class = match &self.fired {
            Fired::Weapon {
                munition_object,
                munition_type,
                warhead_type,
                fuse_type,
                quantity_fired,
                rate_of_fire,
            } => {
                put(v, "MunitionObjectIdentifier", munition_object);
                put(v, "MunitionType", munition_type);
                put(v, "WarheadType", &HLAunsignedInteger16BE(*warhead_type));
                put(v, "FuseType", &HLAunsignedInteger16BE(*fuse_type));
                put(v, "QuantityFired", &HLAunsignedInteger16BE(*quantity_fired));
                put(v, "RateOfFire", &HLAunsignedInteger16BE(*rate_of_fire));
                InteractionClass::WeaponFire
            }
            Fired::Expendable { expendable_object, expendable_type } => {
                put(v, "ExpendableObjectIdentifier", expendable_object);
                put(v, "ExpendableType", expendable_type);
                InteractionClass::ExpendableFire
            }
        };
        (class, values)
    }

    /// The interaction of `class`, absent parameters taking their default value, and the values that could not be
    /// read; `None` if the class is not one of `Fire`.
    pub fn decode(class: InteractionClass, values: &ParameterValues) -> Option<(Fire, Vec<ParameterIssue>)> {
        let mut r = ParameterReader::new(values);
        let fired = match class {
            InteractionClass::WeaponFire => Fired::Weapon {
                munition_object: r.or_default("MunitionObjectIdentifier"),
                munition_type: r.or_default("MunitionType"),
                warhead_type: r.u16("WarheadType"),
                fuse_type: r.u16("FuseType"),
                quantity_fired: quantity(&mut r),
                rate_of_fire: r.u16("RateOfFire"),
            },
            InteractionClass::ExpendableFire => Fired::Expendable {
                expendable_object: r.or_default("ExpendableObjectIdentifier"),
                expendable_type: r.or_default("ExpendableType"),
            },
            _ => return None,
        };
        let fire = Fire {
            event_identifier: r.or_default("EventIdentifier"),
            firing_object: r.or_default("FiringObjectIdentifier"),
            target_object: r.or_default("TargetObjectIdentifier"),
            fire_mission_index: r.u32("FireMissionIndex"),
            firing_location: r.or_default("FiringLocation"),
            initial_velocity: r.or_default("InitialVelocityVector"),
            fire_control_solution_range: float(&mut r, "FireControlSolutionRange"),
            fired,
        };
        Some((fire, r.issues))
    }
}

impl Detonation {
    /// The class and the parameter values, `VariableParametersArray` in this `layout`.
    pub fn encode(&self, layout: Layout) -> (InteractionClass, ParameterValues) {
        let mut values = ParameterValues::new();
        let v = &mut values;
        put(v, "EventIdentifier", &self.event_identifier);
        put(v, "FinalVelocityVector", &self.final_velocity);
        put(v, "DetonationLocation", &self.detonation_location);
        put(v, "RelativeDetonationLocation", &self.relative_detonation_location);
        put(v, "DetonationResultCode", &HLAoctet(self.detonation_result_code));
        let records = self.variable_parameters.clone();
        put(v, "VariableParametersArray", &VariableParameters { layout, records });
        let class = match &self.detonated {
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
                put(v, "FiringObjectIdentifier", firing_object);
                put(v, "TargetObjectIdentifier", target_object);
                put(v, "MunitionObjectIdentifier", munition_object);
                put(v, "MunitionType", munition_type);
                put(v, "WarheadType", &HLAunsignedInteger16BE(*warhead_type));
                put(v, "FuseType", &HLAunsignedInteger16BE(*fuse_type));
                put(v, "QuantityFired", &HLAunsignedInteger16BE(*quantity_fired));
                put(v, "RateOfFire", &HLAunsignedInteger16BE(*rate_of_fire));
                InteractionClass::MunitionDetonation
            }
            Detonated::Expendable { launching_object, threat_object, expendable_object, expendable_type } => {
                put(v, "LaunchingObjectIdentifier", launching_object);
                put(v, "ThreatObjectIdentifier", threat_object);
                put(v, "ExpendableObjectIdentifier", expendable_object);
                put(v, "ExpendableType", expendable_type);
                InteractionClass::ExpendableBurst
            }
            Detonated::Explosion {
                source_object,
                exploded_object,
                exploding_type,
                explosive_material,
                explosive_force,
            } => {
                put(v, "SourceObjectIdentifier", source_object);
                put(v, "ExplodedObjectIdentifier", exploded_object);
                put(v, "ExplodingObjectType", exploding_type);
                put(v, "ExplosiveMaterial", &HLAunsignedInteger16BE(*explosive_material));
                put(v, "ExplosiveForce", &HLAfloat32BE(*explosive_force));
                InteractionClass::Explosion
            }
        };
        (class, values)
    }

    /// The interaction of `class`, absent parameters taking their default value, and the values that could not be
    /// read; `None` if the class is not one of `Detonation`. `VariableParametersArray` is read in any layout.
    pub fn decode(
        class: InteractionClass,
        values: &ParameterValues,
    ) -> Option<(Detonation, Vec<ParameterIssue>)> {
        let mut r = ParameterReader::new(values);
        let detonated = match class {
            InteractionClass::MunitionDetonation => Detonated::Munition {
                firing_object: r.or_default("FiringObjectIdentifier"),
                target_object: r.or_default("TargetObjectIdentifier"),
                munition_object: r.or_default("MunitionObjectIdentifier"),
                munition_type: r.or_default("MunitionType"),
                warhead_type: r.u16("WarheadType"),
                fuse_type: r.u16("FuseType"),
                quantity_fired: quantity(&mut r),
                rate_of_fire: r.u16("RateOfFire"),
            },
            InteractionClass::ExpendableBurst => Detonated::Expendable {
                launching_object: r.or_default("LaunchingObjectIdentifier"),
                threat_object: r.or_default("ThreatObjectIdentifier"),
                expendable_object: r.or_default("ExpendableObjectIdentifier"),
                expendable_type: r.or_default("ExpendableType"),
            },
            InteractionClass::Explosion => Detonated::Explosion {
                source_object: r.or_default("SourceObjectIdentifier"),
                exploded_object: r.or_default("ExplodedObjectIdentifier"),
                exploding_type: r.or_default("ExplodingObjectType"),
                explosive_material: r.u16("ExplosiveMaterial"),
                explosive_force: float(&mut r, "ExplosiveForce"),
            },
            _ => return None,
        };
        let detonation = Detonation {
            event_identifier: r.or_default("EventIdentifier"),
            final_velocity: r.or_default("FinalVelocityVector"),
            detonation_location: r.or_default("DetonationLocation"),
            relative_detonation_location: r.or_default("RelativeDetonationLocation"),
            detonation_result_code: r.get::<HLAoctet>("DetonationResultCode").map_or(0, |v| v.0),
            variable_parameters: r
                .get::<VariableParameters>("VariableParametersArray")
                .map(|parameters| parameters.records)
                .unwrap_or_default(),
            detonated,
        };
        Some((detonation, r.issues))
    }
}

/// `QuantityFired`, whose default is one (SISO-STD-001-2025, 7.13.2.2 and 7.13.2.5).
fn quantity(r: &mut ParameterReader<'_>) -> u16 {
    r.get::<HLAunsignedInteger16BE>("QuantityFired").map_or(1, |v| v.0)
}

fn float(r: &mut ParameterReader<'_>, parameter: &'static str) -> f32 {
    r.get::<HLAfloat32BE>(parameter).map_or(0.0, |v| v.0)
}
