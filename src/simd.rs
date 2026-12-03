//! Portable SIMD (`core::simd`) kernels gated behind the `simd` feature flag,
//! with a fast 64-bit SWAR fallback when `simd` is disabled.

use crate::error::{OscError, Result};
use crate::wire::padded_str_len;

const LO_U64: u64 = 0x0101_0101_0101_0101;
const HI_U64: u64 = 0x8080_8080_8080_8080;
const LO_U32: u32 = 0x0101_0101;
const HI_U32: u32 = 0x8080_8080;

/// Scans an OSC NUL-terminated 4-byte padded byte string, simultaneously tracking whether
/// all bytes before the NUL terminator are ASCII.
///
/// Uses an inline 24-byte (3 x u64) SWAR prologue for short/medium strings (covering almost
/// all OSC addresses and short strings with zero SIMD setup or function calls), then transitions
/// to a 32-byte unrolled `core::simd` loop for longer strings (`>= 24` bytes) when `feature = "simd"`.
///
/// Returns `(str_bytes_without_nul, remaining_buf, is_all_ascii)`.
#[inline(always)]
pub(crate) fn scan_osc_str_raw(buf: &[u8]) -> Result<(&[u8], &[u8], bool)> {
    let len = buf.len();
    if len < 4 {
        return Err(OscError::UnexpectedEof);
    }

    let ptr = buf.as_ptr();
    if len >= 8 {
        let w0 = u64::from_le_bytes(unsafe { core::ptr::read_unaligned(ptr as *const [u8; 8]) });
        let z0 = w0.wrapping_sub(LO_U64) & !w0 & HI_U64;
        if z0 != 0 {
            let f = (z0.trailing_zeros() >> 3) as usize;
            let total = padded_str_len(f);
            let is_ascii = ((w0 & (1u64 << (f << 3)).wrapping_sub(1)) & HI_U64) == 0;
            unsafe {
                return Ok((buf.get_unchecked(..f), buf.get_unchecked(total..), is_ascii));
            }
        }
        if len >= 16 {
            let w1 =
                u64::from_le_bytes(unsafe { core::ptr::read_unaligned(ptr.add(8) as *const [u8; 8]) });
            let z1 = w1.wrapping_sub(LO_U64) & !w1 & HI_U64;
            if z1 != 0 {
                let f = (z1.trailing_zeros() >> 3) as usize;
                let str_len = 8 + f;
                let total = padded_str_len(str_len);
                let is_ascii =
                    ((w0 | (w1 & (1u64 << (f << 3)).wrapping_sub(1))) & HI_U64) == 0;
                unsafe {
                    return Ok((
                        buf.get_unchecked(..str_len),
                        buf.get_unchecked(total..),
                        is_ascii,
                    ));
                }
            }
            if len >= 24 {
                let w2 = u64::from_le_bytes(unsafe {
                    core::ptr::read_unaligned(ptr.add(16) as *const [u8; 8])
                });
                let z2 = w2.wrapping_sub(LO_U64) & !w2 & HI_U64;
                if z2 != 0 {
                    let f = (z2.trailing_zeros() >> 3) as usize;
                    let str_len = 16 + f;
                    let total = padded_str_len(str_len);
                    let is_ascii =
                        ((w0 | w1 | (w2 & (1u64 << (f << 3)).wrapping_sub(1))) & HI_U64) == 0;
                    unsafe {
                        return Ok((
                            buf.get_unchecked(..str_len),
                            buf.get_unchecked(total..),
                            is_ascii,
                        ));
                    }
                }
                let prior_or = w0 | w1 | w2;
                #[cfg(feature = "simd")]
                {
                    if len >= 40 {
                        return portable_simd::scan_osc_str_raw_from_24(buf, prior_or);
                    }
                }
                return scan_osc_str_swar(buf, 24, (prior_or & HI_U64) == 0);
            }
            return scan_osc_str_swar(buf, 16, ((w0 | w1) & HI_U64) == 0);
        }
        return scan_osc_str_swar(buf, 8, (w0 & HI_U64) == 0);
    }

    scan_osc_str_swar(buf, 0, true)
}

/// Scans an OSC NUL-terminated 4-byte padded byte string WITHOUT ASCII tracking
/// (ideal for type tag strings where every byte is validated directly).
#[inline(always)]
pub(crate) fn scan_osc_bytes_no_ascii(buf: &[u8]) -> Result<(&[u8], &[u8])> {
    let len = buf.len();
    if len < 4 {
        return Err(OscError::UnexpectedEof);
    }

    // Fast path: 99% of OSC type-tag strings are <= 7 bytes (1 u64 load!).
    if len >= 8 {
        let chunk = unsafe { core::ptr::read_unaligned(buf.as_ptr() as *const [u8; 8]) };
        let w = u64::from_le_bytes(chunk);
        let zero_mask = w.wrapping_sub(LO_U64) & !w & HI_U64;
        if zero_mask != 0 {
            let first_zero = (zero_mask.trailing_zeros() >> 3) as usize;
            let total_len = padded_str_len(first_zero);
            unsafe {
                return Ok((
                    buf.get_unchecked(..first_zero),
                    buf.get_unchecked(total_len..),
                ));
            }
        }

        #[cfg(feature = "simd")]
        {
            if len >= 24 {
                return portable_simd::scan_osc_bytes_no_ascii_from_8(buf);
            }
        }

        return scan_osc_bytes_swar_no_ascii(buf, 8);
    }

    scan_osc_bytes_swar_no_ascii(buf, 0)
}

#[inline(always)]
fn scan_osc_bytes_swar_no_ascii(buf: &[u8], mut pos: usize) -> Result<(&[u8], &[u8])> {
    let len = buf.len();
    let ptr = buf.as_ptr();

    while pos + 8 <= len {
        let chunk = unsafe { core::ptr::read_unaligned(ptr.add(pos) as *const [u8; 8]) };
        let w = u64::from_le_bytes(chunk);
        let zero_mask = w.wrapping_sub(LO_U64) & !w & HI_U64;
        if zero_mask != 0 {
            let first_zero = (zero_mask.trailing_zeros() >> 3) as usize;
            let str_len = pos + first_zero;
            let total_len = padded_str_len(str_len);
            unsafe {
                return Ok((buf.get_unchecked(..str_len), buf.get_unchecked(total_len..)));
            }
        }
        pos += 8;
    }

    if pos + 4 <= len {
        let chunk = unsafe { core::ptr::read_unaligned(ptr.add(pos) as *const [u8; 4]) };
        let w = u32::from_le_bytes(chunk);
        let zero_mask = w.wrapping_sub(LO_U32) & !w & HI_U32;
        if zero_mask != 0 {
            let first_zero = (zero_mask.trailing_zeros() >> 3) as usize;
            let str_len = pos + first_zero;
            let total_len = padded_str_len(str_len);
            unsafe {
                return Ok((buf.get_unchecked(..str_len), buf.get_unchecked(total_len..)));
            }
        }
        pos += 4;
    }

    if pos < len {
        Err(OscError::UnexpectedEof)
    } else {
        Err(OscError::UnterminatedString)
    }
}

/// 64-bit / 32-bit SWAR scanner (also used as the tail for portable SIMD).
#[inline(always)]
fn scan_osc_str_swar(buf: &[u8], mut pos: usize, prior_ascii: bool) -> Result<(&[u8], &[u8], bool)> {
    let len = buf.len();
    let ptr = buf.as_ptr();
    let mut ascii_or: u64 = if prior_ascii { 0 } else { HI_U64 };

    while pos + 8 <= len {
        // SAFETY: `pos + 8 <= len`.
        let chunk = unsafe { core::ptr::read_unaligned(ptr.add(pos) as *const [u8; 8]) };
        let w = u64::from_le_bytes(chunk);
        let zero_mask = w.wrapping_sub(LO_U64) & !w & HI_U64;
        if zero_mask != 0 {
            let first_zero = (zero_mask.trailing_zeros() >> 3) as usize;
            let str_len = pos + first_zero;
            let total_len = padded_str_len(str_len);
            let before_nul_mask = (1u64 << (first_zero << 3)).wrapping_sub(1);
            let is_ascii = ((ascii_or | (w & before_nul_mask)) & HI_U64) == 0;
            // SAFETY: `first_zero <= 7`, so `str_len < total_len <= pos + 8 <= len`.
            unsafe {
                return Ok((
                    buf.get_unchecked(..str_len),
                    buf.get_unchecked(total_len..),
                    is_ascii,
                ));
            }
        }
        ascii_or |= w;
        pos += 8;
    }

    if pos + 4 <= len {
        // SAFETY: `pos + 4 <= len`.
        let chunk = unsafe { core::ptr::read_unaligned(ptr.add(pos) as *const [u8; 4]) };
        let w = u32::from_le_bytes(chunk);
        let zero_mask = w.wrapping_sub(LO_U32) & !w & HI_U32;
        if zero_mask != 0 {
            let first_zero = (zero_mask.trailing_zeros() >> 3) as usize;
            let str_len = pos + first_zero;
            let total_len = padded_str_len(str_len);
            let before_nul_mask = (1u32 << (first_zero << 3)).wrapping_sub(1);
            let is_ascii = ((ascii_or & HI_U64) == 0) && (((w & before_nul_mask) & HI_U32) == 0);
            // SAFETY: `first_zero <= 3`, so `str_len < total_len <= pos + 4 <= len`.
            unsafe {
                return Ok((
                    buf.get_unchecked(..str_len),
                    buf.get_unchecked(total_len..),
                    is_ascii,
                ));
            }
        }
        pos += 4;
    }

    if pos < len {
        Err(OscError::UnexpectedEof)
    } else {
        Err(OscError::UnterminatedString)
    }
}

/// Fast NUL scanner for strings already validated to be NUL-terminated, 4-byte padded,
/// and valid UTF-8. Skips ASCII tracking and error checks.
///
/// # Safety
/// `buf` must begin with a valid NUL-terminated 4-byte padded OSC string.
#[inline(always)]
pub(crate) unsafe fn scan_osc_str_prevalidated(buf: &[u8]) -> (&[u8], &[u8]) {
    let len = buf.len();
    let ptr = buf.as_ptr();
    unsafe {
        if len >= 8 {
            let w0 = u64::from_le_bytes(core::ptr::read_unaligned(ptr as *const [u8; 8]));
            let z0 = w0.wrapping_sub(LO_U64) & !w0 & HI_U64;
            if z0 != 0 {
                let f = (z0.trailing_zeros() >> 3) as usize;
                let total = padded_str_len(f);
                return (buf.get_unchecked(..f), buf.get_unchecked(total..));
            }
            if len >= 16 {
                let w1 =
                    u64::from_le_bytes(core::ptr::read_unaligned(ptr.add(8) as *const [u8; 8]));
                let z1 = w1.wrapping_sub(LO_U64) & !w1 & HI_U64;
                if z1 != 0 {
                    let str_len = 8 + (z1.trailing_zeros() >> 3) as usize;
                    let total = padded_str_len(str_len);
                    return (buf.get_unchecked(..str_len), buf.get_unchecked(total..));
                }
                if len >= 24 {
                    let w2 = u64::from_le_bytes(core::ptr::read_unaligned(
                        ptr.add(16) as *const [u8; 8],
                    ));
                    let z2 = w2.wrapping_sub(LO_U64) & !w2 & HI_U64;
                    if z2 != 0 {
                        let str_len = 16 + (z2.trailing_zeros() >> 3) as usize;
                        let total = padded_str_len(str_len);
                        return (buf.get_unchecked(..str_len), buf.get_unchecked(total..));
                    }
                    #[cfg(feature = "simd")]
                    {
                        if len >= 40 {
                            return portable_simd::scan_osc_str_prevalidated_from(buf, 24);
                        }
                    }
                    return scan_osc_str_swar_prevalidated(buf, 24);
                }
                return scan_osc_str_swar_prevalidated(buf, 16);
            }
            return scan_osc_str_swar_prevalidated(buf, 8);
        }
        scan_osc_str_swar_prevalidated(buf, 0)
    }
}

#[inline(always)]
unsafe fn scan_osc_str_swar_prevalidated(buf: &[u8], mut pos: usize) -> (&[u8], &[u8]) {
    let len = buf.len();
    let ptr = buf.as_ptr();
    unsafe {
        while pos + 8 <= len {
            let chunk = core::ptr::read_unaligned(ptr.add(pos) as *const [u8; 8]);
            let w = u64::from_le_bytes(chunk);
            let zero_mask = w.wrapping_sub(LO_U64) & !w & HI_U64;
            if zero_mask != 0 {
                let first_zero = (zero_mask.trailing_zeros() >> 3) as usize;
                let str_len = pos + first_zero;
                let total_len = padded_str_len(str_len);
                return (buf.get_unchecked(..str_len), buf.get_unchecked(total_len..));
            }
            pos += 8;
        }
        debug_assert!(pos + 4 <= len);
        let chunk = core::ptr::read_unaligned(ptr.add(pos) as *const [u8; 4]);
        let w = u32::from_le_bytes(chunk);
        let zero_mask = w.wrapping_sub(LO_U32) & !w & HI_U32;
        let first_zero = (zero_mask.trailing_zeros() >> 3) as usize;
        let str_len = pos + first_zero;
        let total_len = padded_str_len(str_len);
        (buf.get_unchecked(..str_len), buf.get_unchecked(total_len..))
    }
}

/// Checks whether every byte in `bytes` equals `needle`.
#[inline]
pub(crate) fn all_bytes_eq(bytes: &[u8], needle: u8) -> bool {
    #[cfg(feature = "simd")]
    {
        if bytes.len() >= 16 {
            return portable_simd::all_bytes_eq(bytes, needle);
        }
    }

    all_bytes_eq_swar(bytes, needle)
}

#[inline(always)]
fn all_bytes_eq_swar(bytes: &[u8], needle: u8) -> bool {
    let mut i = 0usize;
    let len = bytes.len();
    let splat64 = u64::from_ne_bytes([needle; 8]);
    let ptr = bytes.as_ptr();
    while i + 8 <= len {
        let w = unsafe { core::ptr::read_unaligned(ptr.add(i) as *const u64) };
        if w != splat64 {
            return false;
        }
        i += 8;
    }
    while i < len {
        if bytes[i] != needle {
            return false;
        }
        i += 1;
    }
    true
}

/// Finds the byte index of the first OSC pattern metacharacter (`*`, `?`, `[`, `{`),
/// or `bytes.len()` if none exist.
#[inline]
pub(crate) fn find_first_pattern_meta(bytes: &[u8]) -> usize {
    #[cfg(feature = "simd")]
    {
        if bytes.len() >= 16 {
            return portable_simd::find_first_pattern_meta(bytes);
        }
    }

    find_first_pattern_meta_scalar(bytes, 0)
}

#[inline(always)]
fn find_first_pattern_meta_scalar(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() {
        if matches!(bytes[i], b'*' | b'?' | b'[' | b'{') {
            return i;
        }
        i += 1;
    }
    bytes.len()
}

/// Copies `count` 32-bit values between native endianness and big-endian wire bytes.
///
/// # Safety
/// - `src` must be valid for reads of `count * 4` bytes.
/// - `dst` must be valid for writes of `count * 4` bytes and non-overlapping with `src`.
#[inline]
pub(crate) unsafe fn copy_swap_u32_bytes(src: *const u8, dst: *mut u8, count: usize) {
    #[cfg(target_endian = "big")]
    {
        unsafe { core::ptr::copy_nonoverlapping(src, dst, count * 4) };
    }

    #[cfg(target_endian = "little")]
    {
        #[cfg(feature = "simd")]
        {
            unsafe { portable_simd::copy_swap_u32_bytes(src, dst, count) };
        }

        #[cfg(not(feature = "simd"))]
        unsafe {
            copy_swap_u32_scalar(src, dst, count);
        }
    }
}

/// Copies `count` 64-bit values between native endianness and big-endian wire bytes.
///
/// # Safety
/// - `src` must be valid for reads of `count * 8` bytes.
/// - `dst` must be valid for writes of `count * 8` bytes and non-overlapping with `src`.
#[inline]
pub(crate) unsafe fn copy_swap_u64_bytes(src: *const u8, dst: *mut u8, count: usize) {
    #[cfg(target_endian = "big")]
    {
        unsafe { core::ptr::copy_nonoverlapping(src, dst, count * 8) };
    }

    #[cfg(target_endian = "little")]
    {
        #[cfg(feature = "simd")]
        {
            unsafe { portable_simd::copy_swap_u64_bytes(src, dst, count) };
        }

        #[cfg(not(feature = "simd"))]
        unsafe {
            copy_swap_u64_scalar(src, dst, count);
        }
    }
}

#[cfg(target_endian = "little")]
#[inline(always)]
unsafe fn copy_swap_u32_scalar(src: *const u8, dst: *mut u8, count: usize) {
    let mut i = 0;
    while i < count {
        unsafe {
            let v = core::ptr::read_unaligned(src.add(i * 4) as *const u32).swap_bytes();
            core::ptr::write_unaligned(dst.add(i * 4) as *mut u32, v);
        }
        i += 1;
    }
}

#[cfg(target_endian = "little")]
#[inline(always)]
unsafe fn copy_swap_u64_scalar(src: *const u8, dst: *mut u8, count: usize) {
    let mut i = 0;
    while i < count {
        unsafe {
            let v = core::ptr::read_unaligned(src.add(i * 8) as *const u64).swap_bytes();
            core::ptr::write_unaligned(dst.add(i * 8) as *mut u64, v);
        }
        i += 1;
    }
}

// ============================================================================
// Portable SIMD backend (`core::simd`, enabled via `--features simd`)
// Automatically lowers to ARM64 NEON, x86_64 SSE2/AVX2, and WASM simd128.
// ============================================================================

#[cfg(feature = "simd")]
mod portable_simd {
    use core::simd::Select;
    use core::simd::cmp::{SimdOrd, SimdPartialEq, SimdPartialOrd};
    use core::simd::num::SimdUint;
    use core::simd::{Simd, u8x16, u32x4, u64x2};

    use super::{
        HI_U64, find_first_pattern_meta_scalar, scan_osc_bytes_swar_no_ascii, scan_osc_str_swar,
    };
    #[cfg(target_endian = "little")]
    use super::{copy_swap_u32_scalar, copy_swap_u64_scalar};
    use crate::error::Result;
    use crate::wire::padded_str_len;

    const LANE_INDICES: u8x16 =
        Simd::from_array([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]);

    #[inline(always)]
    fn finish_zero_in_vec(
        buf: &[u8],
        pos: usize,
        v: u8x16,
        ascii_or: u8x16,
    ) -> Result<(&[u8], &[u8], bool)> {
        let zero = u8x16::splat(0);
        let first_zero = v.simd_eq(zero).to_bitmask().trailing_zeros() as usize;
        let str_len = pos + first_zero;
        let total_len = padded_str_len(str_len);
        let before_nul = LANE_INDICES.simd_lt(u8x16::splat(first_zero as u8));
        let combined = ascii_or | before_nul.select(v, zero);
        let is_ascii = combined.reduce_max() < 0x80;
        // SAFETY: `first_zero <= 15`, so `str_len < total_len <= pos + 16 <= buf.len()`.
        unsafe {
            Ok((
                buf.get_unchecked(..str_len),
                buf.get_unchecked(total_len..),
                is_ascii,
            ))
        }
    }

    /// Continues scanning from offset 24 after the 24-byte SWAR prologue found no NUL.
    #[inline(never)]
    pub fn scan_osc_str_raw_from_24(buf: &[u8], prior_or: u64) -> Result<(&[u8], &[u8], bool)> {
        let len = buf.len();
        let ptr = buf.as_ptr();
        let mut pos = 24usize;
        let mut ascii_or = u8x16::splat(if (prior_or & HI_U64) == 0 { 0 } else { 0x80 });

        while pos + 32 <= len {
            let c0 = unsafe { core::ptr::read_unaligned(ptr.add(pos) as *const [u8; 16]) };
            let c1 = unsafe { core::ptr::read_unaligned(ptr.add(pos + 16) as *const [u8; 16]) };
            let v0 = u8x16::from_array(c0);
            let v1 = u8x16::from_array(c1);
            if v0.simd_min(v1).reduce_min() == 0 {
                if v0.reduce_min() == 0 {
                    return finish_zero_in_vec(buf, pos, v0, ascii_or);
                }
                return finish_zero_in_vec(buf, pos + 16, v1, ascii_or | v0);
            }
            ascii_or |= v0 | v1;
            pos += 32;
        }

        if pos + 16 <= len {
            let c0 = unsafe { core::ptr::read_unaligned(ptr.add(pos) as *const [u8; 16]) };
            let v0 = u8x16::from_array(c0);
            if v0.reduce_min() == 0 {
                return finish_zero_in_vec(buf, pos, v0, ascii_or);
            }
            ascii_or |= v0;
            pos += 16;
        }

        let prior_ascii = ascii_or.reduce_max() < 0x80;
        scan_osc_str_swar(buf, pos, prior_ascii)
    }

    #[inline(never)]
    pub fn scan_osc_bytes_no_ascii_from_8(buf: &[u8]) -> Result<(&[u8], &[u8])> {
        let len = buf.len();
        let ptr = buf.as_ptr();
        let mut pos = 8usize;
        let zero = u8x16::splat(0);

        while pos + 32 <= len {
            let v0 = u8x16::from_array(unsafe {
                core::ptr::read_unaligned(ptr.add(pos) as *const [u8; 16])
            });
            let v1 = u8x16::from_array(unsafe {
                core::ptr::read_unaligned(ptr.add(pos + 16) as *const [u8; 16])
            });
            if v0.simd_min(v1).reduce_min() == 0 {
                let (v, base) = if v0.reduce_min() == 0 {
                    (v0, pos)
                } else {
                    (v1, pos + 16)
                };
                let first_zero = v.simd_eq(zero).to_bitmask().trailing_zeros() as usize;
                let str_len = base + first_zero;
                let total_len = padded_str_len(str_len);
                unsafe {
                    return Ok((buf.get_unchecked(..str_len), buf.get_unchecked(total_len..)));
                }
            }
            pos += 32;
        }

        if pos + 16 <= len {
            let v0 = u8x16::from_array(unsafe {
                core::ptr::read_unaligned(ptr.add(pos) as *const [u8; 16])
            });
            if v0.reduce_min() == 0 {
                let first_zero = v0.simd_eq(zero).to_bitmask().trailing_zeros() as usize;
                let str_len = pos + first_zero;
                let total_len = padded_str_len(str_len);
                unsafe {
                    return Ok((buf.get_unchecked(..str_len), buf.get_unchecked(total_len..)));
                }
            }
            pos += 16;
        }

        scan_osc_bytes_swar_no_ascii(buf, pos)
    }

    #[inline(never)]
    pub unsafe fn scan_osc_str_prevalidated_from(buf: &[u8], mut pos: usize) -> (&[u8], &[u8]) {
        let len = buf.len();
        let ptr = buf.as_ptr();
        let zero = u8x16::splat(0);
        unsafe {
            while pos + 32 <= len {
                let v0 = u8x16::from_array(core::ptr::read_unaligned(
                    ptr.add(pos) as *const [u8; 16],
                ));
                let v1 = u8x16::from_array(core::ptr::read_unaligned(
                    ptr.add(pos + 16) as *const [u8; 16],
                ));
                if v0.simd_min(v1).reduce_min() == 0 {
                    let (v, base) = if v0.reduce_min() == 0 {
                        (v0, pos)
                    } else {
                        (v1, pos + 16)
                    };
                    let first_zero = v.simd_eq(zero).to_bitmask().trailing_zeros() as usize;
                    let str_len = base + first_zero;
                    let total_len = padded_str_len(str_len);
                    return (buf.get_unchecked(..str_len), buf.get_unchecked(total_len..));
                }
                pos += 32;
            }
            if pos + 16 <= len {
                let v0 = u8x16::from_array(core::ptr::read_unaligned(
                    ptr.add(pos) as *const [u8; 16],
                ));
                if v0.reduce_min() == 0 {
                    let first_zero = v0.simd_eq(zero).to_bitmask().trailing_zeros() as usize;
                    let str_len = pos + first_zero;
                    let total_len = padded_str_len(str_len);
                    return (buf.get_unchecked(..str_len), buf.get_unchecked(total_len..));
                }
                pos += 16;
            }
            super::scan_osc_str_swar_prevalidated(buf, pos)
        }
    }

    #[inline(always)]
    pub fn all_bytes_eq(bytes: &[u8], needle: u8) -> bool {
        let len = bytes.len();
        let ptr = bytes.as_ptr();
        let target = u8x16::splat(needle);
        let mut acc = core::simd::Mask::<i8, 16>::splat(true);
        let mut i = 0usize;

        while i + 32 <= len {
            let c0 = unsafe { core::ptr::read_unaligned(ptr.add(i) as *const [u8; 16]) };
            let c1 = unsafe { core::ptr::read_unaligned(ptr.add(i + 16) as *const [u8; 16]) };
            acc &= u8x16::from_array(c0).simd_eq(target) & u8x16::from_array(c1).simd_eq(target);
            i += 32;
        }
        while i + 16 <= len {
            let c = unsafe { core::ptr::read_unaligned(ptr.add(i) as *const [u8; 16]) };
            acc &= u8x16::from_array(c).simd_eq(target);
            i += 16;
        }
        let tail = unsafe { core::ptr::read_unaligned(ptr.add(len - 16) as *const [u8; 16]) };
        acc &= u8x16::from_array(tail).simd_eq(target);
        acc.all()
    }

    #[inline(always)]
    pub fn find_first_pattern_meta(bytes: &[u8]) -> usize {
        let len = bytes.len();
        let ptr = bytes.as_ptr();
        let mut pos = 0usize;
        let v_star = u8x16::splat(b'*');
        let v_q = u8x16::splat(b'?');
        let v_lb = u8x16::splat(b'[');
        let v_lc = u8x16::splat(b'{');

        while pos + 16 <= len {
            let c = unsafe { core::ptr::read_unaligned(ptr.add(pos) as *const [u8; 16]) };
            let v = u8x16::from_array(c);
            let matched = v.simd_eq(v_star) | v.simd_eq(v_q) | v.simd_eq(v_lb) | v.simd_eq(v_lc);
            let mask = matched.to_bitmask();
            if mask != 0 {
                return pos + mask.trailing_zeros() as usize;
            }
            pos += 16;
        }
        find_first_pattern_meta_scalar(bytes, pos)
    }

    #[cfg(target_endian = "little")]
    #[inline(always)]
    pub unsafe fn copy_swap_u32_bytes(src: *const u8, dst: *mut u8, count: usize) {
        let mut i = 0usize;
        unsafe {
            while i + 8 <= count {
                let off = i * 4;
                let a0 = core::ptr::read_unaligned(src.add(off) as *const [u32; 4]);
                let a1 = core::ptr::read_unaligned(src.add(off + 16) as *const [u32; 4]);
                let s0 = u32x4::from_array(a0).swap_bytes().to_array();
                let s1 = u32x4::from_array(a1).swap_bytes().to_array();
                core::ptr::write_unaligned(dst.add(off) as *mut [u32; 4], s0);
                core::ptr::write_unaligned(dst.add(off + 16) as *mut [u32; 4], s1);
                i += 8;
            }
            if i + 4 <= count {
                let off = i * 4;
                let a0 = core::ptr::read_unaligned(src.add(off) as *const [u32; 4]);
                let s0 = u32x4::from_array(a0).swap_bytes().to_array();
                core::ptr::write_unaligned(dst.add(off) as *mut [u32; 4], s0);
                i += 4;
            }
            if i < count {
                copy_swap_u32_scalar(src.add(i * 4), dst.add(i * 4), count - i);
            }
        }
    }

    #[cfg(target_endian = "little")]
    #[inline(always)]
    pub unsafe fn copy_swap_u64_bytes(src: *const u8, dst: *mut u8, count: usize) {
        let mut i = 0usize;
        unsafe {
            while i + 4 <= count {
                let off = i * 8;
                let a0 = core::ptr::read_unaligned(src.add(off) as *const [u64; 2]);
                let a1 = core::ptr::read_unaligned(src.add(off + 16) as *const [u64; 2]);
                let s0 = u64x2::from_array(a0).swap_bytes().to_array();
                let s1 = u64x2::from_array(a1).swap_bytes().to_array();
                core::ptr::write_unaligned(dst.add(off) as *mut [u64; 2], s0);
                core::ptr::write_unaligned(dst.add(off + 16) as *mut [u64; 2], s1);
                i += 4;
            }
            if i + 2 <= count {
                let off = i * 8;
                let a0 = core::ptr::read_unaligned(src.add(off) as *const [u64; 2]);
                let s0 = u64x2::from_array(a0).swap_bytes().to_array();
                core::ptr::write_unaligned(dst.add(off) as *mut [u64; 2], s0);
                i += 2;
            }
            if i < count {
                copy_swap_u64_scalar(src.add(i * 8), dst.add(i * 8), count - i);
            }
        }
    }
}
