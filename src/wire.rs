//! Internal wire-format primitives (crate-private).

use crate::error::{OscError, Result};
use crate::simd::scan_osc_str_raw;

/// Returns the 4-byte padded wire length of an OSC string of `len` bytes
/// (always includes 1..=4 trailing NUL bytes).
#[inline(always)]
pub(crate) const fn padded_str_len(len: usize) -> usize {
    (len + 4) & !3
}

/// Returns the 4-byte padded wire length of an OSC blob payload of `len` bytes
/// (includes 0..=3 trailing NUL bytes; does NOT include the 4-byte length prefix).
#[inline(always)]
pub(crate) const fn padded_blob_len(len: usize) -> usize {
    (len + 3) & !3
}

/// Scans an OSC NUL-terminated 4-byte padded string using portable SIMD (when `simd` feature is
/// enabled) or 64-bit SWAR.
#[inline(always)]
pub(crate) fn read_osc_str(buf: &[u8]) -> Result<(&str, &[u8])> {
    let (bytes, rest, is_ascii) = scan_osc_str_raw(buf)?;
    let s = if is_ascii {
        // SAFETY: `read_osc_str_raw` verified that every byte in `bytes` has bit 7 == 0 (ASCII),
        // and all ASCII byte sequences are valid UTF-8.
        unsafe { core::str::from_utf8_unchecked(bytes) }
    } else {
        core::str::from_utf8(bytes).map_err(|_| OscError::InvalidUtf8)?
    };
    Ok((s, rest))
}

/// Scans an OSC NUL-terminated 4-byte padded byte string without UTF-8 or ASCII validation.
/// Returns `(str_bytes_without_nul, remaining_buf)`.
#[inline(always)]
pub(crate) fn read_osc_bytes_no_ascii(buf: &[u8]) -> Result<(&[u8], &[u8])> {
    crate::simd::scan_osc_bytes_no_ascii(buf)
}

/// Reads an already-validated OSC string without re-validating UTF-8 or EOF.
///
/// # Safety
/// `buf` must begin with a previously validated OSC string.
#[inline(always)]
pub(crate) unsafe fn read_osc_str_prevalidated(buf: &[u8]) -> (&str, &[u8]) {
    unsafe {
        let (bytes, rest) = crate::simd::scan_osc_str_prevalidated(buf);
        (core::str::from_utf8_unchecked(bytes), rest)
    }
}

/// Extracts an already-validated OSC string that occupies the ENTIRE `buf` slice
/// (`buf.len() == padded_str_len(str_len)`) in O(1) time by inspecting only the last 4 bytes.
///
/// # Safety
/// `buf` must consist of exactly one previously validated OSC string (no interior NULs,
/// valid UTF-8, exact 4-byte padded length).
#[inline(always)]
pub(crate) unsafe fn read_osc_str_exact_tail(buf: &[u8]) -> &str {
    debug_assert!(buf.len() >= 4 && (buf.len() & 3) == 0);
    let len = buf.len();
    unsafe {
        let last4 = core::ptr::read_unaligned(buf.as_ptr().add(len - 4) as *const [u8; 4]);
        let w = u32::from_le_bytes(last4);
        let zero_mask = w.wrapping_sub(0x0101_0101) & !w & 0x8080_8080;
        let first_zero = (zero_mask.trailing_zeros() >> 3) as usize;
        let str_len = (len - 4) + first_zero;
        core::str::from_utf8_unchecked(buf.get_unchecked(..str_len))
    }
}

/// Reads an already-validated OSC blob without EOF checks.
///
/// # Safety
/// `buf` must begin with a previously validated OSC blob.
#[inline(always)]
pub(crate) unsafe fn read_osc_blob_prevalidated(buf: &[u8]) -> (&[u8], &[u8]) {
    debug_assert!(buf.len() >= 4);
    unsafe {
        let size = i32::from_be_bytes(*(buf.as_ptr() as *const [u8; 4])) as usize;
        let padded = padded_blob_len(size);
        let rest = buf.get_unchecked(4..);
        (rest.get_unchecked(..size), rest.get_unchecked(padded..))
    }
}

/// Reads an OSC blob (`int32` length + payload + 0..3 NUL padding bytes).
#[inline(always)]
pub(crate) fn read_osc_blob(buf: &[u8]) -> Result<(&[u8], &[u8])> {
    let (size_bytes, rest) = buf.split_first_chunk::<4>().ok_or(OscError::UnexpectedEof)?;
    let size = i32::from_be_bytes(*size_bytes);
    if size < 0 {
        return Err(OscError::UnexpectedEof);
    }
    let size = size as usize;
    let padded = padded_blob_len(size);
    if padded > rest.len() {
        return Err(OscError::UnexpectedEof);
    }
    // SAFETY: `size <= padded <= rest.len()`.
    unsafe { Ok((rest.get_unchecked(..size), rest.get_unchecked(padded..))) }
}

#[inline(always)]
pub(crate) fn read_be_u32(buf: &[u8]) -> Result<(u32, &[u8])> {
    let (bytes, rest) = buf.split_first_chunk::<4>().ok_or(OscError::UnexpectedEof)?;
    Ok((u32::from_be_bytes(*bytes), rest))
}
