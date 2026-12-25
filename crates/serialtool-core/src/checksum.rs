//! Checksum algorithms (table-driven CRC, high-throughput friendly).
//!
//! 1:1 port of `SerialTool.Core/Checksum/Checksums.cs`.
//! Standard test vectors (`"123456789"`):
//! - Xor = `0x31`
//! - Sum8 = `0xDD`
//! - Crc8 = `0xF4`
//! - Crc16Modbus = `0x4B37` (wire LE: `37 4B`)
//! - Crc16CcittFalse = `0x29B1` (wire BE: `29 B1`)
//! - Crc32 = `0xCBF43926` (wire BE: `CB F4 39 26`)

use serde::{Deserialize, Serialize};

/// Supported framing checksum algorithms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum ChecksumAlgorithm {
    #[default]
    None,
    Xor,
    Sum8,
    Crc8,
    Crc16Modbus,
    Crc16CcittFalse,
    Crc32,
}

impl ChecksumAlgorithm {
    /// Wire size in bytes.
    #[must_use]
    pub const fn size(self) -> usize {
        size_of(self)
    }

    /// Whether the default wire byte order is big-endian.
    #[must_use]
    pub const fn wire_is_big_endian(self) -> bool {
        wire_is_big_endian(self)
    }
}

/// Wire size in bytes for a checksum algorithm.
#[must_use]
pub const fn size_of(alg: ChecksumAlgorithm) -> usize {
    match alg {
        ChecksumAlgorithm::None => 0,
        ChecksumAlgorithm::Xor | ChecksumAlgorithm::Sum8 | ChecksumAlgorithm::Crc8 => 1,
        ChecksumAlgorithm::Crc16Modbus | ChecksumAlgorithm::Crc16CcittFalse => 2,
        ChecksumAlgorithm::Crc32 => 4,
    }
}

/// Default wire byte order (`Crc16Modbus` is little-endian; CCITT/CRC32 are big-endian).
#[must_use]
pub const fn wire_is_big_endian(alg: ChecksumAlgorithm) -> bool {
    !matches!(alg, ChecksumAlgorithm::Crc16Modbus)
}

/// Compute checksum into caller-provided `destination` in default wire byte order.
/// Returns the number of bytes written.
///
/// # Panics
/// Panics if `destination.len() < size_of(alg)`.
pub fn compute_into(alg: ChecksumAlgorithm, data: &[u8], destination: &mut [u8]) -> usize {
    let size = size_of(alg);
    if size == 0 {
        return 0;
    }
    assert!(
        destination.len() >= size,
        "destination checksum buffer too small: {} < {size}",
        destination.len()
    );
    match alg {
        ChecksumAlgorithm::None => 0,
        ChecksumAlgorithm::Xor => {
            destination[0] = xor8(data);
            1
        }
        ChecksumAlgorithm::Sum8 => {
            destination[0] = sum8(data);
            1
        }
        ChecksumAlgorithm::Crc8 => {
            destination[0] = crc8(data);
            1
        }
        ChecksumAlgorithm::Crc16Modbus => {
            let v = crc16_modbus(data).to_le_bytes();
            destination[..2].copy_from_slice(&v);
            2
        }
        ChecksumAlgorithm::Crc16CcittFalse => {
            let v = crc16_ccitt_false(data).to_be_bytes();
            destination[..2].copy_from_slice(&v);
            2
        }
        ChecksumAlgorithm::Crc32 => {
            let v = crc32(data).to_be_bytes();
            destination[..4].copy_from_slice(&v);
            4
        }
    }
}

/// Compute checksum and return wire-ordered bytes.
#[must_use]
pub fn compute(alg: ChecksumAlgorithm, data: &[u8]) -> Vec<u8> {
    let size = size_of(alg);
    if size == 0 {
        return Vec::new();
    }
    let mut out = vec![0u8; size];
    compute_into(alg, data, &mut out);
    out
}

/// Verify trailing checksum of `frame` (stack-allocated, zero heap allocation).
#[must_use]
pub fn verify(alg: ChecksumAlgorithm, frame: &[u8]) -> bool {
    let size = size_of(alg);
    if size == 0 {
        return true;
    }
    if frame.len() < size {
        return false;
    }
    let mut expect = [0u8; 4];
    let split = frame.len() - size;
    let written = compute_into(alg, &frame[..split], &mut expect);
    frame[split..] == expect[..written]
}

#[must_use]
pub fn xor8(data: &[u8]) -> u8 {
    let mut v = 0u8;
    for &b in data {
        v ^= b;
    }
    v
}

#[must_use]
pub fn sum8(data: &[u8]) -> u8 {
    let mut v = 0u8;
    for &b in data {
        v = v.wrapping_add(b);
    }
    v
}

const fn build_crc8_table() -> [u8; 256] {
    let mut t = [0u8; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut c = i as u8;
        let mut k = 0;
        while k < 8 {
            c = if (c & 0x80) != 0 {
                (c << 1) ^ 0x07
            } else {
                c << 1
            };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
}

const fn build_reflected_table16(poly: u16) -> [u16; 256] {
    let mut t = [0u16; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut c = i as u16;
        let mut k = 0;
        while k < 8 {
            c = if (c & 1) != 0 {
                (c >> 1) ^ poly
            } else {
                c >> 1
            };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
}

const fn build_normal_table16(poly: u16) -> [u16; 256] {
    let mut t = [0u16; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut c = (i as u16) << 8;
        let mut k = 0;
        while k < 8 {
            c = if (c & 0x8000) != 0 {
                (c << 1) ^ poly
            } else {
                c << 1
            };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
}

const fn build_reflected_table32(poly: u32) -> [u32; 256] {
    let mut t = [0u32; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if (c & 1) != 0 {
                (c >> 1) ^ poly
            } else {
                c >> 1
            };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
}

static CRC8_TABLE: [u8; 256] = build_crc8_table();
static CRC16_MODBUS_TABLE: [u16; 256] = build_reflected_table16(0xA001);
static CRC16_CCITT_TABLE: [u16; 256] = build_normal_table16(0x1021);
static CRC32_TABLE: [u32; 256] = build_reflected_table32(0xEDB8_8320);

/// CRC-8/SMBUS: poly 0x07, init 0x00.
#[must_use]
pub fn crc8(data: &[u8]) -> u8 {
    let mut crc = 0x00u8;
    for &b in data {
        crc = CRC8_TABLE[(crc ^ b) as usize];
    }
    crc
}

/// CRC-16/MODBUS: reflected 0x8005 (0xA001), init 0xFFFF.
#[must_use]
pub fn crc16_modbus(data: &[u8]) -> u16 {
    let mut crc = 0xFFFFu16;
    for &b in data {
        crc = (crc >> 8) ^ CRC16_MODBUS_TABLE[((crc ^ u16::from(b)) & 0xFF) as usize];
    }
    crc
}

/// CRC-16/CCITT-FALSE: poly 0x1021, init 0xFFFF.
#[must_use]
pub fn crc16_ccitt_false(data: &[u8]) -> u16 {
    let mut crc = 0xFFFFu16;
    for &b in data {
        crc = (crc << 8) ^ CRC16_CCITT_TABLE[((crc >> 8) ^ u16::from(b)) as usize];
    }
    crc
}

/// CRC-32 (IEEE 802.3): reflected 0x04C11DB7 (0xEDB88320), init/xorout 0xFFFFFFFF.
#[must_use]
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc = (crc >> 8) ^ CRC32_TABLE[((crc ^ u32::from(b)) & 0xFF) as usize];
    }
    !crc
}
