//! Radios in the RPR FOM 3.0 (SISO-STD-001-2025, 7.10): the attributes of `RadioTransmitter` and
//! `RadioReceiver` as typed views, and the signals, which differ from those of version 2.0 by three encodings: the
//! object instance names they give are `HLAunicodeString`, their data is an array that says its length, and the
//! encoding type of encoded audio has 16 bits.

use microrti_encoding::{
    Decode, Encode, HLAfloat32BE, HLAoctet, HLAunsignedInteger16BE, HLAunsignedInteger64BE,
};

use super::super::datatypes::{EntityIdentifier, EntityTypeStruct, Vector32, WorldLocation};
use super::super::encoding::RtiObjectId;
use super::super::entity::{AttributeIssue, AttributeValues, put, take};
use super::super::names::{AttributeName, InteractionClass, ObjectClass, attr as common};
use super::super::radio::RadioSignal;
use super::super::warfare::{ParameterIssue, ParameterReader, ParameterValues, put as put_parameter};
use super::datatypes::{AntennaPattern, AudioData, HighFidelityHaveQuick, ModulationSystem, ModulationType};
use super::names::attr;

/// The attributes of a `RadioTransmitter`, each present or not.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TransmitterAttributes {
    /// `EntityIdentifier` of the host entity.
    pub host_entity: Option<EntityIdentifier>,
    /// `HostObjectIdentifier`, empty for an unattached radio.
    pub host_object: Option<String>,
    /// `RelativePosition` on the host.
    pub relative_position: Option<Vector32>,
    /// `AntennaPatternData`.
    pub antenna_pattern: Option<AntennaPattern>,
    /// `CryptographicMode` (0 baseband, 1 diphase).
    pub cryptographic_mode: Option<u8>,
    /// `CryptoSystem`.
    pub crypto_system: Option<u16>,
    /// `EncryptionKeyIdentifier`.
    pub encryption_key: Option<u16>,
    /// `Frequency`, hertz.
    pub frequency: Option<u64>,
    /// `FrequencyBandwidth`, hertz.
    pub bandwidth: Option<f32>,
    /// `FrequencyHopInUse`.
    pub frequency_hop: Option<bool>,
    /// `HighFidelityHAVEQUICKData`.
    pub high_fidelity: Option<Vec<HighFidelityHaveQuick>>,
    /// `Power`, decibel-milliwatts.
    pub power: Option<f32>,
    /// `PseudoNoiseInUse`.
    pub pseudo_noise: Option<bool>,
    /// `RadioAttachedIndicator` (0 no statement, 1 unattached, 2 attached).
    pub attached: Option<u8>,
    /// `RadioIndex`.
    pub radio_index: Option<u16>,
    /// `RadioInputSource`.
    pub input_source: Option<u8>,
    /// `RadioSystemType`.
    pub radio_type: Option<EntityTypeStruct>,
    /// `RFModulationSystemParameters`.
    pub modulation_system: Option<ModulationSystem>,
    /// `RFModulationType`.
    pub modulation: Option<ModulationType>,
    /// `StreamTag`.
    pub stream_tag: Option<u64>,
    /// `TimeHopInUse`.
    pub time_hop: Option<bool>,
    /// `TransmitterOperationalStatus` (0 off, 1 on, 2 transmitting).
    pub status: Option<u8>,
    /// `WorldLocation` of the antenna.
    pub world_location: Option<WorldLocation>,
}

/// The attributes of a `RadioReceiver`, each present or not.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReceiverAttributes {
    /// `EntityIdentifier` of the host entity.
    pub host_entity: Option<EntityIdentifier>,
    /// `HostObjectIdentifier`, empty for an unattached radio.
    pub host_object: Option<String>,
    /// `RelativePosition` on the host.
    pub relative_position: Option<Vector32>,
    /// `RadioAttachedIndicator`.
    pub attached: Option<u8>,
    /// `RadioIndex`.
    pub radio_index: Option<u16>,
    /// `ReceivedPower`, decibel-milliwatts.
    pub received_power: Option<f32>,
    /// `ReceivedTransmitterIdentifier`: the transmitter heard.
    pub transmitter: Option<String>,
    /// `ReceiverOperationalStatus` (0 off, 1 on, 2 receiving).
    pub status: Option<u16>,
}

fn set<T: Encode>(
    values: &mut AttributeValues,
    class: ObjectClass,
    attribute: AttributeName,
    value: Option<T>,
) {
    put(values, class, attribute, value.as_ref());
}

fn flag(on: bool) -> HLAoctet {
    HLAoctet(u8::from(on))
}

fn octet(values: &AttributeValues, attribute: AttributeName, issues: &mut Vec<AttributeIssue>) -> Option<u8> {
    take::<HLAoctet>(values, attribute, issues).map(|value| value.0)
}

fn unsigned(
    values: &AttributeValues,
    attribute: AttributeName,
    issues: &mut Vec<AttributeIssue>,
) -> Option<u16> {
    take::<HLAunsignedInteger16BE>(values, attribute, issues).map(|value| value.0)
}

fn float(
    values: &AttributeValues,
    attribute: AttributeName,
    issues: &mut Vec<AttributeIssue>,
) -> Option<f32> {
    take::<HLAfloat32BE>(values, attribute, issues).map(|value| value.0)
}

fn value<T: Decode>(
    values: &AttributeValues,
    attribute: AttributeName,
    issues: &mut Vec<AttributeIssue>,
) -> Option<T> {
    take(values, attribute, issues)
}

impl TransmitterAttributes {
    /// The octets of the attributes present.
    pub fn encode(&self) -> AttributeValues {
        let class = ObjectClass::RadioTransmitter;
        let mut v = AttributeValues::new();
        let u16_of = HLAunsignedInteger16BE;
        set(&mut v, class, common::HOST_ENTITY_IDENTIFIER, self.host_entity);
        set(&mut v, class, common::HOST_OBJECT_IDENTIFIER, self.host_object.clone());
        set(&mut v, class, common::RELATIVE_POSITION, self.relative_position);
        set(&mut v, class, common::ANTENNA_PATTERN_DATA, self.antenna_pattern);
        set(&mut v, class, common::CRYPTOGRAPHIC_MODE, self.cryptographic_mode.map(HLAoctet));
        set(&mut v, class, common::CRYPTO_SYSTEM, self.crypto_system.map(u16_of));
        set(&mut v, class, common::ENCRYPTION_KEY_IDENTIFIER, self.encryption_key.map(u16_of));
        set(&mut v, class, common::FREQUENCY, self.frequency.map(HLAunsignedInteger64BE));
        set(&mut v, class, common::FREQUENCY_BANDWIDTH, self.bandwidth.map(HLAfloat32BE));
        set(&mut v, class, attr::FREQUENCY_HOP_IN_USE, self.frequency_hop.map(flag));
        set(&mut v, class, attr::HIGH_FIDELITY_HAVE_QUICK_DATA, self.high_fidelity.clone());
        set(&mut v, class, attr::POWER, self.power.map(HLAfloat32BE));
        set(&mut v, class, attr::PSEUDO_NOISE_IN_USE, self.pseudo_noise.map(flag));
        set(&mut v, class, attr::TRANSMITTER_ATTACHED_INDICATOR, self.attached.map(HLAoctet));
        set(&mut v, class, common::TRANSMITTER_RADIO_INDEX, self.radio_index.map(u16_of));
        set(&mut v, class, common::RADIO_INPUT_SOURCE, self.input_source.map(HLAoctet));
        set(&mut v, class, common::RADIO_SYSTEM_TYPE, self.radio_type);
        set(&mut v, class, attr::RF_MODULATION_SYSTEM_PARAMETERS, self.modulation_system);
        set(&mut v, class, common::RF_MODULATION_TYPE, self.modulation);
        set(&mut v, class, common::STREAM_TAG, self.stream_tag.map(HLAunsignedInteger64BE));
        set(&mut v, class, common::TIME_HOP_IN_USE, self.time_hop.map(flag));
        set(&mut v, class, common::TRANSMITTER_OPERATIONAL_STATUS, self.status.map(HLAoctet));
        set(&mut v, class, common::TRANSMITTER_WORLD_LOCATION, self.world_location);
        v
    }

    /// The attributes `values` holds, and the values that could not be read.
    pub fn decode(values: &AttributeValues) -> (TransmitterAttributes, Vec<AttributeIssue>) {
        let mut i = Vec::new();
        let v = values;
        let attributes = TransmitterAttributes {
            host_entity: value(v, common::HOST_ENTITY_IDENTIFIER, &mut i),
            host_object: value(v, common::HOST_OBJECT_IDENTIFIER, &mut i),
            relative_position: value(v, common::RELATIVE_POSITION, &mut i),
            antenna_pattern: value(v, common::ANTENNA_PATTERN_DATA, &mut i),
            cryptographic_mode: octet(v, common::CRYPTOGRAPHIC_MODE, &mut i),
            crypto_system: unsigned(v, common::CRYPTO_SYSTEM, &mut i),
            encryption_key: unsigned(v, common::ENCRYPTION_KEY_IDENTIFIER, &mut i),
            frequency: value::<HLAunsignedInteger64BE>(v, common::FREQUENCY, &mut i).map(|x| x.0),
            bandwidth: float(v, common::FREQUENCY_BANDWIDTH, &mut i),
            frequency_hop: octet(v, attr::FREQUENCY_HOP_IN_USE, &mut i).map(|x| x != 0),
            high_fidelity: value(v, attr::HIGH_FIDELITY_HAVE_QUICK_DATA, &mut i),
            power: float(v, attr::POWER, &mut i),
            pseudo_noise: octet(v, attr::PSEUDO_NOISE_IN_USE, &mut i).map(|x| x != 0),
            attached: octet(v, attr::TRANSMITTER_ATTACHED_INDICATOR, &mut i),
            radio_index: unsigned(v, common::TRANSMITTER_RADIO_INDEX, &mut i),
            input_source: octet(v, common::RADIO_INPUT_SOURCE, &mut i),
            radio_type: value(v, common::RADIO_SYSTEM_TYPE, &mut i),
            modulation_system: value(v, attr::RF_MODULATION_SYSTEM_PARAMETERS, &mut i),
            modulation: value(v, common::RF_MODULATION_TYPE, &mut i),
            stream_tag: value::<HLAunsignedInteger64BE>(v, common::STREAM_TAG, &mut i).map(|x| x.0),
            time_hop: octet(v, common::TIME_HOP_IN_USE, &mut i).map(|x| x != 0),
            status: octet(v, common::TRANSMITTER_OPERATIONAL_STATUS, &mut i),
            world_location: value(v, common::TRANSMITTER_WORLD_LOCATION, &mut i),
        };
        (attributes, i)
    }
}

impl ReceiverAttributes {
    /// The octets of the attributes present.
    pub fn encode(&self) -> AttributeValues {
        let class = ObjectClass::RadioReceiver;
        let mut v = AttributeValues::new();
        set(&mut v, class, common::HOST_ENTITY_IDENTIFIER, self.host_entity);
        set(&mut v, class, common::HOST_OBJECT_IDENTIFIER, self.host_object.clone());
        set(&mut v, class, common::RELATIVE_POSITION, self.relative_position);
        set(&mut v, class, attr::RECEIVER_ATTACHED_INDICATOR, self.attached.map(HLAoctet));
        set(&mut v, class, common::RECEIVER_RADIO_INDEX, self.radio_index.map(HLAunsignedInteger16BE));
        set(&mut v, class, common::RECEIVED_POWER, self.received_power.map(HLAfloat32BE));
        set(&mut v, class, common::RECEIVED_TRANSMITTER_IDENTIFIER, self.transmitter.clone());
        set(&mut v, class, common::RECEIVER_OPERATIONAL_STATUS, self.status.map(HLAunsignedInteger16BE));
        v
    }

    /// The attributes `values` holds, and the values that could not be read.
    pub fn decode(values: &AttributeValues) -> (ReceiverAttributes, Vec<AttributeIssue>) {
        let mut i = Vec::new();
        let v = values;
        let attributes = ReceiverAttributes {
            host_entity: value(v, common::HOST_ENTITY_IDENTIFIER, &mut i),
            host_object: value(v, common::HOST_OBJECT_IDENTIFIER, &mut i),
            relative_position: value(v, common::RELATIVE_POSITION, &mut i),
            attached: octet(v, attr::RECEIVER_ATTACHED_INDICATOR, &mut i),
            radio_index: unsigned(v, common::RECEIVER_RADIO_INDEX, &mut i),
            received_power: float(v, common::RECEIVED_POWER, &mut i),
            transmitter: value(v, common::RECEIVED_TRANSMITTER_IDENTIFIER, &mut i),
            status: unsigned(v, common::RECEIVER_OPERATIONAL_STATUS, &mut i),
        };
        (attributes, i)
    }
}

/// The transmitter that a signal other than encoded audio names.
const HOST_RADIO: &str = "HostRadioIndex";
/// The data of a raw binary or application specific signal.
const DATA: &str = "SignalData";

/// The parameter values of a signal. Its encoded audio has an encoding type of 16 bits: DIS gives it 14, and a
/// larger one of version 2.0 is cut to the field.
pub fn signal_values(signal: &RadioSignal) -> ParameterValues {
    let audio = match signal {
        RadioSignal::EncodedAudio(audio) => audio,
        RadioSignal::RawBinary(binary) | RadioSignal::ApplicationSpecific(binary, _) => {
            let mut values = named(signal, &binary.transmitter);
            let data: Vec<HLAoctet> = binary.data.iter().copied().map(HLAoctet).collect();
            put_parameter(&mut values, DATA, &data);
            return values;
        }
        RadioSignal::DatabaseIndex(index) => return named(signal, &index.transmitter),
    };
    let audio = AudioData {
        stream_tag: audio.stream_tag,
        encoding_type: u16::try_from(audio.encoding_type).unwrap_or(u16::MAX),
        sample_rate: audio.sample_rate,
        data_length: audio.data_length,
        sample_count: audio.sample_count,
        data: audio.data.0.clone(),
    };
    let mut values = ParameterValues::new();
    put_parameter(&mut values, "AudioData", &audio);
    values
}

/// The values of version 2.0 with the name of the transmitter as version 3.0 writes it.
fn named(signal: &RadioSignal, transmitter: &RtiObjectId) -> ParameterValues {
    let mut values = signal.encode();
    put_parameter(&mut values, HOST_RADIO, &transmitter.as_str().to_owned());
    values
}

/// The signal of a received interaction of `class`, and the values that could not be read.
pub fn signal_of(
    class: InteractionClass,
    values: &ParameterValues,
) -> Option<(RadioSignal, Vec<ParameterIssue>)> {
    let mut reader = ParameterReader::new(values);
    if class != InteractionClass::EncodedAudioRadioSignal {
        // The rest is read as in version 2.0, the name and the data apart.
        let name = reader.or_default::<String>(HOST_RADIO);
        let binary = matches!(
            class,
            InteractionClass::RawBinaryRadioSignal | InteractionClass::ApplicationSpecificRadioSignal
        );
        let data = binary.then(|| reader.get::<Vec<HLAoctet>>(DATA)).flatten().unwrap_or_default();
        let mut others = values.clone();
        others.remove(HOST_RADIO);
        others.remove(DATA);
        let (mut signal, mut issues) = RadioSignal::decode(class, &others)?;
        issues.append(&mut reader.issues);
        match &mut signal {
            RadioSignal::EncodedAudio(_) => {}
            RadioSignal::RawBinary(binary) | RadioSignal::ApplicationSpecific(binary, _) => {
                binary.transmitter = RtiObjectId::new(&name);
                binary.data = data.iter().map(|octet| octet.0).collect();
            }
            RadioSignal::DatabaseIndex(index) => index.transmitter = RtiObjectId::new(&name),
        }
        return Some((signal, issues));
    }
    let audio: AudioData = reader.or_default("AudioData");
    let audio = super::super::datatypes::AudioData {
        stream_tag: audio.stream_tag,
        encoding_type: u32::from(audio.encoding_type),
        sample_rate: audio.sample_rate,
        data_length: audio.data_length,
        sample_count: audio.sample_count,
        data: super::super::datatypes::LengthlessOctets(audio.data),
    };
    Some((RadioSignal::EncodedAudio(audio), reader.issues))
}
