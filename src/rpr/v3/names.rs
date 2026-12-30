//! The names of the RPR FOM 3.0 that the RPR FOM 2.0 does not have, or has elsewhere.
//!
//! [`ObjectClass::all`], [`attributes_of`](super::super::names::attributes_of) and the methods of
//! [`InteractionClass`] give all the names the gateway uses, for either version.

use super::super::names::{AttributeName, InteractionClass, ObjectClass, RprVersion, attr as common};

/// The object classes the gateway uses, parents before children.
pub(crate) const OBJECT_CLASSES: &[ObjectClass] = &[
    ObjectClass::BaseEntity,
    ObjectClass::EnvironmentalEntity,
    ObjectClass::PhysicalEntity,
    ObjectClass::Platform,
    ObjectClass::Aircraft,
    ObjectClass::AmphibiousVehicle,
    ObjectClass::GroundVehicle,
    ObjectClass::MultiDomainPlatform,
    ObjectClass::Spacecraft,
    ObjectClass::SubmersibleVessel,
    ObjectClass::SurfaceVessel,
    ObjectClass::Lifeform,
    ObjectClass::Human,
    ObjectClass::NonHuman,
    ObjectClass::CulturalFeature,
    ObjectClass::Expendables,
    ObjectClass::Munition,
    ObjectClass::Radio,
    ObjectClass::Sensor,
    ObjectClass::Supplies,
    ObjectClass::EmbeddedSystem,
    ObjectClass::RadioTransmitter,
    ObjectClass::RadioReceiver,
];

/// The attributes the RPR FOM 2.0 does not have.
pub mod attr {
    use super::super::super::names::ObjectClass::{PhysicalEntity, RadioReceiver, RadioTransmitter};
    use super::super::super::names::{AttributeName, attribute};

    /// `PhysicalEntity.LVCIndicator`: live, virtual or constructive.
    pub const LVC_INDICATOR: AttributeName = attribute(PhysicalEntity, "LVCIndicator");
    /// `PhysicalEntity.VariableParametersArray`: articulated and attached parts, separation, association.
    pub const VARIABLE_PARAMETERS: AttributeName = attribute(PhysicalEntity, "VariableParametersArray");

    /// `RadioTransmitter.FrequencyHopInUse`.
    pub const FREQUENCY_HOP_IN_USE: AttributeName = attribute(RadioTransmitter, "FrequencyHopInUse");
    /// `RadioTransmitter.HighFidelityHAVEQUICKData`.
    pub const HIGH_FIDELITY_HAVE_QUICK_DATA: AttributeName =
        attribute(RadioTransmitter, "HighFidelityHAVEQUICKData");
    /// `RadioTransmitter.Power`, decibel-milliwatts.
    pub const POWER: AttributeName = attribute(RadioTransmitter, "Power");
    /// `RadioTransmitter.PseudoNoiseInUse`.
    pub const PSEUDO_NOISE_IN_USE: AttributeName = attribute(RadioTransmitter, "PseudoNoiseInUse");
    /// `RadioTransmitter.RadioAttachedIndicator`.
    pub const TRANSMITTER_ATTACHED_INDICATOR: AttributeName =
        attribute(RadioTransmitter, "RadioAttachedIndicator");
    /// `RadioTransmitter.RFModulationSystemParameters`.
    pub const RF_MODULATION_SYSTEM_PARAMETERS: AttributeName =
        attribute(RadioTransmitter, "RFModulationSystemParameters");

    /// `RadioReceiver.RadioAttachedIndicator`.
    pub const RECEIVER_ATTACHED_INDICATOR: AttributeName = attribute(RadioReceiver, "RadioAttachedIndicator");
}

/// The attributes the gateway uses, but for those that carry the DIS appearance and capabilities.
pub(crate) const ATTRIBUTES: &[AttributeName] = &[
    common::ENTITY_TYPE,
    common::ENTITY_IDENTIFIER,
    common::SPATIAL,
    common::ALTERNATE_ENTITY_TYPE,
    common::FORCE_IDENTIFIER,
    common::MARKING,
    attr::LVC_INDICATOR,
    attr::VARIABLE_PARAMETERS,
    common::HOST_ENTITY_IDENTIFIER,
    common::HOST_OBJECT_IDENTIFIER,
    common::RELATIVE_POSITION,
    common::ANTENNA_PATTERN_DATA,
    common::CRYPTOGRAPHIC_MODE,
    common::CRYPTO_SYSTEM,
    common::ENCRYPTION_KEY_IDENTIFIER,
    common::FREQUENCY,
    common::FREQUENCY_BANDWIDTH,
    attr::FREQUENCY_HOP_IN_USE,
    attr::HIGH_FIDELITY_HAVE_QUICK_DATA,
    attr::POWER,
    attr::PSEUDO_NOISE_IN_USE,
    attr::TRANSMITTER_ATTACHED_INDICATOR,
    common::TRANSMITTER_RADIO_INDEX,
    common::RADIO_INPUT_SOURCE,
    common::RADIO_SYSTEM_TYPE,
    attr::RF_MODULATION_SYSTEM_PARAMETERS,
    common::RF_MODULATION_TYPE,
    common::STREAM_TAG,
    common::TIME_HOP_IN_USE,
    common::TRANSMITTER_OPERATIONAL_STATUS,
    common::TRANSMITTER_WORLD_LOCATION,
    attr::RECEIVER_ATTACHED_INDICATOR,
    common::RECEIVER_RADIO_INDEX,
    common::RECEIVED_POWER,
    common::RECEIVED_TRANSMITTER_IDENTIFIER,
    common::RECEIVER_OPERATIONAL_STATUS,
];

/// The interaction classes the gateway uses.
pub(crate) const INTERACTION_CLASSES: &[InteractionClass] = &[
    InteractionClass::WeaponFire,
    InteractionClass::ExpendableFire,
    InteractionClass::MunitionDetonation,
    InteractionClass::ExpendableBurst,
    InteractionClass::Explosion,
    InteractionClass::EncodedAudioRadioSignal,
    InteractionClass::RawBinaryRadioSignal,
    InteractionClass::ApplicationSpecificRadioSignal,
    InteractionClass::DatabaseIndexRadioSignal,
];

/// The full name of an interaction class.
pub(crate) fn interaction_name(class: InteractionClass) -> &'static str {
    match class {
        InteractionClass::WeaponFire => "HLAinteractionRoot.Fire.WeaponFire",
        InteractionClass::ExpendableFire => "HLAinteractionRoot.Fire.ExpendableFire",
        InteractionClass::MunitionDetonation => "HLAinteractionRoot.Detonation.MunitionDetonation",
        InteractionClass::ExpendableBurst => "HLAinteractionRoot.Detonation.ExpendableBurst",
        InteractionClass::Explosion => "HLAinteractionRoot.Detonation.Explosion",
        InteractionClass::EncodedAudioRadioSignal => "HLAinteractionRoot.RadioSignal.EncodedAudioRadioSignal",
        InteractionClass::RawBinaryRadioSignal => "HLAinteractionRoot.RadioSignal.RawBinaryRadioSignal",
        InteractionClass::ApplicationSpecificRadioSignal => {
            "HLAinteractionRoot.RadioSignal.ApplicationSpecificRadioSignal"
        }
        InteractionClass::DatabaseIndexRadioSignal => {
            "HLAinteractionRoot.RadioSignal.DatabaseIndexRadioSignal"
        }
    }
}

/// The names of the parameters of an interaction class the gateway reads and writes, inherited ones
/// included.
pub(crate) fn parameters(class: InteractionClass) -> &'static [&'static str] {
    match class {
        InteractionClass::WeaponFire => &[
            "FiringObjectIdentifier",
            "TargetObjectIdentifier",
            "EventIdentifier",
            "FireMissionIndex",
            "FiringLocation",
            "InitialVelocityVector",
            "FireControlSolutionRange",
            "MunitionObjectIdentifier",
            "MunitionType",
            "WarheadType",
            "FuseType",
            "QuantityFired",
            "RateOfFire",
        ],
        InteractionClass::ExpendableFire => &[
            "FiringObjectIdentifier",
            "TargetObjectIdentifier",
            "EventIdentifier",
            "FireMissionIndex",
            "FiringLocation",
            "InitialVelocityVector",
            "FireControlSolutionRange",
            "ExpendableObjectIdentifier",
            "ExpendableType",
        ],
        InteractionClass::MunitionDetonation => &[
            "EventIdentifier",
            "FinalVelocityVector",
            "DetonationLocation",
            "RelativeDetonationLocation",
            "DetonationResultCode",
            "VariableParametersArray",
            "FiringObjectIdentifier",
            "TargetObjectIdentifier",
            "MunitionObjectIdentifier",
            "MunitionType",
            "WarheadType",
            "FuseType",
            "QuantityFired",
            "RateOfFire",
        ],
        InteractionClass::ExpendableBurst => &[
            "EventIdentifier",
            "FinalVelocityVector",
            "DetonationLocation",
            "RelativeDetonationLocation",
            "DetonationResultCode",
            "VariableParametersArray",
            "LaunchingObjectIdentifier",
            "ThreatObjectIdentifier",
            "ExpendableObjectIdentifier",
            "ExpendableType",
        ],
        InteractionClass::Explosion => &[
            "EventIdentifier",
            "FinalVelocityVector",
            "DetonationLocation",
            "RelativeDetonationLocation",
            "DetonationResultCode",
            "VariableParametersArray",
            "SourceObjectIdentifier",
            "ExplodedObjectIdentifier",
            "ExplodingObjectType",
            "ExplosiveMaterial",
            "ExplosiveForce",
        ],
        // The radio signals have the parameters they had.
        InteractionClass::EncodedAudioRadioSignal
        | InteractionClass::RawBinaryRadioSignal
        | InteractionClass::ApplicationSpecificRadioSignal
        | InteractionClass::DatabaseIndexRadioSignal => class.parameters(RprVersion::V2),
    }
}
