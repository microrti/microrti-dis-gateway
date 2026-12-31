//! The object classes, attributes, interaction classes and parameters of the RPR FOM the gateway uses, by
//! name, for the versions 2.0 and 3.0 ([`RprVersion`]).
//!
//! Attributes and parameters are named with the class that declares them: two classes may declare
//! attributes with the same name (`RadioIndex` of `RadioTransmitter` and of `RadioReceiver`), and the
//! RTI gives them different handles.

use std::fmt;

use super::v3;

/// A version of the RPR FOM: a federation execution uses one or the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RprVersion {
    /// 2.0, SISO-STD-001.1-2015.
    V2,
    /// 3.0, SISO-STD-001.1-2025.
    V3,
}

impl fmt::Display for RprVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            RprVersion::V2 => "RPR FOM 2.0",
            RprVersion::V3 => "RPR FOM 3.0",
        })
    }
}

/// An object class of the RPR FOM.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ObjectClass {
    /// `BaseEntity`.
    BaseEntity,
    /// `BaseEntity.EnvironmentalEntity`, which the gateway uses with the RPR FOM 3.0 only.
    EnvironmentalEntity,
    /// `BaseEntity.PhysicalEntity`.
    PhysicalEntity,
    /// `...PhysicalEntity.Platform`.
    Platform,
    /// `...Platform.Aircraft`.
    Aircraft,
    /// `...Platform.AmphibiousVehicle`.
    AmphibiousVehicle,
    /// `...Platform.GroundVehicle`.
    GroundVehicle,
    /// `...Platform.MultiDomainPlatform`.
    MultiDomainPlatform,
    /// `...Platform.Spacecraft`.
    Spacecraft,
    /// `...Platform.SubmersibleVessel`.
    SubmersibleVessel,
    /// `...Platform.SurfaceVessel`.
    SurfaceVessel,
    /// `...PhysicalEntity.Lifeform`.
    Lifeform,
    /// `...Lifeform.Human`.
    Human,
    /// `...Lifeform.NonHuman`.
    NonHuman,
    /// `...PhysicalEntity.CulturalFeature`.
    CulturalFeature,
    /// `...PhysicalEntity.Expendables`.
    Expendables,
    /// `...PhysicalEntity.Munition`.
    Munition,
    /// `...PhysicalEntity.Radio`.
    Radio,
    /// `...PhysicalEntity.Sensor`.
    Sensor,
    /// `...PhysicalEntity.Supplies`.
    Supplies,
    /// `EmbeddedSystem`.
    EmbeddedSystem,
    /// `EmbeddedSystem.RadioTransmitter`.
    RadioTransmitter,
    /// `EmbeddedSystem.RadioReceiver`.
    RadioReceiver,
}

impl ObjectClass {
    /// The classes the gateway uses with the RPR FOM 2.0, parents before children.
    const V2: &'static [ObjectClass] = &[
        ObjectClass::BaseEntity,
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

    /// The classes the gateway uses with a version of the RPR FOM, parents before children.
    pub fn all(version: RprVersion) -> &'static [ObjectClass] {
        match version {
            RprVersion::V2 => Self::V2,
            RprVersion::V3 => v3::names::OBJECT_CLASSES,
        }
    }

    /// The class this one derives from, `None` under `HLAobjectRoot`.
    pub fn parent(self) -> Option<ObjectClass> {
        use ObjectClass::*;
        match self {
            BaseEntity | EmbeddedSystem => None,
            PhysicalEntity | EnvironmentalEntity => Some(BaseEntity),
            Platform | Lifeform | CulturalFeature | Expendables | Munition | Radio | Sensor | Supplies => {
                Some(PhysicalEntity)
            }
            Aircraft | AmphibiousVehicle | GroundVehicle | MultiDomainPlatform | Spacecraft
            | SubmersibleVessel | SurfaceVessel => Some(Platform),
            Human | NonHuman => Some(Lifeform),
            RadioTransmitter | RadioReceiver => Some(EmbeddedSystem),
        }
    }

    /// The class's own name.
    pub fn short_name(self) -> &'static str {
        use ObjectClass::*;
        match self {
            BaseEntity => "BaseEntity",
            EnvironmentalEntity => "EnvironmentalEntity",
            PhysicalEntity => "PhysicalEntity",
            Platform => "Platform",
            Aircraft => "Aircraft",
            AmphibiousVehicle => "AmphibiousVehicle",
            GroundVehicle => "GroundVehicle",
            MultiDomainPlatform => "MultiDomainPlatform",
            Spacecraft => "Spacecraft",
            SubmersibleVessel => "SubmersibleVessel",
            SurfaceVessel => "SurfaceVessel",
            Lifeform => "Lifeform",
            Human => "Human",
            NonHuman => "NonHuman",
            CulturalFeature => "CulturalFeature",
            Expendables => "Expendables",
            Munition => "Munition",
            Radio => "Radio",
            Sensor => "Sensor",
            Supplies => "Supplies",
            EmbeddedSystem => "EmbeddedSystem",
            RadioTransmitter => "RadioTransmitter",
            RadioReceiver => "RadioReceiver",
        }
    }

    /// The full name, from `HLAobjectRoot`.
    pub fn name(self) -> String {
        let mut path = vec![self.short_name()];
        let mut class = self;
        while let Some(parent) = class.parent() {
            path.push(parent.short_name());
            class = parent;
        }
        path.push("HLAobjectRoot");
        path.reverse();
        path.join(".")
    }

    /// Whether this class is `ancestor` or derives from it.
    pub fn is_a(self, ancestor: ObjectClass) -> bool {
        let mut class = Some(self);
        while let Some(current) = class {
            if current == ancestor {
                return true;
            }
            class = current.parent();
        }
        false
    }

    /// Whether objects of this class are entities (`BaseEntity` and below).
    pub fn is_entity(self) -> bool {
        self.is_a(ObjectClass::BaseEntity)
    }
}

impl fmt::Display for ObjectClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.short_name())
    }
}

/// An attribute: the class that declares it and its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AttributeName {
    /// The declaring class.
    pub class: ObjectClass,
    /// The name.
    pub name: &'static str,
}

impl fmt::Display for AttributeName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.class, self.name)
    }
}

pub(crate) const fn attribute(class: ObjectClass, name: &'static str) -> AttributeName {
    AttributeName { class, name }
}

/// The attributes the gateway uses with the RPR FOM 2.0; those of the RPR FOM 3.0 with the same name are the
/// same constants, the others are in [`v3::names::attr`].
pub mod attr {
    use super::ObjectClass::*;
    use super::{AttributeName, attribute};

    /// `BaseEntity.EntityType`.
    pub const ENTITY_TYPE: AttributeName = attribute(BaseEntity, "EntityType");
    /// `BaseEntity.EntityIdentifier`.
    pub const ENTITY_IDENTIFIER: AttributeName = attribute(BaseEntity, "EntityIdentifier");
    /// `BaseEntity.Spatial`.
    pub const SPATIAL: AttributeName = attribute(BaseEntity, "Spatial");

    /// `PhysicalEntity.AlternateEntityType`.
    pub const ALTERNATE_ENTITY_TYPE: AttributeName = attribute(PhysicalEntity, "AlternateEntityType");
    /// `PhysicalEntity.ArticulatedParametersArray`.
    pub const ARTICULATED_PARAMETERS: AttributeName = attribute(PhysicalEntity, "ArticulatedParametersArray");
    /// `PhysicalEntity.CamouflageType`.
    pub const CAMOUFLAGE_TYPE: AttributeName = attribute(PhysicalEntity, "CamouflageType");
    /// `PhysicalEntity.DamageState`.
    pub const DAMAGE_STATE: AttributeName = attribute(PhysicalEntity, "DamageState");
    /// `PhysicalEntity.ForceIdentifier`.
    pub const FORCE_IDENTIFIER: AttributeName = attribute(PhysicalEntity, "ForceIdentifier");
    /// `PhysicalEntity.Marking`.
    pub const MARKING: AttributeName = attribute(PhysicalEntity, "Marking");
    /// `PhysicalEntity.TrailingEffectsCode`.
    pub const TRAILING_EFFECTS_CODE: AttributeName = attribute(PhysicalEntity, "TrailingEffectsCode");

    /// `Platform.HatchState`.
    pub const HATCH_STATE: AttributeName = attribute(Platform, "HatchState");

    /// `Lifeform.StanceCode`.
    pub const STANCE_CODE: AttributeName = attribute(Lifeform, "StanceCode");
    /// `Lifeform.PrimaryWeaponState`.
    pub const PRIMARY_WEAPON_STATE: AttributeName = attribute(Lifeform, "PrimaryWeaponState");
    /// `Lifeform.SecondaryWeaponState`.
    pub const SECONDARY_WEAPON_STATE: AttributeName = attribute(Lifeform, "SecondaryWeaponState");
    /// `Lifeform.ComplianceState`.
    pub const COMPLIANCE_STATE: AttributeName = attribute(Lifeform, "ComplianceState");

    /// `EmbeddedSystem.EntityIdentifier`: the host entity.
    pub const HOST_ENTITY_IDENTIFIER: AttributeName = attribute(EmbeddedSystem, "EntityIdentifier");
    /// `EmbeddedSystem.HostObjectIdentifier`.
    pub const HOST_OBJECT_IDENTIFIER: AttributeName = attribute(EmbeddedSystem, "HostObjectIdentifier");
    /// `EmbeddedSystem.RelativePosition`.
    pub const RELATIVE_POSITION: AttributeName = attribute(EmbeddedSystem, "RelativePosition");

    /// `RadioTransmitter.AntennaPatternData`.
    pub const ANTENNA_PATTERN_DATA: AttributeName = attribute(RadioTransmitter, "AntennaPatternData");
    /// `RadioTransmitter.CryptographicMode`.
    pub const CRYPTOGRAPHIC_MODE: AttributeName = attribute(RadioTransmitter, "CryptographicMode");
    /// `RadioTransmitter.CryptoSystem`.
    pub const CRYPTO_SYSTEM: AttributeName = attribute(RadioTransmitter, "CryptoSystem");
    /// `RadioTransmitter.EncryptionKeyIdentifier`.
    pub const ENCRYPTION_KEY_IDENTIFIER: AttributeName =
        attribute(RadioTransmitter, "EncryptionKeyIdentifier");
    /// `RadioTransmitter.Frequency`.
    pub const FREQUENCY: AttributeName = attribute(RadioTransmitter, "Frequency");
    /// `RadioTransmitter.FrequencyBandwidth`.
    pub const FREQUENCY_BANDWIDTH: AttributeName = attribute(RadioTransmitter, "FrequencyBandwidth");
    /// `RadioTransmitter.RadioIndex`.
    pub const TRANSMITTER_RADIO_INDEX: AttributeName = attribute(RadioTransmitter, "RadioIndex");
    /// `RadioTransmitter.RadioInputSource`.
    pub const RADIO_INPUT_SOURCE: AttributeName = attribute(RadioTransmitter, "RadioInputSource");
    /// `RadioTransmitter.RadioSystemType`.
    pub const RADIO_SYSTEM_TYPE: AttributeName = attribute(RadioTransmitter, "RadioSystemType");
    /// `RadioTransmitter.RFModulationSystemType`.
    pub const RF_MODULATION_SYSTEM_TYPE: AttributeName =
        attribute(RadioTransmitter, "RFModulationSystemType");
    /// `RadioTransmitter.RFModulationType`.
    pub const RF_MODULATION_TYPE: AttributeName = attribute(RadioTransmitter, "RFModulationType");
    /// `RadioTransmitter.SpreadSpectrum`.
    pub const SPREAD_SPECTRUM: AttributeName = attribute(RadioTransmitter, "SpreadSpectrum");
    /// `RadioTransmitter.StreamTag`.
    pub const STREAM_TAG: AttributeName = attribute(RadioTransmitter, "StreamTag");
    /// `RadioTransmitter.TimeHopInUse`.
    pub const TIME_HOP_IN_USE: AttributeName = attribute(RadioTransmitter, "TimeHopInUse");
    /// `RadioTransmitter.TransmittedPower`.
    pub const TRANSMITTED_POWER: AttributeName = attribute(RadioTransmitter, "TransmittedPower");
    /// `RadioTransmitter.TransmitterOperationalStatus`.
    pub const TRANSMITTER_OPERATIONAL_STATUS: AttributeName =
        attribute(RadioTransmitter, "TransmitterOperationalStatus");
    /// `RadioTransmitter.WorldLocation`.
    pub const TRANSMITTER_WORLD_LOCATION: AttributeName = attribute(RadioTransmitter, "WorldLocation");

    /// `RadioReceiver.RadioIndex`.
    pub const RECEIVER_RADIO_INDEX: AttributeName = attribute(RadioReceiver, "RadioIndex");
    /// `RadioReceiver.ReceivedPower`.
    pub const RECEIVED_POWER: AttributeName = attribute(RadioReceiver, "ReceivedPower");
    /// `RadioReceiver.ReceivedTransmitterIdentifier`.
    pub const RECEIVED_TRANSMITTER_IDENTIFIER: AttributeName =
        attribute(RadioReceiver, "ReceivedTransmitterIdentifier");
    /// `RadioReceiver.ReceiverOperationalStatus`.
    pub const RECEIVER_OPERATIONAL_STATUS: AttributeName =
        attribute(RadioReceiver, "ReceiverOperationalStatus");
}

/// The `RPRboolean` attributes of entities that the DIS appearance and capabilities carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Flag {
    /// `PhysicalEntity.EngineSmokeOn`.
    EngineSmokeOn,
    /// `PhysicalEntity.FirePowerDisabled`.
    FirePowerDisabled,
    /// `PhysicalEntity.FlamesPresent`.
    FlamesPresent,
    /// `PhysicalEntity.HasAmmunitionSupplyCap`.
    HasAmmunitionSupplyCap,
    /// `PhysicalEntity.HasFuelSupplyCap`.
    HasFuelSupplyCap,
    /// `PhysicalEntity.HasRecoveryCap`.
    HasRecoveryCap,
    /// `PhysicalEntity.HasRepairCap`.
    HasRepairCap,
    /// `PhysicalEntity.Immobilized`.
    Immobilized,
    /// `PhysicalEntity.IsConcealed`.
    IsConcealed,
    /// `PhysicalEntity.PowerPlantOn`.
    PowerPlantOn,
    /// `PhysicalEntity.SmokePlumePresent`.
    SmokePlumePresent,
    /// `PhysicalEntity.TentDeployed`.
    TentDeployed,
    /// `Platform.AfterburnerOn`.
    AfterburnerOn,
    /// `Platform.AntiCollisionLightsOn`.
    AntiCollisionLightsOn,
    /// `Platform.BlackOutBrakeLightsOn`.
    BlackOutBrakeLightsOn,
    /// `Platform.BlackOutLightsOn`.
    BlackOutLightsOn,
    /// `Platform.BrakeLightsOn`.
    BrakeLightsOn,
    /// `Platform.FormationLightsOn`.
    FormationLightsOn,
    /// `Platform.HeadLightsOn`.
    HeadLightsOn,
    /// `Platform.InteriorLightsOn`.
    InteriorLightsOn,
    /// `Platform.LandingLightsOn`.
    LandingLightsOn,
    /// `Platform.LauncherRaised`.
    LauncherRaised,
    /// `Platform.NavigationLightsOn`.
    NavigationLightsOn,
    /// `Platform.RampDeployed`.
    RampDeployed,
    /// `Platform.RunningLightsOn`.
    RunningLightsOn,
    /// `Platform.SpotLightsOn`.
    SpotLightsOn,
    /// `Platform.TailLightsOn`.
    TailLightsOn,
    /// `Lifeform.FlashLightsOn`.
    FlashLightsOn,
}

impl Flag {
    /// Every flag.
    pub const ALL: [Flag; 28] = [
        Flag::EngineSmokeOn,
        Flag::FirePowerDisabled,
        Flag::FlamesPresent,
        Flag::HasAmmunitionSupplyCap,
        Flag::HasFuelSupplyCap,
        Flag::HasRecoveryCap,
        Flag::HasRepairCap,
        Flag::Immobilized,
        Flag::IsConcealed,
        Flag::PowerPlantOn,
        Flag::SmokePlumePresent,
        Flag::TentDeployed,
        Flag::AfterburnerOn,
        Flag::AntiCollisionLightsOn,
        Flag::BlackOutBrakeLightsOn,
        Flag::BlackOutLightsOn,
        Flag::BrakeLightsOn,
        Flag::FormationLightsOn,
        Flag::HeadLightsOn,
        Flag::InteriorLightsOn,
        Flag::LandingLightsOn,
        Flag::LauncherRaised,
        Flag::NavigationLightsOn,
        Flag::RampDeployed,
        Flag::RunningLightsOn,
        Flag::SpotLightsOn,
        Flag::TailLightsOn,
        Flag::FlashLightsOn,
    ];

    /// The attribute of this flag.
    pub fn attribute(self) -> AttributeName {
        use Flag::*;
        use ObjectClass::{Lifeform, PhysicalEntity, Platform};
        let (class, name) = match self {
            EngineSmokeOn => (PhysicalEntity, "EngineSmokeOn"),
            FirePowerDisabled => (PhysicalEntity, "FirePowerDisabled"),
            FlamesPresent => (PhysicalEntity, "FlamesPresent"),
            HasAmmunitionSupplyCap => (PhysicalEntity, "HasAmmunitionSupplyCap"),
            HasFuelSupplyCap => (PhysicalEntity, "HasFuelSupplyCap"),
            HasRecoveryCap => (PhysicalEntity, "HasRecoveryCap"),
            HasRepairCap => (PhysicalEntity, "HasRepairCap"),
            Immobilized => (PhysicalEntity, "Immobilized"),
            IsConcealed => (PhysicalEntity, "IsConcealed"),
            PowerPlantOn => (PhysicalEntity, "PowerPlantOn"),
            SmokePlumePresent => (PhysicalEntity, "SmokePlumePresent"),
            TentDeployed => (PhysicalEntity, "TentDeployed"),
            AfterburnerOn => (Platform, "AfterburnerOn"),
            AntiCollisionLightsOn => (Platform, "AntiCollisionLightsOn"),
            BlackOutBrakeLightsOn => (Platform, "BlackOutBrakeLightsOn"),
            BlackOutLightsOn => (Platform, "BlackOutLightsOn"),
            BrakeLightsOn => (Platform, "BrakeLightsOn"),
            FormationLightsOn => (Platform, "FormationLightsOn"),
            HeadLightsOn => (Platform, "HeadLightsOn"),
            InteriorLightsOn => (Platform, "InteriorLightsOn"),
            LandingLightsOn => (Platform, "LandingLightsOn"),
            LauncherRaised => (Platform, "LauncherRaised"),
            NavigationLightsOn => (Platform, "NavigationLightsOn"),
            RampDeployed => (Platform, "RampDeployed"),
            RunningLightsOn => (Platform, "RunningLightsOn"),
            SpotLightsOn => (Platform, "SpotLightsOn"),
            TailLightsOn => (Platform, "TailLightsOn"),
            FlashLightsOn => (Lifeform, "FlashLightsOn"),
        };
        attribute(class, name)
    }
}

/// The attributes of an object class the gateway reads and writes with a version of the RPR FOM: those
/// declared by the class and its ancestors.
pub fn attributes_of(version: RprVersion, class: ObjectClass) -> Vec<AttributeName> {
    let all = match version {
        RprVersion::V2 => attributes_of_version_2(),
        RprVersion::V3 => v3::names::ATTRIBUTES.iter().copied().chain(v3::appearance::attributes()).collect(),
    };
    all.into_iter().filter(|a| class.is_a(a.class)).collect()
}

fn attributes_of_version_2() -> Vec<AttributeName> {
    use attr::*;
    let all = [
        ENTITY_TYPE,
        ENTITY_IDENTIFIER,
        SPATIAL,
        ALTERNATE_ENTITY_TYPE,
        ARTICULATED_PARAMETERS,
        CAMOUFLAGE_TYPE,
        DAMAGE_STATE,
        FORCE_IDENTIFIER,
        MARKING,
        TRAILING_EFFECTS_CODE,
        HATCH_STATE,
        STANCE_CODE,
        PRIMARY_WEAPON_STATE,
        SECONDARY_WEAPON_STATE,
        COMPLIANCE_STATE,
        HOST_ENTITY_IDENTIFIER,
        HOST_OBJECT_IDENTIFIER,
        RELATIVE_POSITION,
        ANTENNA_PATTERN_DATA,
        CRYPTOGRAPHIC_MODE,
        CRYPTO_SYSTEM,
        ENCRYPTION_KEY_IDENTIFIER,
        FREQUENCY,
        FREQUENCY_BANDWIDTH,
        TRANSMITTER_RADIO_INDEX,
        RADIO_INPUT_SOURCE,
        RADIO_SYSTEM_TYPE,
        RF_MODULATION_SYSTEM_TYPE,
        RF_MODULATION_TYPE,
        SPREAD_SPECTRUM,
        STREAM_TAG,
        TIME_HOP_IN_USE,
        TRANSMITTED_POWER,
        TRANSMITTER_OPERATIONAL_STATUS,
        TRANSMITTER_WORLD_LOCATION,
        RECEIVER_RADIO_INDEX,
        RECEIVED_POWER,
        RECEIVED_TRANSMITTER_IDENTIFIER,
        RECEIVER_OPERATIONAL_STATUS,
    ];
    all.into_iter().chain(Flag::ALL.iter().map(|flag| flag.attribute())).collect()
}

/// An interaction class of the RPR FOM.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum InteractionClass {
    /// `WeaponFire`.
    WeaponFire,
    /// `Fire.ExpendableFire`, with the RPR FOM 3.0 only.
    ExpendableFire,
    /// `MunitionDetonation`.
    MunitionDetonation,
    /// `Detonation.ExpendableBurst`, with the RPR FOM 3.0 only.
    ExpendableBurst,
    /// `Detonation.Explosion`, with the RPR FOM 3.0 only.
    Explosion,
    /// `RadioSignal.EncodedAudioRadioSignal`.
    EncodedAudioRadioSignal,
    /// `RadioSignal.RawBinaryRadioSignal`.
    RawBinaryRadioSignal,
    /// `RadioSignal.ApplicationSpecificRadioSignal`.
    ApplicationSpecificRadioSignal,
    /// `RadioSignal.DatabaseIndexRadioSignal`.
    DatabaseIndexRadioSignal,
}

impl InteractionClass {
    /// The classes the gateway uses with the RPR FOM 2.0.
    const V2: &'static [InteractionClass] = &[
        InteractionClass::WeaponFire,
        InteractionClass::MunitionDetonation,
        InteractionClass::EncodedAudioRadioSignal,
        InteractionClass::RawBinaryRadioSignal,
        InteractionClass::ApplicationSpecificRadioSignal,
        InteractionClass::DatabaseIndexRadioSignal,
    ];

    /// The classes the gateway uses with a version of the RPR FOM.
    pub fn all(version: RprVersion) -> &'static [InteractionClass] {
        match version {
            RprVersion::V2 => Self::V2,
            RprVersion::V3 => v3::names::INTERACTION_CLASSES,
        }
    }

    /// The full name, from `HLAinteractionRoot`; a class of one version only has the name it has there.
    pub fn name(self, version: RprVersion) -> &'static str {
        match (version, self) {
            (RprVersion::V2, InteractionClass::WeaponFire) => "HLAinteractionRoot.WeaponFire",
            (RprVersion::V2, InteractionClass::MunitionDetonation) => "HLAinteractionRoot.MunitionDetonation",
            // The other classes of the RPR FOM 2.0 kept their names.
            _ => v3::names::interaction_name(self),
        }
    }

    /// The class's own name, the same in both versions.
    pub fn short_name(self) -> &'static str {
        self.name(RprVersion::V3).rsplit('.').next().unwrap_or_default()
    }

    /// The names of the parameters the gateway reads and writes; none for a class the version does not have.
    pub fn parameters(self, version: RprVersion) -> &'static [&'static str] {
        if version == RprVersion::V3 {
            return v3::names::parameters(self);
        }
        match self {
            InteractionClass::ExpendableFire
            | InteractionClass::ExpendableBurst
            | InteractionClass::Explosion => &[],
            InteractionClass::WeaponFire => &[
                "EventIdentifier",
                "FireControlSolutionRange",
                "FireMissionIndex",
                "FiringLocation",
                "FiringObjectIdentifier",
                "FuseType",
                "InitialVelocityVector",
                "MunitionObjectIdentifier",
                "MunitionType",
                "QuantityFired",
                "RateOfFire",
                "TargetObjectIdentifier",
                "WarheadType",
            ],
            InteractionClass::MunitionDetonation => &[
                "ArticulatedPartData",
                "DetonationLocation",
                "DetonationResultCode",
                "EventIdentifier",
                "FiringObjectIdentifier",
                "FinalVelocityVector",
                "FuseType",
                "MunitionObjectIdentifier",
                "MunitionType",
                "QuantityFired",
                "RateOfFire",
                "RelativeDetonationLocation",
                "TargetObjectIdentifier",
                "WarheadType",
            ],
            InteractionClass::EncodedAudioRadioSignal => &["AudioData"],
            InteractionClass::RawBinaryRadioSignal => &[
                "HostRadioIndex",
                "DataRate",
                "SignalDataLength",
                "SignalData",
                "TacticalDataLinkType",
                "TDLMessageCount",
            ],
            InteractionClass::ApplicationSpecificRadioSignal => &[
                "HostRadioIndex",
                "DataRate",
                "SignalDataLength",
                "SignalData",
                "TacticalDataLinkType",
                "TDLMessageCount",
                "UserProtocolID",
            ],
            InteractionClass::DatabaseIndexRadioSignal => &[
                "HostRadioIndex",
                "DatabaseIndex",
                "Duration",
                "StartOffset",
                "TacticalDataLinkType",
                "TDLMessageCount",
            ],
        }
    }
}

impl fmt::Display for InteractionClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.short_name())
    }
}

/// An interaction class of the RPR FOM 3.0 (SISO-STD-001.1-2025) that the RPR FOM 2.0 does not have: with
/// [`RPR_FOM_3_ATTRIBUTE`], how the two versions are told apart. The names the gateway cannot work without
/// are in both, with other datatypes.
pub const RPR_FOM_3_INTERACTION: &str = "HLAinteractionRoot.Fire.WeaponFire";

/// An attribute of the RPR FOM 3.0 that the RPR FOM 2.0 does not have, and its object class.
pub const RPR_FOM_3_ATTRIBUTE: (ObjectClass, &str) = (ObjectClass::PhysicalEntity, "VariableParametersArray");

/// A FOM module (IEEE 1516-2025 format) that declares the classes, attributes and parameters of this
/// module with the predefined datatype `HLAopaqueData`, for tests and demonstrations without the RPR FOM
/// files: the gateway works with it, but federates that use the real RPR FOM 2.0 modules cannot share a
/// federation execution with it (their datatypes differ).
pub fn test_fom_module() -> String {
    fn object(class: ObjectClass, depth: usize, out: &mut String) {
        let indent = "  ".repeat(depth);
        out.push_str(&format!("{indent}<objectClass>\n{indent}  <name>{}</name>\n", class.short_name()));
        out.push_str(&format!("{indent}  <sharing>PublishSubscribe</sharing>\n"));
        for attribute in attributes_of(RprVersion::V2, class).into_iter().filter(|a| a.class == class) {
            out.push_str(&format!(
                "{indent}  <attribute>\n{indent}    <name>{}</name>\n{indent}    <dataType>HLAopaqueData</dataType>\n\
                 {indent}    <updateType>Conditional</updateType>\n{indent}    <updateCondition>NA</updateCondition>\n\
                 {indent}    <ownership>DivestAcquire</ownership>\n{indent}    <sharing>PublishSubscribe</sharing>\n\
                 {indent}    <transportation>HLAbestEffort</transportation>\n{indent}    <order>Receive</order>\n\
                 {indent}  </attribute>\n",
                attribute.name
            ));
        }
        for &child in ObjectClass::V2.iter().filter(|c| c.parent() == Some(class)) {
            object(child, depth + 1, out);
        }
        out.push_str(&format!("{indent}</objectClass>\n"));
    }
    fn interaction(name: &str, parameters: &[&str], depth: usize, out: &mut String) {
        let indent = "  ".repeat(depth);
        out.push_str(&format!(
            "{indent}<interactionClass>\n{indent}  <name>{name}</name>\n{indent}  <sharing>PublishSubscribe</sharing>\n\
             {indent}  <transportation>HLAbestEffort</transportation>\n{indent}  <order>Receive</order>\n"
        ));
        for parameter in parameters {
            out.push_str(&format!(
                "{indent}  <parameter>\n{indent}    <name>{parameter}</name>\n{indent}    <dataType>HLAopaqueData</dataType>\n{indent}  </parameter>\n"
            ));
        }
    }
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!-- The class, attribute and parameter names the microrti-dis-gateway uses, as in the RPR FOM 2.0\n     \
         (SISO-STD-001.1-2015), every value typed HLAopaqueData. Generated by the gateway for tests and\n     \
         demonstrations; it is not the RPR FOM and holds none of its datatypes or text. -->\n\
         <objectModel xmlns=\"http://standards.ieee.org/IEEE1516-2025\">\n  <modelIdentification>\n    \
         <name>DIS gateway test module</name>\n    <type>FOM</type>\n    <version>1.0</version>\n    \
         <description>RPR FOM 2.0 names with opaque datatypes, for tests of microrti-dis-gateway</description>\n  \
         </modelIdentification>\n  <objects>\n    <objectClass>\n      <name>HLAobjectRoot</name>\n",
    );
    for &root in ObjectClass::V2.iter().filter(|c| c.parent().is_none()) {
        object(root, 3, &mut out);
    }
    out.push_str("    </objectClass>\n  </objects>\n  <interactions>\n    <interactionClass>\n      <name>HLAinteractionRoot</name>\n");
    for class in [InteractionClass::WeaponFire, InteractionClass::MunitionDetonation] {
        interaction(class.short_name(), class.parameters(RprVersion::V2), 3, &mut out);
        out.push_str("      </interactionClass>\n");
    }
    interaction("RadioSignal", &[], 3, &mut out);
    for class in InteractionClass::V2.iter().filter(|c| c.name(RprVersion::V2).contains(".RadioSignal.")) {
        interaction(class.short_name(), class.parameters(RprVersion::V2), 4, &mut out);
        out.push_str("        </interactionClass>\n");
    }
    out.push_str("      </interactionClass>\n    </interactionClass>\n  </interactions>\n</objectModel>\n");
    out
}

/// As [`test_fom_module`], with the names of the RPR FOM 3.0: the gateway takes a federation execution created
/// with it for one of version 3.0.
pub fn test_fom_module_3() -> String {
    const HEAD: &str = "<sharing>PublishSubscribe</sharing><transportation>HLAbestEffort</transportation>\
                        <order>Receive</order>";
    fn object(class: ObjectClass, out: &mut String) {
        out.push_str(&format!(
            "<objectClass><name>{}</name><sharing>PublishSubscribe</sharing>\n",
            class.short_name()
        ));
        for attribute in attributes_of(RprVersion::V3, class).into_iter().filter(|a| a.class == class) {
            out.push_str(&format!(
                "<attribute><name>{}</name><dataType>HLAopaqueData</dataType>\
                 <updateType>Conditional</updateType><updateCondition>NA</updateCondition>\
                 <ownership>DivestAcquire</ownership>{HEAD}</attribute>\n",
                attribute.name
            ));
        }
        for &child in ObjectClass::all(RprVersion::V3).iter().filter(|c| c.parent() == Some(class)) {
            object(child, out);
        }
        out.push_str("</objectClass>\n");
    }
    // The interaction classes under `path`, of which `classes` are the leaves below it.
    fn interactions(path: &str, classes: &[InteractionClass], out: &mut String) {
        let mut below: Vec<&str> = Vec::new();
        for class in classes {
            let rest = class.name(RprVersion::V3).strip_prefix(path).and_then(|r| r.strip_prefix('.'));
            if let Some(name) = rest.and_then(|rest| rest.split('.').next())
                && !below.contains(&name)
            {
                below.push(name);
            }
        }
        for name in below {
            let path = format!("{path}.{name}");
            out.push_str(&format!("<interactionClass><name>{name}</name>{HEAD}\n"));
            if let Some(leaf) = classes.iter().find(|class| class.name(RprVersion::V3) == path) {
                for parameter in leaf.parameters(RprVersion::V3) {
                    out.push_str(&format!(
                        "<parameter><name>{parameter}</name><dataType>HLAopaqueData</dataType></parameter>\n"
                    ));
                }
            }
            interactions(&path, classes, out);
            out.push_str("</interactionClass>\n");
        }
    }
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!-- The class, attribute and parameter names the microrti-dis-gateway uses on the RPR FOM 3.0, every value\n\
         typed HLAopaqueData. Generated by the gateway for tests and demonstrations; it is not the RPR FOM and holds\n\
         none of its datatypes or text. -->\n\
         <objectModel xmlns=\"http://standards.ieee.org/IEEE1516-2025\"><modelIdentification>\n\
         <name>DIS gateway test module 3</name><type>FOM</type><version>1.0</version>\n\
         <description>RPR FOM 3.0 names with opaque datatypes, for tests of microrti-dis-gateway</description>\n\
         </modelIdentification><objects><objectClass><name>HLAobjectRoot</name>\n",
    );
    for &root in ObjectClass::all(RprVersion::V3).iter().filter(|c| c.parent().is_none()) {
        object(root, &mut out);
    }
    out.push_str("</objectClass></objects><interactions><interactionClass><name>HLAinteractionRoot</name>\n");
    interactions("HLAinteractionRoot", InteractionClass::all(RprVersion::V3), &mut out);
    out.push_str("</interactionClass></interactions></objectModel>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_names_follow_the_hierarchy() {
        assert_eq!(ObjectClass::Aircraft.name(), "HLAobjectRoot.BaseEntity.PhysicalEntity.Platform.Aircraft");
        assert_eq!(ObjectClass::RadioReceiver.name(), "HLAobjectRoot.EmbeddedSystem.RadioReceiver");
        for version in [RprVersion::V2, RprVersion::V3] {
            for class in ObjectClass::all(version) {
                if let Some(parent) = class.parent() {
                    let position = |c| ObjectClass::all(version).iter().position(|x| *x == c);
                    assert!(
                        position(parent).is_some(),
                        "{version}: {parent}, the parent of {class}, is missing"
                    );
                    assert!(
                        position(parent) < position(*class),
                        "{version}: {class} listed before its parent"
                    );
                }
            }
        }
    }

    #[test]
    fn classes_have_their_ancestors_attributes_only() {
        let aircraft = attributes_of(RprVersion::V2, ObjectClass::Aircraft);
        assert!(aircraft.contains(&attr::SPATIAL));
        assert!(aircraft.contains(&Flag::LandingLightsOn.attribute()));
        assert!(!aircraft.contains(&attr::STANCE_CODE));
        assert!(!aircraft.contains(&Flag::FlashLightsOn.attribute()));
        let receiver = attributes_of(RprVersion::V2, ObjectClass::RadioReceiver);
        assert!(receiver.contains(&attr::HOST_ENTITY_IDENTIFIER));
        assert!(receiver.contains(&attr::RECEIVER_RADIO_INDEX));
        assert!(!receiver.contains(&attr::TRANSMITTER_RADIO_INDEX));
        assert!(!receiver.contains(&attr::ENTITY_IDENTIFIER));
    }
}
