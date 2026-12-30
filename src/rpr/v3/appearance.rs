//! The attributes of entities that carry the DIS appearance and capabilities, 239 of them.
//!
//! Where the RPR FOM 2.0 keeps a few of these bits, version 3.0 has an attribute for almost each field, on the
//! class it makes sense for, always one octet with the value of the field. So one table is enough: class, name,
//! bits, default value (SISO-STD-001-2025, tables 6 to 19 and 23). An attribute never given has the default
//! value, which is not always 0 (6.3).
//!
//! The classes `AmphibiousVehicle` and `MultiDomainPlatform` have several attributes for the same bits, whose
//! meaning depends on the domain of the entity type: head lights on land, running lights at sea.
//!
//! The appearance bits 21 (frozen: in `Spatial`) and 23 (deactivated: the object is deleted) are not here.

use std::collections::BTreeMap;

use super::super::names::{AttributeName, ObjectClass, attribute};

/// The two fields of an Entity State this module splits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct States {
    /// The entity appearance.
    pub appearance: u32,
    /// The entity capabilities.
    pub capabilities: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Word {
    Appearance,
    Capabilities,
}

/// An attribute: its bits, the value it has when it is not given, and the domains it is for.
#[derive(Clone, Copy, Debug)]
struct Field {
    name: &'static str,
    word: Word,
    low: u8,
    width: u8,
    default: u8,
    domains: u8,
}

/// Entity type domains, one bit each; every domain, those of no layout included.
const LAND: u8 = 1 << 1;
const AIR: u8 = 1 << 2;
const SURFACE: u8 = 1 << 3;
const SUBSURFACE: u8 = 1 << 4;
const ANY: u8 = u8::MAX;

const fn bits(name: &'static str, low: u8, width: u8) -> Field {
    Field { name, word: Word::Appearance, low, width, default: 0, domains: ANY }
}

const fn bit(name: &'static str, low: u8) -> Field {
    bits(name, low, 1)
}

const fn capability(name: &'static str, low: u8) -> Field {
    Field { word: Word::Capabilities, ..bit(name, low) }
}

impl Field {
    /// The same field with another default value than 0.
    const fn or(self, default: u8) -> Field {
        Field { default, ..self }
    }

    /// The same field for some domains only.
    const fn on(self, domains: u8) -> Field {
        Field { domains, ..self }
    }

    fn is_for(&self, domain: u8) -> bool {
        self.domains == ANY || 1u8.checked_shl(domain.into()).is_some_and(|bit| self.domains & bit != 0)
    }

    fn mask(&self) -> u8 {
        (1 << self.width) - 1
    }

    fn read(&self, states: States) -> u8 {
        let word = match self.word {
            Word::Appearance => states.appearance,
            Word::Capabilities => states.capabilities,
        };
        (word >> self.low) as u8 & self.mask()
    }

    /// Puts a value in its place. An attribute has room for more values than its bits: any value of a bit but 0
    /// is 1, and a value a wider field cannot hold is the default one.
    fn write(&self, value: Option<u8>, states: &mut States) {
        let value = match value {
            None => self.default,
            Some(value) if self.width == 1 => u8::from(value != 0),
            Some(value) if value > self.mask() => self.default,
            Some(value) => value,
        };
        let word = match self.word {
            Word::Appearance => &mut states.appearance,
            Word::Capabilities => &mut states.capabilities,
        };
        *word |= u32::from(value) << self.low;
    }
}

const PLATFORM: &[Field] = &[
    bit("PaintScheme", 0),
    bit("MobilityKilled", 1),
    bits("Damage", 3, 2),
    bit("IsSmokeEmanating", 5),
    bit("IsEngineEmittingSmoke", 6),
    bit("IsFlaming", 15),
    bit("PowerPlantOn", 22),
    capability("AmmunitionSupplyCapability", 0),
    capability("FuelSupplyCapability", 1),
    capability("RecoveryCapability", 2),
    capability("RepairCapability", 3),
];

const AIRCRAFT: &[Field] = &[
    bit("NVGMode", 2),
    bits("TrailingEffects", 7, 2),
    bits("CanopyTroopDoor", 9, 3),
    bit("LandingLightsOn", 12),
    bit("NavigationLightsOn", 13),
    bit("AntiCollisionLightsOn", 14),
    bit("AfterburnerOn", 16),
    bit("LowerAntiCollisionLightOn", 17),
    bit("UpperAntiCollisionLightOn", 18),
    bit("AntiCollisionLightDayNight", 19),
    bit("IsBlinking", 20),
    bit("FormationLightsOn", 24),
    bit("LandingGearExtended", 25),
    bit("CargoDoorsOpened", 26),
    bit("NavigationPositionBrightness", 27).or(1),
    bit("SpotSearchLight_1On", 28),
    bit("InteriorLightsOn", 29),
    bit("ReverseThrustEngaged", 30),
    bit("WeightOnWheels", 31),
    capability("ADSBCapability", 4),
    capability("SlingLoadCarrierCapability", 5),
    capability("SlingLoadableCapability", 6),
    capability("IEDPresenceIndicator", 7),
    capability("TaskOrganizableCapability", 8),
    capability("LAIRCMCapability", 9),
];

const AMPHIBIOUS_VEHICLE: &[Field] = &[
    bit("FirePowerKilled", 2).on(LAND),
    bits("TrailingEffects", 7, 2).on(LAND | SURFACE),
    bits("PrimaryHatch", 9, 3).on(LAND),
    bit("HeadLightsOn", 12).on(LAND),
    bit("RunningLightsOn", 12).on(SURFACE),
    bit("TailLightsOn", 13).on(LAND),
    bit("BrakeLightsOn", 14).on(LAND),
    bit("IsAccommodationLadderLowered", 16).on(SURFACE),
    bit("LauncherOperational", 16).on(LAND),
    bits("CamouflageType", 17, 2).or(3).on(LAND),
    bit("IsFenceRaised", 17).on(SURFACE),
    bit("IsFlagRaised", 18).on(SURFACE),
    bit("ConcealedPosition", 19).on(LAND),
    bit("TentExtended", 24).on(LAND),
    bit("RampExtended", 25).on(LAND),
    bit("BlackoutLightsOn", 26).on(LAND),
    bit("BlackoutBrakeLightsOn", 27).on(LAND),
    bit("TowedArraySonar", 27).on(SURFACE),
    bit("SpotSearchLight_1On", 28).on(LAND | SURFACE),
    bit("InteriorLightsOn", 29).on(LAND | SURFACE),
    bit("OccupantsSurrendered", 30).on(LAND),
    bit("MaskedCloaked", 31).on(LAND),
    capability("SlingLoadableCapability", 6).on(LAND | SURFACE),
    capability("IEDPresenceIndicator", 7).on(LAND | SURFACE),
    capability("TaskOrganizableCapability", 8).on(LAND | SURFACE),
];

const GROUND_VEHICLE: &[Field] = &[
    bit("FirePowerKilled", 2),
    bits("TrailingDustCloud", 7, 2),
    bits("PrimaryHatch", 9, 3),
    bit("HeadLightsOn", 12),
    bit("TailLightsOn", 13),
    bit("BrakeLightsOn", 14),
    bit("LauncherOperational", 16),
    bits("CamouflageType", 17, 2).or(3),
    bit("ConcealedPosition", 19),
    bit("TentExtended", 24),
    bit("RampExtended", 25),
    bit("BlackoutLightsOn", 26),
    bit("BlackoutBrakeLightsOn", 27),
    bit("SpotSearchLight_1On", 28),
    bit("InteriorLightsForwardOn", 29),
    bit("OccupantsSurrendered", 30),
    bit("MaskedCloaked", 31),
    capability("SlingLoadableCapability", 6),
    capability("IEDPresenceIndicator", 7),
    capability("TaskOrganizableCapability", 8),
];

const MULTI_DOMAIN_PLATFORM: &[Field] = &[
    bit("FirePowerKilled", 2).on(LAND),
    bit("NVGMode", 2).on(AIR),
    bits("TrailingEffects", 7, 2).on(LAND | AIR | SURFACE),
    bits("CanopyTroopDoor", 9, 3).on(AIR),
    bits("Hatch", 9, 3).on(LAND | SUBSURFACE),
    bit("HeadLightsOn", 12).on(LAND),
    bit("LandingLightsOn", 12).on(AIR),
    bit("RunningLightsOn", 12).on(SURFACE | SUBSURFACE),
    bit("NavigationLightsOn", 13).on(AIR),
    bit("TailLightsOn", 13).on(LAND),
    bit("AntiCollisionLightsOn", 14).on(AIR),
    bit("BrakeLightsOn", 14).on(LAND),
    bit("AfterburnerOn", 16).on(AIR),
    bit("IsAccommodationLadderLowered", 16).on(SURFACE),
    bit("LauncherOperational", 16).on(LAND),
    bit("Periscope", 16).on(SUBSURFACE),
    bits("CamouflageType", 17, 2).or(3).on(LAND),
    bit("IsFenceRaised", 17).on(SURFACE),
    bit("LowerAntiCollisionLightOn", 17).on(AIR),
    bit("Snorkel", 17).on(SUBSURFACE),
    bit("IsFlagRaised", 18).on(SURFACE),
    bit("RadarMast", 18).on(SUBSURFACE),
    bit("UpperAntiCollisionLightOn", 18).on(AIR),
    bit("AntiCollisionLightDayNight", 19).on(AIR),
    bit("CommsMast", 19).on(SUBSURFACE),
    bit("ConcealedPosition", 19).on(LAND),
    bit("ESMMast", 20).on(SUBSURFACE),
    bit("IsBlinking", 20).on(AIR),
    bit("FormationLightsOn", 24).on(AIR),
    bit("TentExtended", 24).on(LAND),
    bit("LandingGearExtended", 25).on(AIR),
    bit("RampExtended", 25).on(LAND),
    bit("TorpedoTubes", 25).on(SUBSURFACE),
    bit("BlackoutLightsOn", 26).on(LAND),
    bit("CargoDoorsOpened", 26).on(AIR),
    bit("MissileHatches", 26).on(SUBSURFACE),
    bit("BlackoutBrakeLightsOn", 27).on(LAND),
    bit("NavigationPositionBrightness", 27).or(1).on(AIR),
    bit("TowedArraySonar", 27).on(SURFACE | SUBSURFACE),
    bit("SpotSearchLight_1On", 28).on(LAND | AIR | SURFACE),
    bit("InteriorLightsOn", 29).on(LAND | AIR | SURFACE),
    bit("OccupantsSurrendered", 30).on(LAND),
    bit("ReverseThrustEngaged", 30).on(AIR),
    bit("MaskedCloaked", 31).on(LAND),
    bit("WeightOnWheels", 31).on(AIR),
    capability("ADSBCapability", 4).on(AIR),
    capability("SlingLoadCarrierCapability", 5).on(AIR),
    capability("SlingLoadableCapability", 6).on(LAND | AIR | SURFACE | SUBSURFACE),
    capability("IEDPresenceIndicator", 7).on(LAND | AIR | SURFACE | SUBSURFACE),
    capability("TaskOrganizableCapability", 8).on(LAND | AIR | SURFACE | SUBSURFACE),
    capability("LAIRCMCapability", 9).on(AIR),
];

const SUBMERSIBLE_VESSEL: &[Field] = &[
    bits("Hatch", 9, 3),
    bit("RunningLightsOn", 12),
    bit("Periscope", 16),
    bit("Snorkel", 17),
    bit("RadarMast", 18),
    bit("CommsMast", 19),
    bit("ESMMast", 20),
    bit("TorpedoTubes", 25),
    bit("MissileHatches", 26),
    bit("TowedArraySonar", 27),
    capability("SlingLoadableCapability", 6),
    capability("IEDPresenceIndicator", 7),
    capability("TaskOrganizableCapability", 8),
];

const SURFACE_VESSEL: &[Field] = &[
    bits("WakeSize", 7, 2),
    bit("RunningLightsOn", 12),
    bit("IsAccommodationLadderLowered", 16),
    bit("IsFenceRaised", 17),
    bit("IsFlagRaised", 18),
    bit("TowedArraySonar", 27),
    bit("SpotLightsOn", 28),
    bit("InteriorLightsOn", 29),
    capability("SlingLoadableCapability", 6),
    capability("IEDPresenceIndicator", 7),
    capability("TaskOrganizableCapability", 8),
];

const LIFEFORM: &[Field] = &[
    bits("Health", 3, 2),
    bit("MountedHoistedStatus", 22),
    capability("AmmunitionSupplyCapability", 0),
    capability("FuelSupplyCapability", 1),
    capability("RecoveryCapability", 2),
    capability("RepairCapability", 3),
];

const HUMAN: &[Field] = &[
    bit("PaintScheme", 0),
    bits("ComplianceStatus", 5, 4),
    bits("ClothingIRSignature", 9, 2),
    bit("SignalSmokeInUse", 11),
    bit("FlashLightsOn", 12),
    bit("SignalMirrorInUse", 13),
    bit("IRStrobeOn", 14),
    bit("IRIlluminatorOn", 15),
    bits("LifeFormPosture", 16, 4),
    bit("IsSmokingCigarette", 20),
    bits("WeaponImplement1", 24, 2),
    bits("WeaponImplement2", 26, 2),
    bits("CamouflageType", 28, 2).or(3),
    bit("ConcealedStationary", 30),
    bit("ConcealedMovement", 31),
];

const CULTURAL_FEATURE: &[Field] = &[
    bits("DamageArea", 0, 3),
    bits("Damage", 3, 2),
    bit("IsSmokeEmanating", 5),
    bit("IsFlaming", 15),
    bit("InternalHeatOn", 22),
    bit("ExteriorLightsOn", 28),
    bit("InteriorLightsOn", 29),
    bit("MaskedCloaked", 31),
    capability("SlingLoadableCapability", 6),
    capability("IEDPresenceIndicator", 7),
];

const MUNITION: &[Field] = &[
    bits("Damage", 3, 2),
    bit("IsSmokeVaporEmanating", 5),
    bit("IsEngineEmittingSmoke", 6),
    bits("VaporTrailSize", 7, 2),
    bit("IsFlaming", 15),
    bit("LaunchFlashPresent", 16),
    bit("PowerPlantOn", 22),
    bits("CoverShroudStatus", 24, 2).or(2),
    bit("MaskedCloaked", 31),
    capability("IEDPresenceIndicator", 7),
];

const EXPENDABLES: &[Field] = &[
    bits("Damage", 3, 2),
    bit("IsSmokeEmanating", 5),
    bits("ParachuteStatus", 7, 2),
    bits("FlareSmokeColor", 9, 3),
    bit("IsFlaming", 15),
    bit("LaunchFlashPresent", 16),
    bits("FlareSmokeStatus", 17, 2).or(1),
    bit("PowerPlantOn", 22),
    bits("SpotChaffStatus", 24, 2).or(1),
    bit("MaskedCloaked", 31),
];

const SENSOR: &[Field] = &[
    bit("PaintScheme", 0),
    bit("MobilityKilled", 1),
    bit("MissionKilled", 2),
    bits("Damage", 3, 2),
    bit("IsSmokeEmanating", 5),
    bit("IsEngineEmittingSmoke", 6),
    bits("TrailingEffects", 7, 2),
    bit("LightsOn", 12),
    bit("IsFlaming", 15),
    bit("AntennaRaised", 16),
    bits("CamouflageType", 17, 2).or(3),
    bit("ConcealedPosition", 19),
    bit("PowerPlantOn", 22),
    bit("TentExtended", 24),
    bit("BlackoutLightsOn", 26),
    bit("InteriorLightsOn", 29),
    capability("SlingLoadableCapability", 6),
    capability("IEDPresenceIndicator", 7),
    capability("TaskOrganizableCapability", 8),
];

const SUPPLIES: &[Field] = &[
    bit("PaintScheme", 0),
    bits("Damage", 3, 2),
    bits("ParachuteStatus", 7, 2),
    bit("IsFlaming", 15),
    bits("DeployedStatus", 24, 2),
    bit("MaskedCloaked", 31),
    capability("AmmunitionSupplyCapability", 0),
    capability("FuelSupplyCapability", 1),
    capability("SlingLoadableCapability", 6),
    capability("IEDPresenceIndicator", 7),
];

const ENVIRONMENTAL_ENTITY: &[Field] =
    &[bits("Density", 16, 4), bit("MaskedCloaked", 31), capability("IEDPresenceIndicator", 7)];

/// The classes whose own attributes carry the appearance or the capabilities.
const CLASSES: &[(ObjectClass, &[Field])] = &[
    (ObjectClass::Platform, PLATFORM),
    (ObjectClass::Aircraft, AIRCRAFT),
    (ObjectClass::AmphibiousVehicle, AMPHIBIOUS_VEHICLE),
    (ObjectClass::GroundVehicle, GROUND_VEHICLE),
    (ObjectClass::MultiDomainPlatform, MULTI_DOMAIN_PLATFORM),
    (ObjectClass::SubmersibleVessel, SUBMERSIBLE_VESSEL),
    (ObjectClass::SurfaceVessel, SURFACE_VESSEL),
    (ObjectClass::Lifeform, LIFEFORM),
    (ObjectClass::Human, HUMAN),
    (ObjectClass::CulturalFeature, CULTURAL_FEATURE),
    (ObjectClass::Munition, MUNITION),
    (ObjectClass::Expendables, EXPENDABLES),
    (ObjectClass::Sensor, SENSOR),
    (ObjectClass::Supplies, SUPPLIES),
    (ObjectClass::EnvironmentalEntity, ENVIRONMENTAL_ENTITY),
];

/// The attributes of a class, inherited ones included, for an entity type of this domain.
fn fields(class: ObjectClass, domain: u8) -> impl Iterator<Item = (AttributeName, &'static Field)> {
    CLASSES
        .iter()
        .filter(move |(declaring, _)| class.is_a(*declaring))
        .flat_map(|(declaring, fields)| fields.iter().map(|field| (attribute(*declaring, field.name), field)))
        .filter(move |(_, field)| field.is_for(domain))
}

/// The names of all the attributes of this module.
pub(crate) fn attributes() -> impl Iterator<Item = AttributeName> {
    CLASSES.iter().flat_map(|(class, fields)| fields.iter().map(|field| attribute(*class, field.name)))
}

/// Whether an attribute is one of this module.
pub(crate) fn has(attribute: &AttributeName) -> bool {
    CLASSES
        .iter()
        .find(|(class, _)| *class == attribute.class)
        .is_some_and(|(_, fields)| fields.iter().any(|field| field.name == attribute.name))
}

/// The attributes an object of `class` takes from the fields of DIS, for an entity type of this domain.
pub fn split(class: ObjectClass, domain: u8, states: States) -> BTreeMap<AttributeName, u8> {
    fields(class, domain).map(|(attribute, field)| (attribute, field.read(states))).collect()
}

/// As [`split`], for an appearance laid out as that of another class, `layout`: each attribute is read where
/// `layout` has the attribute of the same name, and has its default value if `layout` has none. The capabilities
/// have one layout.
pub fn split_as(
    class: ObjectClass,
    domain: u8,
    layout: ObjectClass,
    states: States,
) -> BTreeMap<AttributeName, u8> {
    fields(class, domain)
        .map(|(attribute, field)| {
            let value = match field.word {
                Word::Capabilities => field.read(states),
                Word::Appearance => fields(layout, domain)
                    .find(|(_, other)| other.word == Word::Appearance && other.name == field.name)
                    .map_or(field.default, |(_, other)| other.read(states)),
            };
            (attribute, value)
        })
        .collect()
}

/// The fields of DIS an object of `class` gives, for an entity type of this domain.
pub fn join(class: ObjectClass, domain: u8, values: &BTreeMap<AttributeName, u8>) -> States {
    let mut states = States::default();
    for (attribute, field) in fields(class, domain) {
        field.write(values.get(&attribute).copied(), &mut states);
    }
    states
}

#[cfg(test)]
mod tests {
    use super::super::super::RprVersion::V3;
    use super::*;

    /// The classes the gateway may register or discover, with the domains that make a difference.
    fn objects() -> impl Iterator<Item = (ObjectClass, u8)> {
        ObjectClass::all(V3).iter().filter(|class| class.is_entity()).flat_map(|class| {
            let several = matches!(class, ObjectClass::AmphibiousVehicle | ObjectClass::MultiDomainPlatform);
            let domains = if several { 0..=5 } else { 1..=1 };
            domains.map(move |domain| (*class, domain))
        })
    }

    #[test]
    fn no_bit_is_that_of_two_attributes_of_an_object() {
        assert_eq!(attributes().count(), 239);
        for (class, domain) in objects() {
            let mut seen = States { appearance: 1 << 21 | 1 << 23, capabilities: 0 };
            for (attribute, field) in fields(class, domain) {
                let mut here = States::default();
                field.write(Some(field.mask()), &mut here);
                assert_eq!(here.appearance & seen.appearance, 0, "{attribute}, domain {domain}");
                assert_eq!(here.capabilities & seen.capabilities, 0, "{attribute}, domain {domain}");
                seen.appearance |= here.appearance;
                seen.capabilities |= here.capabilities;
            }
        }
    }

    /// Every attribute with each of the 256 values it can have, alone, to DIS and back.
    #[test]
    fn every_value_of_every_attribute_goes_to_dis_and_back() {
        let mut tried = std::collections::BTreeSet::new();
        for (class, domain) in objects() {
            for (attribute, field) in fields(class, domain) {
                for value in 0..=u8::MAX {
                    let back =
                        split(class, domain, join(class, domain, &BTreeMap::from([(attribute, value)])));
                    let expected = match (field.width, value) {
                        (1, 0) => 0,
                        (1, _) => 1,
                        (width, value) if value >> width != 0 => field.default,
                        (_, value) => value,
                    };
                    assert_eq!(back[&attribute], expected, "{attribute} = {value}");
                    let others = fields(class, domain).filter(|(other, _)| *other != attribute);
                    assert!(others.into_iter().all(|(other, field)| back[&other] == field.default));
                }
                tried.insert(attribute);
            }
        }
        assert_eq!(tried.len(), 239);
    }

    #[test]
    fn a_domain_chooses_the_attribute_of_a_bit() {
        let states = States { appearance: 1 << 12, capabilities: 0 };
        let on = |class, domain| -> Vec<&str> {
            let values = split(class, domain, states);
            values.into_iter().filter(|(_, value)| *value == 1).map(|(attribute, _)| attribute.name).collect()
        };
        assert_eq!(on(ObjectClass::AmphibiousVehicle, 1), ["HeadLightsOn"]);
        assert_eq!(on(ObjectClass::AmphibiousVehicle, 3), ["RunningLightsOn"]);
        assert_eq!(on(ObjectClass::MultiDomainPlatform, 2), ["LandingLightsOn"]);
        assert_eq!(on(ObjectClass::MultiDomainPlatform, 0), [""; 0], "no layout for that domain");
        assert_eq!(on(ObjectClass::MultiDomainPlatform, 200), [""; 0]);
    }

    #[test]
    fn an_appearance_laid_out_as_that_of_another_class_gives_the_attributes_of_the_same_name() {
        // Land: tail lights (13), launcher (16), interior lights forward (29), masked (31); damage 2 for all.
        let states = States { appearance: 1 << 13 | 1 << 16 | 1 << 27 | 2 << 3, capabilities: 1 };
        let values = split_as(ObjectClass::Aircraft, 2, ObjectClass::GroundVehicle, states);
        let given: Vec<(&str, u8)> = values
            .iter()
            .filter(|(_, value)| **value != 0)
            .map(|(name, value)| (name.name, *value))
            .collect();
        // Not the navigation lights nor the afterburner, which have these bits in the air; the brightness is 1 unless
        // said otherwise.
        assert_eq!(
            given,
            [("AmmunitionSupplyCapability", 1), ("Damage", 2), ("NavigationPositionBrightness", 1)]
        );
    }
}
