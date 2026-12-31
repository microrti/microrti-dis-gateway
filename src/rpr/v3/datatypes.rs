//! The datatypes of the RPR FOM 3.0 whose octets differ from those of the RPR FOM 2.0, as Rust types.
//!
//! The others are those of [`datatypes`](super::super::datatypes): `EntityTypeStruct`,
//! `EntityIdentifierStruct`, `LocationStruct` ([`WorldLocation`](super::super::datatypes::WorldLocation)),
//! the vectors of three floats, `MarkingStruct`, `BeamAntennaStruct`.
//!
//! What changes: an object name is a Unicode string with its count, every array has a count, the position
//! carries the other parameters of dead reckoning, and a radio the parameters of its modulation system.
//!
//! In a variant record the padding after the discriminant depends on the FOM (IEEE 1516.2-2025, 4.14.10.2):
//! a value with an alternative is followed by the padding, even when the alternative is empty; a value
//! without one is alone. Enumerated datatypes are kept as their integer value, listed by the FOM or not.

use microrti_encoding::{
    ByteReader, ByteWriter, Decode, DecoderError, Encode, HLAfloat32BE, HLAinteger32BE, HLAoctet,
    HLAunsignedInteger16BE, HLAunsignedInteger32BE, HLAunsignedInteger64BE, VariableArrayOf,
    hla_fixed_record,
};

use super::super::datatypes::{BeamAntenna, EntityTypeStruct, Spatial, Vector32};

hla_fixed_record! {
    /// `EventIdentifierStruct`: an event count and the object that issued the event.
    #[derive(Default, Eq)]
    pub struct EventIdentifier {
        /// `EventCount`.
        pub count: u16 as HLAunsignedInteger16BE,
        /// `IssuingObjectIdentifier` (`RTIobjectId`): the name of an object instance, or nothing.
        pub issuing_object: String,
    }
}

/// `RadioTypeStruct`: the fields of an entity type, `Subcategory`, `Specific` and `Extra` included.
pub type RadioType = EntityTypeStruct;

hla_fixed_record! {
    /// `ScaledWorldOrientationQuaternionStruct`.
    #[derive(Copy, Default)]
    pub struct ScaledQuaternion {
        /// `Scaled0`: the first component, scaled to 16 bits as in DIS.
        pub scaled_0: u16 as HLAunsignedInteger16BE,
        /// `X`.
        pub x: f32 as HLAfloat32BE,
        /// `Y`.
        pub y: f32 as HLAfloat32BE,
        /// `Z`.
        pub z: f32 as HLAfloat32BE,
    }
}

/// `DeadReckoningParametersVariantStruct`: what DIS puts in the other parameters of dead reckoning.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum OtherParameters {
    /// 0: nothing.
    #[default]
    None,
    /// 1, `LocalEulerAnglesStruct`: yaw, pitch and roll, radians.
    LocalEulerAngles(Vector32),
    /// 2: the orientation in the world as a quaternion.
    WorldQuaternion(ScaledQuaternion),
    /// Another value: the discriminant alone.
    Other(u8),
}

impl Encode for OtherParameters {
    const OCTET_BOUNDARY: usize = 4;

    fn encode(&self, writer: &mut ByteWriter<'_>) {
        writer.align(Self::OCTET_BOUNDARY);
        match self {
            OtherParameters::None => {
                writer.put_u8(0);
                writer.align(Self::OCTET_BOUNDARY);
            }
            OtherParameters::LocalEulerAngles(angles) => {
                writer.put_u8(1);
                angles.encode(writer);
            }
            OtherParameters::WorldQuaternion(quaternion) => {
                writer.put_u8(2);
                quaternion.encode(writer);
            }
            OtherParameters::Other(kind) => writer.put_u8(*kind),
        }
    }
}

impl Decode for OtherParameters {
    fn decode(reader: &mut ByteReader<'_>) -> Result<Self, DecoderError> {
        reader.align(Self::OCTET_BOUNDARY)?;
        Ok(match reader.read_u8()? {
            0 => {
                reader.align(Self::OCTET_BOUNDARY)?;
                OtherParameters::None
            }
            1 => OtherParameters::LocalEulerAngles(Vector32::decode(reader)?),
            2 => OtherParameters::WorldQuaternion(ScaledQuaternion::decode(reader)?),
            other => OtherParameters::Other(other),
        })
    }
}

/// `SpatialVariantStruct`: the fields of the RPR FOM 2.0, then the other parameters of dead reckoning.
///
/// An algorithm without an alternative (0, 10 and the numbers the FOM does not list) is the discriminant
/// alone: [`Spatial::has_location`] is then false.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SpatialVariant {
    /// Everything but `OtherParameters`.
    pub motion: Spatial,
    /// `OtherParameters`.
    pub other: OtherParameters,
}

impl Encode for SpatialVariant {
    const OCTET_BOUNDARY: usize = <Spatial as Encode>::OCTET_BOUNDARY;

    fn encode(&self, writer: &mut ByteWriter<'_>) {
        self.motion.encode(writer);
        if self.motion.has_location() {
            self.other.encode(writer);
        }
    }
}

impl Decode for SpatialVariant {
    fn decode(reader: &mut ByteReader<'_>) -> Result<Self, DecoderError> {
        let motion = Spatial::decode(reader)?;
        let other =
            if motion.has_location() { OtherParameters::decode(reader)? } else { OtherParameters::default() };
        Ok(SpatialVariant { motion, other })
    }
}

/// `RFModulationTypeVariantStruct`: the DIS major modulation and its detail.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ModulationType {
    /// `MajorModulationType`.
    pub major: u16,
    /// The detail, for the major modulations the FOM lists (0 to 8); others carry none.
    pub detail: u16,
}

impl ModulationType {
    fn has_detail(major: u16) -> bool {
        major <= 8
    }
}

impl Encode for ModulationType {
    const OCTET_BOUNDARY: usize = 2;

    fn encode(&self, writer: &mut ByteWriter<'_>) {
        HLAunsignedInteger16BE(self.major).encode(writer);
        if Self::has_detail(self.major) {
            HLAunsignedInteger16BE(self.detail).encode(writer);
        }
    }
}

impl Decode for ModulationType {
    fn decode(reader: &mut ByteReader<'_>) -> Result<Self, DecoderError> {
        let major = HLAunsignedInteger16BE::decode(reader)?.0;
        let detail = if Self::has_detail(major) { HLAunsignedInteger16BE::decode(reader)?.0 } else { 0 };
        Ok(ModulationType { major, detail })
    }
}

hla_fixed_record! {
    /// `CCTTSINCGARSModulationStruct`.
    #[derive(Copy, Default, Eq)]
    pub struct CcttSincgars {
        /// `FHNetID`.
        pub net_id: u16 as HLAunsignedInteger16BE,
        /// `HopSetID`.
        pub hop_set_id: u16 as HLAunsignedInteger16BE,
        /// `LockoutSetID`.
        pub lockout_set_id: u16 as HLAunsignedInteger16BE,
        /// `StartOfMessage`.
        pub start_of_message: u8 as HLAoctet,
        /// `ClearChannel`.
        pub clear_channel: u8 as HLAoctet,
        /// `FHSynchronizationTimeOffset`, seconds.
        pub synchronization_time_offset: i32 as HLAinteger32BE,
        /// `TransmissionSecurityKey`.
        pub transmission_security_key: u16 as HLAunsignedInteger16BE,
    }
}

hla_fixed_record! {
    /// `NETIDStruct`: a HAVE QUICK net.
    #[derive(Copy, Default, Eq)]
    pub struct NetId {
        /// `NetNumber`.
        pub number: u16 as HLAunsignedInteger16BE,
        /// `FrequencyTable`.
        pub frequency_table: u8 as HLAoctet,
        /// `Mode`.
        pub mode: u8 as HLAoctet,
    }
}

hla_fixed_record! {
    /// `BasicHAVEQUICKModulationStruct`.
    #[derive(Copy, Default, Eq)]
    pub struct BasicHaveQuick {
        /// `NETID`.
        pub net: NetId,
        /// `MWODIndex`.
        pub word_of_day_index: u16 as HLAunsignedInteger16BE,
        /// `TimeOfDay`.
        pub time_of_day: u32 as HLAunsignedInteger32BE,
    }
}

/// `RFModulationSystemParametersVariantStruct`: the modulation system (the DIS radio system) and its
/// parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModulationSystem {
    /// A system whose parameters the FOM does not carry; 1, generic radio or simple intercom, is among
    /// them. The four systems below, given this way, are written with parameters all zero.
    Plain(u16),
    /// 2, HAVE QUICK I.
    HaveQuick1(BasicHaveQuick),
    /// 3, HAVE QUICK II.
    HaveQuick2(BasicHaveQuick),
    /// 4, SATURN.
    Saturn(BasicHaveQuick),
    /// 6, CCTT SINCGARS.
    CcttSincgars(CcttSincgars),
}

impl Default for ModulationSystem {
    fn default() -> Self {
        ModulationSystem::Plain(0)
    }
}

impl ModulationSystem {
    const GENERIC: u16 = 1;
    const HAVE_QUICK_1: u16 = 2;
    const HAVE_QUICK_2: u16 = 3;
    const SATURN: u16 = 4;
    const CCTT_SINCGARS: u16 = 6;

    /// The discriminant, `TransmitterModulationTypeSystemEnum16`.
    pub fn number(&self) -> u16 {
        match self {
            ModulationSystem::Plain(system) => *system,
            ModulationSystem::HaveQuick1(_) => Self::HAVE_QUICK_1,
            ModulationSystem::HaveQuick2(_) => Self::HAVE_QUICK_2,
            ModulationSystem::Saturn(_) => Self::SATURN,
            ModulationSystem::CcttSincgars(_) => Self::CCTT_SINCGARS,
        }
    }
}

impl Encode for ModulationSystem {
    const OCTET_BOUNDARY: usize = 4;

    fn encode(&self, writer: &mut ByteWriter<'_>) {
        writer.align(Self::OCTET_BOUNDARY);
        HLAunsignedInteger16BE(self.number()).encode(writer);
        match self {
            ModulationSystem::HaveQuick1(net)
            | ModulationSystem::HaveQuick2(net)
            | ModulationSystem::Saturn(net) => {
                writer.align(Self::OCTET_BOUNDARY);
                net.encode(writer);
            }
            ModulationSystem::CcttSincgars(parameters) => {
                writer.align(Self::OCTET_BOUNDARY);
                parameters.encode(writer);
            }
            ModulationSystem::Plain(Self::GENERIC) => writer.align(Self::OCTET_BOUNDARY),
            ModulationSystem::Plain(Self::HAVE_QUICK_1 | Self::HAVE_QUICK_2 | Self::SATURN) => {
                writer.align(Self::OCTET_BOUNDARY);
                BasicHaveQuick::default().encode(writer);
            }
            ModulationSystem::Plain(Self::CCTT_SINCGARS) => {
                writer.align(Self::OCTET_BOUNDARY);
                CcttSincgars::default().encode(writer);
            }
            ModulationSystem::Plain(_) => {}
        }
    }
}

impl Decode for ModulationSystem {
    fn decode(reader: &mut ByteReader<'_>) -> Result<Self, DecoderError> {
        reader.align(Self::OCTET_BOUNDARY)?;
        let system = HLAunsignedInteger16BE::decode(reader)?.0;
        if matches!(system, Self::GENERIC..=Self::SATURN | Self::CCTT_SINCGARS) {
            reader.align(Self::OCTET_BOUNDARY)?;
        }
        Ok(match system {
            Self::HAVE_QUICK_1 => ModulationSystem::HaveQuick1(BasicHaveQuick::decode(reader)?),
            Self::HAVE_QUICK_2 => ModulationSystem::HaveQuick2(BasicHaveQuick::decode(reader)?),
            Self::SATURN => ModulationSystem::Saturn(BasicHaveQuick::decode(reader)?),
            Self::CCTT_SINCGARS => ModulationSystem::CcttSincgars(CcttSincgars::decode(reader)?),
            system => ModulationSystem::Plain(system),
        })
    }
}

hla_fixed_record! {
    /// `HighFidelityHAVEQUICKStruct`, an element of the attribute `HighFidelityHAVEQUICKData`.
    #[derive(Copy, Default, Eq)]
    pub struct HighFidelityHaveQuick {
        /// `NETID`.
        pub net: NetId,
        /// `TODTransmitIndicator`.
        pub time_of_day_transmitted: u8 as HLAoctet,
        /// `TODDelta`, hundreds of microseconds.
        pub time_of_day_delta: i32 as HLAinteger32BE,
        /// `WOD1`.
        pub word_1: u32 as HLAunsignedInteger32BE,
        /// `WOD2`.
        pub word_2: u32 as HLAunsignedInteger32BE,
        /// `WOD3`.
        pub word_3: u32 as HLAunsignedInteger32BE,
        /// `WOD4`.
        pub word_4: u32 as HLAunsignedInteger32BE,
        /// `WOD5`.
        pub word_5: u32 as HLAunsignedInteger32BE,
        /// `WOD6`.
        pub word_6: u32 as HLAunsignedInteger32BE,
    }
}

/// `AntennaPatternVariantStruct`: one pattern, where the RPR FOM 2.0 has an array.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum AntennaPattern {
    /// 0, isotropic (spherical radiation).
    #[default]
    Isotropic,
    /// 1, a beam.
    Beam(BeamAntenna),
    /// Another pattern type, whose parameters the FOM does not carry; 0 and 1, given this way, are written as
    /// the variants above (a beam all zero).
    Other(u16),
}

impl Encode for AntennaPattern {
    const OCTET_BOUNDARY: usize = 4;

    fn encode(&self, writer: &mut ByteWriter<'_>) {
        writer.align(Self::OCTET_BOUNDARY);
        match self {
            AntennaPattern::Isotropic | AntennaPattern::Other(0) => {
                HLAunsignedInteger16BE(0).encode(writer);
                writer.align(Self::OCTET_BOUNDARY);
            }
            AntennaPattern::Beam(beam) => {
                HLAunsignedInteger16BE(1).encode(writer);
                beam.encode(writer);
            }
            AntennaPattern::Other(1) => AntennaPattern::Beam(BeamAntenna::default()).encode(writer),
            AntennaPattern::Other(kind) => HLAunsignedInteger16BE(*kind).encode(writer),
        }
    }
}

impl Decode for AntennaPattern {
    fn decode(reader: &mut ByteReader<'_>) -> Result<Self, DecoderError> {
        reader.align(Self::OCTET_BOUNDARY)?;
        Ok(match HLAunsignedInteger16BE::decode(reader)?.0 {
            0 => {
                reader.align(Self::OCTET_BOUNDARY)?;
                AntennaPattern::Isotropic
            }
            1 => AntennaPattern::Beam(BeamAntenna::decode(reader)?),
            other => AntennaPattern::Other(other),
        })
    }
}

hla_fixed_record! {
    /// `AudioDataTypeStruct`: the content of an `EncodedAudioRadioSignal`.
    #[derive(Default, Eq)]
    pub struct AudioData {
        /// `StreamTag`: ties the audio to its transmitters.
        pub stream_tag: u64 as HLAunsignedInteger64BE,
        /// `EncodingType`, 16 bits here and 32 in the RPR FOM 2.0.
        pub encoding_type: u16 as HLAunsignedInteger16BE,
        /// `SampleRate`, samples per second.
        pub sample_rate: u32 as HLAunsignedInteger32BE,
        /// `DataLength`, bits.
        pub data_length: u16 as HLAunsignedInteger16BE,
        /// `SampleCount`.
        pub sample_count: u32 as HLAunsignedInteger32BE,
        /// `Data` (`SignalDataArray`).
        pub data: Vec<u8> as VariableArrayOf<HLAoctet>,
    }
}
