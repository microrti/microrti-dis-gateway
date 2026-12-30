//! The attribute `VariableParametersArray` of the RPR FOM 3.0: articulated and attached parts, separation, entity
//! types and associations, one record of DIS each.
//!
//! The FOM encodes each element as an `RPRextendedVariantRecord`: the discriminant, a length of 32 bits, then the
//! alternative. SISO-STD-001-2025 contradicts itself on their place, for this discriminant takes one octet: 6.9.5.1
//! puts the length immediately after it, 6.9.3 puts every integer on a multiple of its size. Programs differ. The
//! gateway writes what its configuration says ([`Layout`]), the letter of 6.9.5.1 by default, and reads every layout
//! below: in a wrong one the lengths, the zeros of the padding or the end of the array do not fit.
//!
//! | Layout | Length at | Padding within an alternative | Elements on multiples of | A turret, as an array |
//! | --- | --- | --- | --- | --- |
//! | [`Layout::Literal`] | 1 | counted from the start of the array | 4 | 24 octets |
//! | the same, each alternative a value of its own | 1 | counted from its own start | 4 | 25 octets |
//! | [`Layout::Aligned`] | 4 | the same from both | 4 | 28 octets |
//! | as `HLAextendableVariantRecord` (IEEE 1516.2-2025, 4.14.10.3) | 4 | the same from both | 8 | 32 octets |
//!
//! Without elements the array takes the same four octets in each.

use microrti_encoding::{
    ByteReader, ByteWriter, Decode, DecoderError, Encode, HLAfloat32BE, HLAoctet, HLAunsignedInteger16BE,
    HLAunsignedInteger32BE,
};
use serde::{Deserialize, Serialize};

use super::super::datatypes::EntityTypeStruct;

/// How the gateway writes the elements of `VariableParametersArray`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    /// The length immediately after the discriminant.
    #[default]
    Literal,
    /// The length on a multiple of 4 octets.
    Aligned,
}

/// `VariableParameterVariantStruct`: a record of an entity or of a detonation. Enumerated values are kept as numbers.
#[derive(Clone, Debug, PartialEq)]
pub enum VariableParameter {
    /// 0, `ArticulatedPartVPStruct`.
    ArticulatedPart {
        /// `ChangeIndicator`.
        change: u8,
        /// `PartAttachedTo`: a part, 0 for the entity.
        attached_to: u16,
        /// `ParameterTypeClass`: the DIS type class, a multiple of 32.
        class: u32,
        /// `ParameterTypeMetric`: the DIS type metric, 0 to 31.
        metric: u8,
        /// `Value`.
        value: f32,
    },
    /// 1, `AttachedPartVPStruct`.
    AttachedPart {
        /// `DetachedIndicator`.
        detached: u8,
        /// `PartAttachedTo`: a part, 0 for the entity.
        attached_to: u16,
        /// `ParameterType`: the station.
        station: u32,
        /// `AttachedPartType`.
        part_type: EntityTypeStruct,
    },
    /// 2, `SeparationVPStruct`.
    Separation {
        /// `SeparationReason`.
        reason: u8,
        /// `PreEntityIndicator`.
        pre_entity: u8,
        /// `ParentObjectID`: the name of an object instance.
        parent: String,
        /// `StationLocation.StationName`.
        station: u16,
        /// `StationLocation.StationNumber`.
        station_number: u16,
    },
    /// 3, `EntityTypeVPStruct`.
    EntityType {
        /// `ChangeIndicator`.
        change: u8,
        /// `EntityType`.
        entity_type: EntityTypeStruct,
    },
    /// 4, `EntityAssociationVPStruct`.
    Association {
        /// `ChangeIndicator`.
        change: u8,
        /// `AssociationStatus`.
        status: u8,
        /// `AssociationType`.
        association: u8,
        /// `ObjectID`: the name of an object instance.
        object: String,
        /// `OwnStationLocation`.
        own_station: u16,
        /// `PhysicalConnectionType`.
        connection: u8,
        /// `GroupMemberType`.
        group_member: u8,
        /// `GroupNumber`.
        group: u16,
    },
    /// Another value, whose content the length alone allows to pass over; it is written without any.
    Other(u8),
}

impl VariableParameter {
    /// The discriminant, `RecordType`.
    pub fn record_type(&self) -> u8 {
        match self {
            VariableParameter::ArticulatedPart { .. } => 0,
            VariableParameter::AttachedPart { .. } => 1,
            VariableParameter::Separation { .. } => 2,
            VariableParameter::EntityType { .. } => 3,
            VariableParameter::Association { .. } => 4,
            VariableParameter::Other(record_type) => *record_type,
        }
    }

    /// The fields of the alternative, each on its own boundary; what comes before the first one is not aligned.
    fn write_alternative(&self, writer: &mut ByteWriter<'_>) {
        match self {
            VariableParameter::ArticulatedPart { change, attached_to, class, metric, value } => {
                HLAoctet(*change).encode(writer);
                HLAunsignedInteger16BE(*attached_to).encode(writer);
                HLAunsignedInteger32BE(*class).encode(writer);
                HLAoctet(*metric).encode(writer);
                HLAfloat32BE(*value).encode(writer);
            }
            VariableParameter::AttachedPart { detached, attached_to, station, part_type } => {
                HLAoctet(*detached).encode(writer);
                HLAunsignedInteger16BE(*attached_to).encode(writer);
                HLAunsignedInteger32BE(*station).encode(writer);
                part_type.encode(writer);
            }
            VariableParameter::Separation { reason, pre_entity, parent, station, station_number } => {
                HLAoctet(*reason).encode(writer);
                HLAoctet(*pre_entity).encode(writer);
                parent.encode(writer);
                HLAunsignedInteger16BE(*station).encode(writer);
                HLAunsignedInteger16BE(*station_number).encode(writer);
            }
            VariableParameter::EntityType { change, entity_type } => {
                HLAoctet(*change).encode(writer);
                entity_type.encode(writer);
            }
            VariableParameter::Association {
                change,
                status,
                association,
                object,
                own_station,
                connection,
                group_member,
                group,
            } => {
                HLAoctet(*change).encode(writer);
                HLAoctet(*status).encode(writer);
                HLAoctet(*association).encode(writer);
                object.encode(writer);
                HLAunsignedInteger16BE(*own_station).encode(writer);
                HLAoctet(*connection).encode(writer);
                HLAoctet(*group_member).encode(writer);
                HLAunsignedInteger16BE(*group).encode(writer);
            }
            VariableParameter::Other(_) => {}
        }
    }

    /// Reads an alternative, which takes all the octets of `reader`.
    fn read_alternative(record_type: u8, reader: &mut ByteReader<'_>) -> Result<Self, DecoderError> {
        let record = match record_type {
            0 => VariableParameter::ArticulatedPart {
                change: reader.read_u8()?,
                attached_to: HLAunsignedInteger16BE::decode(reader)?.0,
                class: HLAunsignedInteger32BE::decode(reader)?.0,
                metric: reader.read_u8()?,
                value: HLAfloat32BE::decode(reader)?.0,
            },
            1 => VariableParameter::AttachedPart {
                detached: reader.read_u8()?,
                attached_to: HLAunsignedInteger16BE::decode(reader)?.0,
                station: HLAunsignedInteger32BE::decode(reader)?.0,
                part_type: EntityTypeStruct::decode(reader)?,
            },
            2 => VariableParameter::Separation {
                reason: reader.read_u8()?,
                pre_entity: reader.read_u8()?,
                parent: String::decode(reader)?,
                station: HLAunsignedInteger16BE::decode(reader)?.0,
                station_number: HLAunsignedInteger16BE::decode(reader)?.0,
            },
            3 => VariableParameter::EntityType {
                change: reader.read_u8()?,
                entity_type: EntityTypeStruct::decode(reader)?,
            },
            4 => VariableParameter::Association {
                change: reader.read_u8()?,
                status: reader.read_u8()?,
                association: reader.read_u8()?,
                object: String::decode(reader)?,
                own_station: HLAunsignedInteger16BE::decode(reader)?.0,
                connection: reader.read_u8()?,
                group_member: reader.read_u8()?,
                group: HLAunsignedInteger16BE::decode(reader)?.0,
            },
            other => return Ok(VariableParameter::Other(other)),
        };
        reader.expect_end()?;
        Ok(record)
    }
}

/// `VariableParameterVariantStructArray`, which can only be a whole value: it is read in the layout that fits.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VariableParameters {
    /// How it is written. What was read says [`Layout::Literal`], whatever its layout was.
    pub layout: Layout,
    /// The records.
    pub records: Vec<VariableParameter>,
}

/// The boundary of the length and of everything after it in [`Layout::Aligned`], and of an element in both.
const BOUNDARY: usize = 4;

impl Encode for VariableParameters {
    const OCTET_BOUNDARY: usize = BOUNDARY;

    fn encode(&self, writer: &mut ByteWriter<'_>) {
        writer.align(BOUNDARY);
        writer.put_count(self.records.len());
        for record in &self.records {
            writer.align(BOUNDARY);
            writer.put_u8(record.record_type());
            if self.layout == Layout::Aligned {
                writer.align(BOUNDARY);
            }
            // The length does not move the boundaries: it takes four octets.
            let mut counter = ByteWriter::counter();
            let before = writer.position() % BOUNDARY;
            (0..before).for_each(|_| counter.put_u8(0));
            record.write_alternative(&mut counter);
            let length = u32::try_from(counter.position() - before).unwrap_or(u32::MAX);
            writer.put_slice(&length.to_be_bytes());
            record.write_alternative(writer);
        }
    }
}

/// A way to read the elements.
struct Reading {
    /// The boundary of an element.
    element: usize,
    /// Whether padding puts the length on a multiple of 4.
    aligned: bool,
    /// Whether an alternative counts its padding from its own start.
    apart: bool,
}

/// The layouts of the table above, in the same order.
const READINGS: [Reading; 4] = [
    Reading { element: 4, aligned: false, apart: false },
    Reading { element: 4, aligned: false, apart: true },
    Reading { element: 4, aligned: true, apart: false },
    Reading { element: 8, aligned: true, apart: false },
];

/// The padding up to `boundary`. Its zeros (IEEE 1516.2-2025, 4.14.10) tell a layout from another: they are checked,
/// where [`ByteReader::align`] passes over any octet.
fn skip_zeros(reader: &mut ByteReader<'_>, boundary: usize) -> Result<(), DecoderError> {
    while !reader.position().is_multiple_of(boundary) {
        if reader.read_u8()? != 0 {
            return Err(DecoderError::InvalidValue {
                type_name: "RPRextendedVariantRecord",
                detail: "padding that is not zero".to_owned(),
            });
        }
    }
    Ok(())
}

impl Reading {
    fn records(&self, octets: &[u8]) -> Result<Vec<VariableParameter>, DecoderError> {
        let mut reader = ByteReader::new(octets);
        let count = reader.read_count()?;
        let mut records = Vec::new();
        for _ in 0..count {
            skip_zeros(&mut reader, self.element)?;
            let record_type = reader.read_u8()?;
            if self.aligned {
                skip_zeros(&mut reader, BOUNDARY)?;
            }
            let length = u32::from_be_bytes(reader.take_array()?) as usize;
            let mut alternative =
                if self.apart { ByteReader::new(reader.take(length)?) } else { reader.window(length)? };
            records.push(VariableParameter::read_alternative(record_type, &mut alternative)?);
        }
        reader.expect_end()?;
        Ok(records)
    }
}

impl Decode for VariableParameters {
    fn decode(reader: &mut ByteReader<'_>) -> Result<Self, DecoderError> {
        let octets = reader.take(reader.remaining())?;
        let records = READINGS.iter().find_map(|reading| reading.records(octets).ok());
        records.map(|records| VariableParameters { layout: Layout::Literal, records }).ok_or_else(|| {
            DecoderError::InvalidValue {
                type_name: "VariableParameterVariantStructArray",
                detail: format!("{} octets that fit no layout of RPRextendedVariantRecord", octets.len()),
            }
        })
    }
}
