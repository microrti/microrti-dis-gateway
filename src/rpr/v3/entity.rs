//! The attributes of entities in the RPR FOM 3.0 as one typed view, as
//! [`EntityAttributes`](super::super::EntityAttributes) for the RPR FOM 2.0.

use std::collections::BTreeMap;

use microrti_encoding::HLAoctet;

use super::super::datatypes::{EntityIdentifier, EntityTypeStruct, MarkingStruct};
use super::super::entity::{AttributeIssue, AttributeValues, put, take};
use super::super::names::{AttributeName, ObjectClass, attr as common};
use super::appearance;
use super::datatypes::SpatialVariant;
use super::names::attr;
use super::parameters::{Layout, VariableParameter, VariableParameters};

/// The attributes of an entity, each present or not.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EntityAttributes {
    /// `EntityType`.
    pub entity_type: Option<EntityTypeStruct>,
    /// `EntityIdentifier`.
    pub entity_identifier: Option<EntityIdentifier>,
    /// `Spatial`.
    pub spatial: Option<SpatialVariant>,
    /// `AlternateEntityType`.
    pub alternate_entity_type: Option<EntityTypeStruct>,
    /// `ForceIdentifier` (`ForceIDEnum8`).
    pub force_identifier: Option<u8>,
    /// `Marking`.
    pub marking: Option<MarkingStruct>,
    /// `LVCIndicator` (`LVCIndicatorEnum8`): live, virtual or constructive.
    pub lvc_indicator: Option<u8>,
    /// `VariableParametersArray`: articulated and attached parts, separation, entity types, associations.
    pub variable_parameters: Option<Vec<VariableParameter>>,
    /// The attributes of [`appearance`], one octet each.
    pub appearance: BTreeMap<AttributeName, u8>,
}

impl EntityAttributes {
    /// The octets of the attributes that are present and that objects of `class` have, `VariableParametersArray` in
    /// this `layout`.
    pub fn encode(&self, class: ObjectClass, layout: Layout) -> AttributeValues {
        let mut values = AttributeValues::new();
        put(&mut values, class, common::ENTITY_TYPE, self.entity_type.as_ref());
        put(&mut values, class, common::ENTITY_IDENTIFIER, self.entity_identifier.as_ref());
        put(&mut values, class, common::SPATIAL, self.spatial.as_ref());
        put(&mut values, class, common::ALTERNATE_ENTITY_TYPE, self.alternate_entity_type.as_ref());
        put(&mut values, class, common::FORCE_IDENTIFIER, self.force_identifier.map(HLAoctet).as_ref());
        put(&mut values, class, common::MARKING, self.marking.as_ref());
        put(&mut values, class, attr::LVC_INDICATOR, self.lvc_indicator.map(HLAoctet).as_ref());
        let parameters =
            self.variable_parameters.clone().map(|records| VariableParameters { layout, records });
        put(&mut values, class, attr::VARIABLE_PARAMETERS, parameters.as_ref());
        for (attribute, value) in &self.appearance {
            put(&mut values, class, *attribute, Some(&HLAoctet(*value)));
        }
        values
    }

    /// The attributes `values` holds, and the values that could not be read.
    pub fn decode(values: &AttributeValues) -> (EntityAttributes, Vec<AttributeIssue>) {
        let mut issues = Vec::new();
        let issues = &mut issues;
        let octet = |attribute, issues: &mut Vec<AttributeIssue>| {
            take::<HLAoctet>(values, attribute, issues).map(|value| value.0)
        };
        let appearance = values
            .keys()
            .filter(|attribute| appearance::has(attribute))
            .filter_map(|attribute| Some((*attribute, octet(*attribute, issues)?)))
            .collect();
        let attributes = EntityAttributes {
            entity_type: take(values, common::ENTITY_TYPE, issues),
            entity_identifier: take(values, common::ENTITY_IDENTIFIER, issues),
            spatial: take(values, common::SPATIAL, issues),
            alternate_entity_type: take(values, common::ALTERNATE_ENTITY_TYPE, issues),
            force_identifier: octet(common::FORCE_IDENTIFIER, issues),
            marking: take(values, common::MARKING, issues),
            lvc_indicator: octet(attr::LVC_INDICATOR, issues),
            variable_parameters: take::<VariableParameters>(values, attr::VARIABLE_PARAMETERS, issues)
                .map(|parameters| parameters.records),
            appearance,
        };
        (attributes, std::mem::take(issues))
    }
}

/// The object class of an entity type, `None` when the RPR FOM 3.0 has none for it.
///
/// Only the classes at the end of the hierarchy may be registered (SISO-STD-001-2025, 6.4). A platform of an
/// unknown domain is a `MultiDomainPlatform`, an entity of kind 4 an `EnvironmentalEntity`; kind 0 ("other") and
/// the kinds DIS does not define have no class.
pub fn class_of(entity_type: &EntityTypeStruct) -> Option<ObjectClass> {
    Some(match (entity_type.kind, entity_type.domain) {
        (1, 1) => ObjectClass::GroundVehicle,
        (1, 2) => ObjectClass::Aircraft,
        (1, 3) => ObjectClass::SurfaceVessel,
        (1, 4) => ObjectClass::SubmersibleVessel,
        (1, 5) => ObjectClass::Spacecraft,
        (1, _) => ObjectClass::MultiDomainPlatform,
        (2, _) => ObjectClass::Munition,
        (3, _) if entity_type.category >= 200 => ObjectClass::NonHuman,
        (3, _) => ObjectClass::Human,
        (4, _) => ObjectClass::EnvironmentalEntity,
        (5, _) => ObjectClass::CulturalFeature,
        (6, _) => ObjectClass::Supplies,
        (7, _) => ObjectClass::Radio,
        (8, _) => ObjectClass::Expendables,
        (9, _) => ObjectClass::Sensor,
        _ => return None,
    })
}
