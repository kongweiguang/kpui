// @author kongweiguang

//! Exact UTF-8 byte and UTF-16 code-unit boundary maps.

use core::mem::size_of;
use kpui_text::{AllocationReservation, ReservationBackedBuilder};

/// UTF-16 storage plus lossless maps for scalar boundaries in the source string.
#[derive(Debug)]
pub(crate) struct Utf16Text {
    units: Vec<u16>,
    byte_to_unit: Vec<Option<u32>>,
    unit_to_byte: Vec<Option<usize>>,
    _reservation: Option<AllocationReservation>,
}

impl Utf16Text {
    /// Builds maps that leave the interior of every surrogate pair unresolved.
    #[cfg(test)]
    pub(crate) fn new(text: &str) -> Option<Self> {
        Self::build(text, None)
    }

    /// Reserves all UTF-16 and boundary-map capacity before allocating conversion buffers.
    pub(crate) fn new_reserved(text: &str, builder: &ReservationBackedBuilder) -> Option<Self> {
        Self::build(text, Some(builder))
    }

    /// Builds all three maps while the optional pre-allocation reservation remains owned.
    fn build(text: &str, builder: Option<&ReservationBackedBuilder>) -> Option<Self> {
        if text.len() > u32::MAX as usize {
            return None;
        }
        let unit_count = text.encode_utf16().count();
        let bytes = unit_count
            .checked_mul(size_of::<u16>())?
            .checked_add(
                text.len()
                    .saturating_add(1)
                    .checked_mul(size_of::<Option<u32>>())?,
            )?
            .checked_add(
                unit_count
                    .saturating_add(1)
                    .checked_mul(size_of::<Option<usize>>())?,
            )?;
        let reservation = match builder {
            Some(builder) => Some(builder.reserve_allocation(bytes).ok()?),
            None => None,
        };
        let mut units = Vec::with_capacity(unit_count);
        let mut byte_to_unit = vec![None; text.len().saturating_add(1)];
        for (byte, ch) in text.char_indices() {
            byte_to_unit[byte] = Some(u32::try_from(units.len()).ok()?);
            units.extend(ch.encode_utf16(&mut [0; 2]).iter().copied());
        }
        byte_to_unit[text.len()] = Some(u32::try_from(units.len()).ok()?);
        let mut unit_to_byte = vec![None; units.len().saturating_add(1)];
        let mut unit_offset = 0usize;
        for (byte, ch) in text.char_indices() {
            unit_to_byte[unit_offset] = Some(byte);
            unit_offset = unit_offset.checked_add(ch.len_utf16())?;
            unit_to_byte[unit_offset] = Some(byte + ch.len_utf8());
        }
        unit_to_byte[units.len()] = Some(text.len());
        Some(Self {
            units,
            byte_to_unit,
            unit_to_byte,
            _reservation: reservation,
        })
    }

    /// Returns the encoded UTF-16 text used by DirectWrite.
    pub(crate) fn units(&self) -> &[u16] {
        &self.units
    }

    /// Maps a UTF-8 scalar boundary to its UTF-16 code-unit boundary.
    pub(crate) fn byte_to_unit(&self, byte: usize) -> Option<u32> {
        self.byte_to_unit.get(byte).copied().flatten()
    }

    /// Maps a UTF-16 scalar boundary to its UTF-8 byte boundary.
    pub(crate) fn unit_to_byte(&self, unit: usize) -> Option<usize> {
        self.unit_to_byte.get(unit).copied().flatten()
    }

    /// Returns the next valid scalar boundary after a UTF-16 offset.
    pub(crate) fn next_scalar_unit(&self, unit: usize) -> Option<usize> {
        if unit >= self.units.len() {
            return None;
        }
        let first = self.units[unit];
        Some(
            if (0xD800..=0xDBFF).contains(&first)
                && self
                    .units
                    .get(unit + 1)
                    .is_some_and(|second| (0xDC00..=0xDFFF).contains(second))
            {
                unit + 2
            } else {
                unit + 1
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offsets_round_trip_and_reject_surrogate_midpoints() {
        let mapped = Utf16Text::new("A🚀中").unwrap();
        assert_eq!(mapped.byte_to_unit(0), Some(0));
        assert_eq!(mapped.byte_to_unit(1), Some(1));
        assert_eq!(mapped.byte_to_unit(5), Some(3));
        assert_eq!(mapped.byte_to_unit(8), Some(4));
        assert_eq!(mapped.unit_to_byte(0), Some(0));
        assert_eq!(mapped.unit_to_byte(1), Some(1));
        assert_eq!(mapped.unit_to_byte(2), None);
        assert_eq!(mapped.unit_to_byte(3), Some(5));
        assert_eq!(mapped.unit_to_byte(4), Some(8));
        assert_eq!(mapped.unit_to_byte(5), None);
        assert_eq!(mapped.byte_to_unit(2), None);
        assert_eq!(mapped.unit_to_byte(99), None);
        assert_eq!(mapped.next_scalar_unit(1), Some(3));
        assert_eq!(mapped.next_scalar_unit(3), Some(4));
        assert_eq!(mapped.next_scalar_unit(4), None);
    }
}
