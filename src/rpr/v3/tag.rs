//! The user-supplied tag of the RPR FOM 3.0, `RPRUserDefinedTag`: when the values it comes with are valid.

use microrti_client::Bytes;
use microrti_encoding::{
    ByteReader, ByteWriter, Decode, DecoderError, Encode, HLAinteger64BE, HLAoctet, decode_from_slice,
};

use super::super::encoding::to_bytes;

/// `RPRUserDefinedTag`, in every update and every interaction: a time and whether it is the reference time.
///
/// Nine octets, and nothing after them: the ways the RPR FOM may be extended (SISO-STD-001-2025, 6.5) do not
/// include more fields in a fixed record, so a federate may refuse them. [`UserTag::read`] accepts them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UserTag {
    /// `Timestamp`: microseconds since 1970-01-01T00:00:00Z, leap seconds not counted (6.8.1).
    pub timestamp: i64,
    /// `IsAbsoluteTime`: whether the clock of the producer is the reference time of the federation.
    pub is_absolute: bool,
}

impl UserTag {
    /// The octets of the tag.
    pub fn to_bytes(self) -> Bytes {
        to_bytes(&self)
    }

    /// The tag these octets start with; `None` when they are too few (no tag, or that of another FOM).
    pub fn read(tag: &[u8]) -> Option<UserTag> {
        decode_from_slice(tag).ok()
    }
}

impl Encode for UserTag {
    const OCTET_BOUNDARY: usize = 8;

    fn encode(&self, writer: &mut ByteWriter<'_>) {
        HLAinteger64BE(self.timestamp).encode(writer);
        HLAoctet(u8::from(self.is_absolute)).encode(writer);
    }
}

impl Decode for UserTag {
    fn decode(reader: &mut ByteReader<'_>) -> Result<Self, DecoderError> {
        let timestamp = HLAinteger64BE::decode(reader)?.0;
        Ok(UserTag { timestamp, is_absolute: HLAoctet::decode(reader)?.0 != 0 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_is_nine_octets_and_reads_with_more() {
        let tag = UserTag { timestamp: 1, is_absolute: true };
        assert_eq!(&tag.to_bytes()[..], [0, 0, 0, 0, 0, 0, 0, 1, 1]);
        assert_eq!(UserTag::read(&tag.to_bytes()), Some(tag));
        assert_eq!(UserTag::read(&[0, 0, 0, 0, 0, 0, 0, 1, 1, 42, 43]), Some(tag), "a longer tag");
        for length in 0..9 {
            assert_eq!(UserTag::read(&tag.to_bytes()[..length]), None, "{length} octets");
        }
    }
}
