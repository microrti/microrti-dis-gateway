//! Radios to the RPR FOM 3.0 and back (SISO-STD-001-2025, 7.10 and 9.6).
//!
//! The layouts read in DIS octets are those of the Basic HAVE QUICK and CCTT SINCGARS modulation parameters and of
//! the High Fidelity HAVE QUICK variable record (type 3000), in the annex of IEEE 1278.1-2012 on radio systems. What
//! has no place in the Communication module is lost, and returned as [`Loss`].
//!
//! The CCTT SINCGARS record moved its clear channel field in DIS 7, after the start of message; a PDU of an earlier
//! version has it after the key, the layout of Wireshark and open-dis (no text of those versions was read). The
//! version of each PDU says which.

use crate::rpr::datatypes::EntityTypeStruct;
use crate::rpr::radio::RadioSignal;
use crate::rpr::v3::datatypes::{
    AntennaPattern, BasicHaveQuick, CcttSincgars, HighFidelityHaveQuick, ModulationSystem,
    ModulationType as FomModulation, NetId,
};
use crate::rpr::v3::radio::{ReceiverAttributes, TransmitterAttributes};

use super::super::super::pdu::{
    ModulationType, RadioType, Receiver, Signal, Transmitter, TransmitterParameter,
};
use super::super::super::wire::{EntityId, Reader, WireError, Writer};
use super::super::{beam_from_dis, beam_to_dis, stream_tag};
use super::{LVC_MASK, LVC_SHIFT, Loss};

/// The radio attached indicator, in the PDU status of the three radio PDUs.
const ATTACHED_SHIFT: u8 = 4;
const UNATTACHED: u8 = 1;
const ATTACHED: u8 = 2;

/// The spread spectrum bits: frequency hopping, pseudo noise, time hopping.
const FREQUENCY_HOP: u16 = 1;
const PSEUDO_NOISE: u16 = 2;
const TIME_HOP: u16 = 4;

/// The last major modulation for which the FOM has a detail.
const LAST_DETAILED_MODULATION: u16 = 8;

/// The variable transmitter parameter record of High Fidelity HAVE QUICK, and the octets after its type and length.
const HIGH_FIDELITY: u32 = 3000;
const HIGH_FIDELITY_LEN: usize = 34;

/// Length of the modulation parameters of the two layouts.
const PARAMETERS_LEN: usize = 16;

fn lvc(status: u8) -> Option<Loss> {
    ((status >> LVC_SHIFT) & LVC_MASK != 0).then_some(Loss::RadioLvc)
}

/// The radio attached indicator of a status, 0 for the value DIS does not define.
fn attached(status: u8) -> (u8, Option<Loss>) {
    let indicator = (status >> ATTACHED_SHIFT) & 0b11;
    if indicator > ATTACHED { (0, Some(Loss::AttachedIndicator)) } else { (indicator, None) }
}

fn attached_status(indicator: Option<u8>) -> u8 {
    let indicator = indicator.unwrap_or(0);
    if indicator > ATTACHED { 0 } else { indicator << ATTACHED_SHIFT }
}

fn net_id(reader: &mut Reader<'_>) -> Result<NetId, WireError> {
    // Net number in bits 0 to 9, frequency table in bits 10 and 11, mode in bits 12 and 13.
    let record = reader.u16()?;
    let [_, low] = (record >> 10 & 0b11).to_be_bytes();
    let [_, mode] = (record >> 12 & 0b11).to_be_bytes();
    Ok(NetId { number: record & 0x3FF, frequency_table: low, mode })
}

fn write_net_id(net: &NetId, writer: &mut Writer) {
    let table = u16::from(net.frequency_table & 0b11);
    let mode = u16::from(net.mode & 0b11);
    writer.u16((net.number & 0x3FF) | table << 10 | mode << 12);
}

fn basic_have_quick(octets: &[u8]) -> Result<BasicHaveQuick, WireError> {
    let mut reader = Reader::new(octets);
    let net = net_id(&mut reader)?;
    let word_of_day_index = reader.u16()?;
    reader.skip(4)?;
    Ok(BasicHaveQuick { net, word_of_day_index, time_of_day: reader.u32()? })
}

/// The CCTT SINCGARS parameters of a PDU of this DIS version.
fn cctt_sincgars(octets: &[u8], version: u8) -> Result<CcttSincgars, WireError> {
    let mut reader = Reader::new(octets);
    let net_id = reader.u16()?;
    let hop_set_id = reader.u16()?;
    let lockout_set_id = reader.u16()?;
    let start_of_message = reader.u8()?;
    // The clear channel in DIS 7, reserved before.
    let second = reader.u8()?;
    let synchronization_time_offset = i32::from_be_bytes(reader.u32()?.to_be_bytes());
    let transmission_security_key = reader.u16()?;
    let clear_channel = if version >= 7 { second } else { reader.u8()? };
    Ok(CcttSincgars {
        net_id,
        hop_set_id,
        lockout_set_id,
        start_of_message,
        clear_channel,
        synchronization_time_offset,
        transmission_security_key,
    })
}

/// The modulation system of a radio system and its parameters; parameters of another length are all zero.
fn modulation_system(system: u16, parameters: &[u8], version: u8) -> ModulationSystem {
    let parameters = if parameters.len() == PARAMETERS_LEN { parameters } else { &[] };
    let basic = || basic_have_quick(parameters).unwrap_or_default();
    match system {
        2 => ModulationSystem::HaveQuick1(basic()),
        3 => ModulationSystem::HaveQuick2(basic()),
        4 => ModulationSystem::Saturn(basic()),
        6 => ModulationSystem::CcttSincgars(cctt_sincgars(parameters, version).unwrap_or_default()),
        system => ModulationSystem::Plain(system),
    }
}

/// The DIS modulation parameters of a system in this DIS version: none when the system has none here, or all of
/// them are zero.
fn modulation_parameters(system: &ModulationSystem, version: u8) -> Vec<u8> {
    let mut writer = Writer::with_capacity(PARAMETERS_LEN);
    match system {
        ModulationSystem::HaveQuick1(p) | ModulationSystem::HaveQuick2(p) | ModulationSystem::Saturn(p)
            if *p != BasicHaveQuick::default() =>
        {
            write_net_id(&p.net, &mut writer);
            writer.u16(p.word_of_day_index);
            writer.zeros(4);
            writer.u32(p.time_of_day);
            writer.zeros(4);
        }
        ModulationSystem::CcttSincgars(p) if *p != CcttSincgars::default() => {
            writer.u16(p.net_id);
            writer.u16(p.hop_set_id);
            writer.u16(p.lockout_set_id);
            writer.u8(p.start_of_message);
            writer.u8(if version >= 7 { p.clear_channel } else { 0 });
            writer.u32(u32::from_be_bytes(p.synchronization_time_offset.to_be_bytes()));
            writer.u16(p.transmission_security_key);
            if version >= 7 {
                writer.zeros(2);
            } else {
                writer.u8(p.clear_channel);
                writer.zeros(1);
            }
        }
        _ => {}
    }
    writer.into_bytes()
}

fn high_fidelity(octets: &[u8]) -> Result<HighFidelityHaveQuick, WireError> {
    let mut reader = Reader::new(octets);
    reader.skip(2)?;
    let net = net_id(&mut reader)?;
    let time_of_day_transmitted = reader.u8()?;
    reader.skip(1)?;
    let time_of_day_delta = i32::from_be_bytes(reader.u32()?.to_be_bytes());
    Ok(HighFidelityHaveQuick {
        net,
        time_of_day_transmitted,
        time_of_day_delta,
        word_1: reader.u32()?,
        word_2: reader.u32()?,
        word_3: reader.u32()?,
        word_4: reader.u32()?,
        word_5: reader.u32()?,
        word_6: reader.u32()?,
    })
}

fn high_fidelity_record(data: &HighFidelityHaveQuick) -> TransmitterParameter {
    let mut writer = Writer::with_capacity(HIGH_FIDELITY_LEN);
    writer.zeros(2);
    write_net_id(&data.net, &mut writer);
    writer.u8(data.time_of_day_transmitted);
    writer.zeros(1);
    writer.u32(u32::from_be_bytes(data.time_of_day_delta.to_be_bytes()));
    for word in [data.word_1, data.word_2, data.word_3, data.word_4, data.word_5, data.word_6] {
        writer.u32(word);
    }
    TransmitterParameter { record_type: HIGH_FIDELITY, data: writer.into_bytes() }
}

/// The antenna pattern of the DIS type and parameters.
fn antenna_pattern(kind: u16, parameters: &[u8]) -> AntennaPattern {
    match kind {
        0 => AntennaPattern::Isotropic,
        1 => AntennaPattern::Beam(beam_from_dis(parameters).unwrap_or_default()),
        other => AntennaPattern::Other(other),
    }
}

/// The DIS antenna pattern type and parameters of a pattern.
fn antenna_pattern_to_dis(pattern: &AntennaPattern) -> (u16, Vec<u8>) {
    match pattern {
        AntennaPattern::Isotropic => (0, Vec::new()),
        AntennaPattern::Beam(beam) => (1, beam_to_dis(beam)),
        AntennaPattern::Other(kind) => (*kind, Vec::new()),
    }
}

fn radio_type(t: RadioType) -> EntityTypeStruct {
    let [specific, extra] = t.nomenclature.to_be_bytes();
    EntityTypeStruct {
        kind: t.kind,
        domain: t.domain,
        country: t.country,
        category: t.category,
        subcategory: t.nomenclature_version,
        specific,
        extra,
    }
}

fn radio_type_to_dis(t: EntityTypeStruct) -> RadioType {
    RadioType {
        kind: t.kind,
        domain: t.domain,
        country: t.country,
        category: t.category,
        nomenclature_version: t.subcategory,
        nomenclature: u16::from_be_bytes([t.specific, t.extra]),
    }
}

/// The `RadioTransmitter` attributes of a Transmitter PDU of PDU status `status` and DIS version `version`; `host`
/// names the entity it belongs to.
pub fn transmitter(
    pdu: &Transmitter,
    host: String,
    status: u8,
    version: u8,
) -> (TransmitterAttributes, Vec<Loss>) {
    let (indicator, undefined) = attached(status);
    let mut losses: Vec<Loss> = lvc(status).into_iter().chain(undefined).collect();
    let m = pdu.modulation;
    if m.spread_spectrum & !(FREQUENCY_HOP | PSEUDO_NOISE | TIME_HOP) != 0 {
        losses.push(Loss::SpreadSpectrum);
    }
    let detailed = m.major <= LAST_DETAILED_MODULATION;
    if !detailed && m.detail != 0 {
        losses.push(Loss::ModulationDetail);
    }
    let system = modulation_system(m.radio_system, &pdu.modulation_parameters, version);
    if modulation_parameters(&system, version) != pdu.modulation_parameters {
        losses.push(Loss::ModulationParameters(m.radio_system));
    }
    let pattern = antenna_pattern(pdu.antenna_pattern_type, &pdu.antenna_pattern);
    if antenna_pattern_to_dis(&pattern).1 != pdu.antenna_pattern {
        losses.push(Loss::AntennaPattern(pdu.antenna_pattern_type));
    }
    let mut records = Vec::new();
    for record in &pdu.variable_parameters {
        let data = (record.record_type == HIGH_FIDELITY && record.data.len() == HIGH_FIDELITY_LEN)
            .then(|| high_fidelity(&record.data).ok())
            .flatten();
        if data.as_ref().map(high_fidelity_record).as_ref() != Some(record) {
            losses.push(Loss::TransmitterRecord(record.record_type));
        }
        records.extend(data);
    }
    let attributes = TransmitterAttributes {
        host_entity: Some(pdu.entity_id.into()),
        host_object: Some(if indicator == UNATTACHED { String::new() } else { host }),
        relative_position: Some(pdu.relative_antenna_location.into()),
        antenna_pattern: Some(pattern),
        cryptographic_mode: Some(u8::from(pdu.crypto_key & 0x8000 != 0)),
        crypto_system: Some(pdu.crypto_system),
        encryption_key: Some(pdu.crypto_key & 0x7FFF),
        frequency: Some(pdu.frequency),
        bandwidth: Some(pdu.bandwidth),
        frequency_hop: Some(m.spread_spectrum & FREQUENCY_HOP != 0),
        high_fidelity: Some(records),
        power: Some(pdu.power),
        pseudo_noise: Some(m.spread_spectrum & PSEUDO_NOISE != 0),
        attached: Some(indicator),
        radio_index: Some(pdu.radio_number),
        input_source: Some(pdu.input_source),
        radio_type: Some(radio_type(pdu.radio_type)),
        modulation_system: Some(system),
        modulation: Some(FomModulation { major: m.major, detail: if detailed { m.detail } else { 0 } }),
        stream_tag: Some(stream_tag(pdu.entity_id, pdu.radio_number)),
        time_hop: Some(m.spread_spectrum & TIME_HOP != 0),
        status: Some(pdu.transmit_state),
        world_location: Some(pdu.antenna_location.into()),
    };
    (attributes, losses)
}

/// The Transmitter PDU of `RadioTransmitter` attributes and its PDU status, for DIS version `version`; `None`
/// without the host entity and radio index.
pub fn transmitter_to_dis(attributes: &TransmitterAttributes, version: u8) -> Option<(Transmitter, u8)> {
    let (antenna_pattern_type, antenna_pattern) =
        antenna_pattern_to_dis(&attributes.antenna_pattern.unwrap_or_default());
    let system = attributes.modulation_system.unwrap_or_default();
    let modulation = attributes.modulation.unwrap_or_default();
    let bit = |on: Option<bool>, bit: u16| if on == Some(true) { bit } else { 0 };
    let pdu = Transmitter {
        entity_id: attributes.host_entity?.into(),
        radio_number: attributes.radio_index?,
        radio_type: radio_type_to_dis(attributes.radio_type.unwrap_or_default()),
        transmit_state: attributes.status.unwrap_or(0),
        input_source: attributes.input_source.unwrap_or(0),
        antenna_location: attributes.world_location.unwrap_or_default().into(),
        relative_antenna_location: attributes.relative_position.unwrap_or_default().into(),
        antenna_pattern_type,
        frequency: attributes.frequency.unwrap_or(0),
        bandwidth: attributes.bandwidth.unwrap_or(0.0),
        power: attributes.power.unwrap_or(0.0),
        modulation: ModulationType {
            spread_spectrum: bit(attributes.frequency_hop, FREQUENCY_HOP)
                | bit(attributes.pseudo_noise, PSEUDO_NOISE)
                | bit(attributes.time_hop, TIME_HOP),
            major: modulation.major,
            detail: modulation.detail,
            radio_system: system.number(),
        },
        crypto_system: attributes.crypto_system.unwrap_or(0),
        crypto_key: (attributes.encryption_key.unwrap_or(0) & 0x7FFF)
            | (u16::from(attributes.cryptographic_mode.unwrap_or(0) != 0) << 15),
        modulation_parameters: modulation_parameters(&system, version),
        antenna_pattern,
        variable_parameters: attributes.high_fidelity.iter().flatten().map(high_fidelity_record).collect(),
    };
    Some((pdu, attached_status(attributes.attached)))
}

/// The `RadioReceiver` attributes of a Receiver PDU of PDU status `status`; `host` names the entity it belongs to,
/// `transmitter` the transmitter heard.
pub fn receiver(
    pdu: &Receiver,
    host: String,
    transmitter: String,
    status: u8,
) -> (ReceiverAttributes, Vec<Loss>) {
    let (indicator, undefined) = attached(status);
    let attributes = ReceiverAttributes {
        host_entity: Some(pdu.entity_id.into()),
        host_object: Some(if indicator == UNATTACHED { String::new() } else { host }),
        // Required by the RPR FOM (SISO-STD-001-2025, 7.5.1.2), and no field of a Receiver PDU: the host's origin.
        relative_position: Some(Default::default()),
        attached: Some(indicator),
        radio_index: Some(pdu.radio_number),
        received_power: Some(pdu.received_power),
        transmitter: Some(transmitter),
        status: Some(pdu.receiver_state),
    };
    (attributes, lvc(status).into_iter().chain(undefined).collect())
}

/// The Receiver PDU of `RadioReceiver` attributes and its PDU status, `None` without the host entity and radio
/// index; `transmitter` is the entity and radio heard.
pub fn receiver_to_dis(
    attributes: &ReceiverAttributes,
    transmitter: (EntityId, u16),
) -> Option<(Receiver, u8)> {
    let pdu = Receiver {
        entity_id: attributes.host_entity?.into(),
        radio_number: attributes.radio_index?,
        receiver_state: attributes.status.unwrap_or(0),
        received_power: attributes.received_power.unwrap_or(0.0),
        transmitter_entity_id: transmitter.0,
        transmitter_radio_number: transmitter.1,
    };
    Some((pdu, attached_status(attributes.attached)))
}

/// What a Signal PDU of PDU status `status` says that no interaction carries.
pub fn of_signal(pdu: &Signal, status: u8) -> Vec<Loss> {
    let samples = pdu.samples != 0;
    let fields = match pdu.encoding_scheme >> 14 {
        0 => pdu.tdl_type != 0,
        1 | 2 => samples,
        _ => samples || pdu.sample_rate != 0 || pdu.data_length != 96 || pdu.data.len() != 12,
    };
    lvc(status).into_iter().chain(fields.then_some(Loss::SignalFields)).collect()
}

/// What a signal of the federation says that no Signal PDU carries.
pub fn of_received_signal(signal: &RadioSignal) -> Option<Loss> {
    match signal {
        RadioSignal::EncodedAudio(audio) => {
            (audio.sample_count > u32::from(u16::MAX)).then_some(Loss::SampleCount)
        }
        _ => None,
    }
}
