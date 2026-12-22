// @author kongweiguang
#![deny(unsafe_code)]

//! `--binary <path>` zero-dependency pure-Rust PE/COFF section-size parser (`.text`, `.rdata`, `.pdata`, `.data`) and `2.5 MB` hard-cap gate.

use std::fs;
use std::path::Path;

/// PE executable file size and key section-size summary (includes `.pdata` unwind table, fixes `P1-07`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BinaryReport {
    pub(crate) file_bytes: u64,
    pub(crate) max_bytes: u64,
    pub(crate) section_count: usize,
    pub(crate) text_bytes: u64,
    pub(crate) rdata_bytes: u64,
    pub(crate) pdata_bytes: u64,
    pub(crate) data_bytes: u64,
}

/// Reads a binary file and sums PE/COFF `.text`, `.rdata`, `.pdata`, and `.data` section sizes; fails if file exceeds `max_bytes`.
pub(crate) fn inspect_binary_file(path: &Path, max_bytes: u64) -> Result<BinaryReport, String> {
    let bytes = fs::read(path)
        .map_err(|err| format!("failed to read binary '{}': {err}", path.display()))?;
    inspect_pe_bytes(&bytes, max_bytes)
}

/// Parses PE binary bytes in memory and enforces the size budget cap.
pub(crate) fn inspect_pe_bytes(bytes: &[u8], max_bytes: u64) -> Result<BinaryReport, String> {
    let file_bytes = bytes.len() as u64;
    if bytes.len() < 0x40 || &bytes[0..2] != b"MZ" {
        return Err("binary does not start with valid DOS MZ signature".to_owned());
    }
    let pe_off = u32::from_le_bytes([bytes[0x3C], bytes[0x3D], bytes[0x3E], bytes[0x3F]]) as usize;
    let coff_end = pe_off
        .checked_add(24)
        .ok_or_else(|| "PE header offset overflow".to_owned())?;
    if bytes.len() < coff_end || &bytes[pe_off..pe_off + 4] != b"PE\0\0" {
        return Err("missing PE\\0\\0 COFF signature".to_owned());
    }

    let section_count = u16::from_le_bytes([bytes[pe_off + 6], bytes[pe_off + 7]]) as usize;
    let opt_hdr_size = u16::from_le_bytes([bytes[pe_off + 20], bytes[pe_off + 21]]) as usize;
    let sec_table_start = coff_end
        .checked_add(opt_hdr_size)
        .ok_or_else(|| "optional header size overflow".to_owned())?;
    let sec_table_bytes = section_count
        .checked_mul(40)
        .ok_or_else(|| "section count overflow".to_owned())?;
    let sec_table_end = sec_table_start
        .checked_add(sec_table_bytes)
        .ok_or_else(|| "section table end overflow".to_owned())?;
    if bytes.len() < sec_table_end {
        return Err("truncated PE section header table".to_owned());
    }

    let mut text_bytes = 0u64;
    let mut rdata_bytes = 0u64;
    let mut pdata_bytes = 0u64;
    let mut data_bytes = 0u64;

    for idx in 0..section_count {
        let base = sec_table_start + idx * 40;
        let name_raw = &bytes[base..base + 8];
        let name_end = name_raw.iter().position(|&b| b == 0).unwrap_or(8);
        let name = core::str::from_utf8(&name_raw[..name_end]).unwrap_or("");
        let virtual_size = u32::from_le_bytes([
            bytes[base + 8],
            bytes[base + 9],
            bytes[base + 10],
            bytes[base + 11],
        ]);
        let raw_size = u32::from_le_bytes([
            bytes[base + 16],
            bytes[base + 17],
            bytes[base + 18],
            bytes[base + 19],
        ]);
        let effective = u64::from(raw_size.max(virtual_size));
        match name {
            ".text" => text_bytes = text_bytes.saturating_add(effective),
            ".rdata" => rdata_bytes = rdata_bytes.saturating_add(effective),
            ".pdata" => pdata_bytes = pdata_bytes.saturating_add(effective),
            ".data" => data_bytes = data_bytes.saturating_add(effective),
            _ => {}
        }
    }

    if file_bytes > max_bytes {
        return Err(format!(
            "binary size {file_bytes}B exceeds budget {max_bytes}B (.text={text_bytes}B, .rdata={rdata_bytes}B, .pdata={pdata_bytes}B, .data={data_bytes}B)"
        ));
    }

    Ok(BinaryReport {
        file_bytes,
        max_bytes,
        section_count,
        text_bytes,
        rdata_bytes,
        pdata_bytes,
        data_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_synthetic_pe() -> Vec<u8> {
        let mut buf = vec![0u8; 512];
        buf[0..2].copy_from_slice(b"MZ");
        let pe_off = 0x80u32;
        buf[0x3C..0x40].copy_from_slice(&pe_off.to_le_bytes());
        let p = pe_off as usize;
        buf[p..p + 4].copy_from_slice(b"PE\0\0");
        buf[p + 6..p + 8].copy_from_slice(&4u16.to_le_bytes());
        buf[p + 20..p + 22].copy_from_slice(&0u16.to_le_bytes());

        let sec0 = p + 24;
        buf[sec0..sec0 + 5].copy_from_slice(b".text");
        buf[sec0 + 8..sec0 + 12].copy_from_slice(&120_000u32.to_le_bytes());
        buf[sec0 + 16..sec0 + 20].copy_from_slice(&122_880u32.to_le_bytes());

        let sec1 = sec0 + 40;
        buf[sec1..sec1 + 6].copy_from_slice(b".rdata");
        buf[sec1 + 8..sec1 + 12].copy_from_slice(&40_960u32.to_le_bytes());
        buf[sec1 + 16..sec1 + 20].copy_from_slice(&40_960u32.to_le_bytes());

        let sec2 = sec1 + 40;
        buf[sec2..sec2 + 6].copy_from_slice(b".pdata");
        buf[sec2 + 8..sec2 + 12].copy_from_slice(&8_192u32.to_le_bytes());
        buf[sec2 + 16..sec2 + 20].copy_from_slice(&8_192u32.to_le_bytes());

        let sec3 = sec2 + 40;
        buf[sec3..sec3 + 5].copy_from_slice(b".data");
        buf[sec3 + 8..sec3 + 12].copy_from_slice(&4_096u32.to_le_bytes());
        buf[sec3 + 16..sec3 + 20].copy_from_slice(&2_048u32.to_le_bytes());
        buf
    }

    #[test]
    fn pe_parser_extracts_pdata_and_sections_and_enforces_max_bytes_cap() {
        let pe = build_synthetic_pe();
        let report = inspect_pe_bytes(&pe, 2_500_000).unwrap();
        assert_eq!(report.section_count, 4);
        assert_eq!(report.text_bytes, 122_880);
        assert_eq!(report.rdata_bytes, 40_960);
        assert_eq!(report.pdata_bytes, 8_192);
        assert_eq!(report.data_bytes, 4_096);

        assert!(inspect_pe_bytes(&pe, 100).is_err());
    }
}
