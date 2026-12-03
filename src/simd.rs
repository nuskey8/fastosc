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
/// With `feature = "simd"`, uses an inline 32-byte (2 x `u8x16`) SIMD prologue and transitions
/// to a 64-byte (4 x `u8x16`) unrolled loop for longer strings; without `simd`, falls back to
/// an inline 24-byte (3 x `u64`) SWAR prologue and 64-bit SWAR loop.
///
/// Returns `(str_bytes_without_nul, remaining_buf, is_all_ascii)`.
#[inline(always)]
pub(crate) fn scan_osc_str_raw(buf: &[u8]) -> Result<(&[u8], &[u8], bool)> {
    let len = buf.len();
    if len < 4 {
        return Err(OscError::UnexpectedEof);
    }

    #[cfg(feature = "simd")]
    {
        if len >= 16 {
            return portable_simd::scan_osc_str_raw_inline(buf);
        }
        scan_osc_str_swar(buf, 0, true)
    }

    #[cfg(not(feature = "simd"))]
    {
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
                let w1 = u64::from_le_bytes(unsafe {
                    core::ptr::read_unaligned(ptr.add(8) as *const [u8; 8])
                });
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
                    return scan_osc_str_swar(buf, 24, (prior_or & HI_U64) == 0);
                }
                return scan_osc_str_swar(buf, 16, ((w0 | w1) & HI_U64) == 0);
            }
            return scan_osc_str_swar(buf, 8, (w0 & HI_U64) == 0);
        }

        scan_osc_str_swar(buf, 0, true)
    }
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
    #[cfg(feature = "simd")]
    unsafe {
        if len >= 16 {
            return portable_simd::scan_osc_str_prevalidated_inline(buf);
        }
        scan_osc_str_swar_prevalidated(buf, 0)
    }

    #[cfg(not(feature = "simd"))]
    {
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
                        return scan_osc_str_swar_prevalidated(buf, 24);
                    }
                    return scan_osc_str_swar_prevalidated(buf, 16);
                }
                return scan_osc_str_swar_prevalidated(buf, 8);
            }
            scan_osc_str_swar_prevalidated(buf, 0)
        }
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

    use super::{find_first_pattern_meta_scalar, scan_osc_bytes_swar_no_ascii, scan_osc_str_swar};
    #[cfg(target_endian = "little")]
    use super::{copy_swap_u32_scalar, copy_swap_u64_scalar};
    use crate::error::Result;
    use crate::wire::padded_str_len;

    const LANE_INDICES: u8x16 =
        Simd::from_array([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]);

    /// Finds the index of the first `0` byte in `v` (caller guarantees at least one lane is `0`).
    ///
    /// Uses `to_bitmask` on x86/x86_64 (single `pmovmskb` instruction) and two-word `u64`
    /// `trailing_zeros` on ARM64 / WASM where `to_bitmask` requires multi-instruction emulation.
    #[inline(always)]
    fn first_zero_u8x16(v: u8x16) -> usize {
        let eq = v.simd_eq(u8x16::splat(0));
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        {
            eq.to_bitmask().trailing_zeros() as usize
        }
        #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
        {
            let bytes: [u8; 16] = eq.select(u8x16::splat(0xFF), u8x16::splat(0)).to_array();
            let lo = u64::from_le_bytes(bytes[0..8].try_into().unwrap());
            if lo != 0 {
                (lo.trailing_zeros() >> 3) as usize
            } else {
                let hi = u64::from_le_bytes(bytes[8..16].try_into().unwrap());
                8 + (hi.trailing_zeros() >> 3) as usize
            }
        }
    }

    #[inline(always)]
    fn finish_zero_in_vec(
        buf: &[u8],
        pos: usize,
        v: u8x16,
        ascii_or: u8x16,
    ) -> Result<(&[u8], &[u8], bool)> {
        let first_zero = first_zero_u8x16(v);
        let str_len = pos + first_zero;
        let total_len = padded_str_len(str_len);
        // Fast path: if every byte across `ascii_or` and `v` (including padding) is < 0x80,
        // the string is guaranteed ASCII without building a per-lane mask.
        let is_ascii = if (ascii_or | v).reduce_max() < 0x80 {
            true
        } else {
            let before_nul = LANE_INDICES.simd_lt(u8x16::splat(first_zero as u8));
            (ascii_or | before_nul.select(v, u8x16::splat(0))).reduce_max() < 0x80
        };
        // SAFETY: `first_zero <= 15`, so `str_len < total_len <= pos + 16 <= buf.len()`.
        unsafe {
            Ok((
                buf.get_unchecked(..str_len),
                buf.get_unchecked(total_len..),
                is_ascii,
            ))
        }
    }

    /// Inline 32-byte (2 x `u8x16`) SIMD prologue for `scan_osc_str_raw` (`buf.len() >= 16`).
    #[inline(always)]
    pub fn scan_osc_str_raw_inline(buf: &[u8]) -> Result<(&[u8], &[u8], bool)> {
        let len = buf.len();
        let ptr = buf.as_ptr();
        let v0 = u8x16::from_array(unsafe { core::ptr::read_unaligned(ptr as *const [u8; 16]) });
        if v0.reduce_min() == 0 {
            return finish_zero_in_vec(buf, 0, v0, u8x16::splat(0));
        }
        if len >= 32 {
            let v1 = u8x16::from_array(unsafe {
                core::ptr::read_unaligned(ptr.add(16) as *const [u8; 16])
            });
            if v1.reduce_min() == 0 {
                return finish_zero_in_vec(buf, 16, v1, v0);
            }
            let ascii_or = v0 | v1;
            if len >= 48 {
                return scan_osc_str_raw_from_32(buf, ascii_or);
            }
            return scan_osc_str_swar(buf, 32, ascii_or.reduce_max() < 0x80);
        }
        scan_osc_str_swar(buf, 16, v0.reduce_max() < 0x80)
    }

    /// 64-byte (4 x `u8x16`) unrolled SIMD loop continuing from offset 32.
    #[inline(never)]
    fn scan_osc_str_raw_from_32(buf: &[u8], mut ascii_or: u8x16) -> Result<(&[u8], &[u8], bool)> {
        let len = buf.len();
        let ptr = buf.as_ptr();
        let mut pos = 32usize;

        while pos + 64 <= len {
            let v0 = u8x16::from_array(unsafe {
                core::ptr::read_unaligned(ptr.add(pos) as *const [u8; 16])
            });
            let v1 = u8x16::from_array(unsafe {
                core::ptr::read_unaligned(ptr.add(pos + 16) as *const [u8; 16])
            });
            let v2 = u8x16::from_array(unsafe {
                core::ptr::read_unaligned(ptr.add(pos + 32) as *const [u8; 16])
            });
            let v3 = u8x16::from_array(unsafe {
                core::ptr::read_unaligned(ptr.add(pos + 48) as *const [u8; 16])
            });
            let m01 = v0.simd_min(v1);
            let m23 = v2.simd_min(v3);
            if m01.simd_min(m23).reduce_min() == 0 {
                if m01.reduce_min() == 0 {
                    if v0.reduce_min() == 0 {
                        return finish_zero_in_vec(buf, pos, v0, ascii_or);
                    }
                    return finish_zero_in_vec(buf, pos + 16, v1, ascii_or | v0);
                }
                let ascii_01 = ascii_or | v0 | v1;
                if v2.reduce_min() == 0 {
                    return finish_zero_in_vec(buf, pos + 32, v2, ascii_01);
                }
                return finish_zero_in_vec(buf, pos + 48, v3, ascii_01 | v2);
            }
            ascii_or |= (v0 | v1) | (v2 | v3);
            pos += 64;
        }

        while pos + 16 <= len {
            let v0 = u8x16::from_array(unsafe {
                core::ptr::read_unaligned(ptr.add(pos) as *const [u8; 16])
            });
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

        while pos + 64 <= len {
            let v0 = u8x16::from_array(unsafe {
                core::ptr::read_unaligned(ptr.add(pos) as *const [u8; 16])
            });
            let v1 = u8x16::from_array(unsafe {
                core::ptr::read_unaligned(ptr.add(pos + 16) as *const [u8; 16])
            });
            let v2 = u8x16::from_array(unsafe {
                core::ptr::read_unaligned(ptr.add(pos + 32) as *const [u8; 16])
            });
            let v3 = u8x16::from_array(unsafe {
                core::ptr::read_unaligned(ptr.add(pos + 48) as *const [u8; 16])
            });
            let m01 = v0.simd_min(v1);
            let m23 = v2.simd_min(v3);
            if m01.simd_min(m23).reduce_min() == 0 {
                let (v, base) = if m01.reduce_min() == 0 {
                    if v0.reduce_min() == 0 {
                        (v0, pos)
                    } else {
                        (v1, pos + 16)
                    }
                } else if v2.reduce_min() == 0 {
                    (v2, pos + 32)
                } else {
                    (v3, pos + 48)
                };
                let str_len = base + first_zero_u8x16(v);
                let total_len = padded_str_len(str_len);
                unsafe {
                    return Ok((buf.get_unchecked(..str_len), buf.get_unchecked(total_len..)));
                }
            }
            pos += 64;
        }

        while pos + 16 <= len {
            let v0 = u8x16::from_array(unsafe {
                core::ptr::read_unaligned(ptr.add(pos) as *const [u8; 16])
            });
            if v0.reduce_min() == 0 {
                let str_len = pos + first_zero_u8x16(v0);
                let total_len = padded_str_len(str_len);
                unsafe {
                    return Ok((buf.get_unchecked(..str_len), buf.get_unchecked(total_len..)));
                }
            }
            pos += 16;
        }

        scan_osc_bytes_swar_no_ascii(buf, pos)
    }

    /// Inline 32-byte (2 x `u8x16`) SIMD prologue for prevalidated strings (`buf.len() >= 16`).
    #[inline(always)]
    pub unsafe fn scan_osc_str_prevalidated_inline(buf: &[u8]) -> (&[u8], &[u8]) {
        let len = buf.len();
        let ptr = buf.as_ptr();
        unsafe {
            let v0 = u8x16::from_array(core::ptr::read_unaligned(ptr as *const [u8; 16]));
            if v0.reduce_min() == 0 {
                let str_len = first_zero_u8x16(v0);
                let total_len = padded_str_len(str_len);
                return (buf.get_unchecked(..str_len), buf.get_unchecked(total_len..));
            }
            if len >= 32 {
                let v1 =
                    u8x16::from_array(core::ptr::read_unaligned(ptr.add(16) as *const [u8; 16]));
                if v1.reduce_min() == 0 {
                    let str_len = 16 + first_zero_u8x16(v1);
                    let total_len = padded_str_len(str_len);
                    return (buf.get_unchecked(..str_len), buf.get_unchecked(total_len..));
                }
                if len >= 48 {
                    return scan_osc_str_prevalidated_from(buf, 32);
                }
                return super::scan_osc_str_swar_prevalidated(buf, 32);
            }
            super::scan_osc_str_swar_prevalidated(buf, 16)
        }
    }

    #[inline(never)]
    unsafe fn scan_osc_str_prevalidated_from(buf: &[u8], mut pos: usize) -> (&[u8], &[u8]) {
        let len = buf.len();
        let ptr = buf.as_ptr();
        unsafe {
            while pos + 64 <= len {
                let v0 = u8x16::from_array(core::ptr::read_unaligned(
                    ptr.add(pos) as *const [u8; 16],
                ));
                let v1 = u8x16::from_array(core::ptr::read_unaligned(
                    ptr.add(pos + 16) as *const [u8; 16],
                ));
                let v2 = u8x16::from_array(core::ptr::read_unaligned(
                    ptr.add(pos + 32) as *const [u8; 16],
                ));
                let v3 = u8x16::from_array(core::ptr::read_unaligned(
                    ptr.add(pos + 48) as *const [u8; 16],
                ));
                let m01 = v0.simd_min(v1);
                let m23 = v2.simd_min(v3);
                if m01.simd_min(m23).reduce_min() == 0 {
                    let (v, base) = if m01.reduce_min() == 0 {
                        if v0.reduce_min() == 0 {
                            (v0, pos)
                        } else {
                            (v1, pos + 16)
                        }
                    } else if v2.reduce_min() == 0 {
                        (v2, pos + 32)
                    } else {
                        (v3, pos + 48)
                    };
                    let str_len = base + first_zero_u8x16(v);
                    let total_len = padded_str_len(str_len);
                    return (buf.get_unchecked(..str_len), buf.get_unchecked(total_len..));
                }
                pos += 64;
            }
            while pos + 16 <= len {
                let v0 = u8x16::from_array(core::ptr::read_unaligned(
                    ptr.add(pos) as *const [u8; 16],
                ));
                if v0.reduce_min() == 0 {
                    let str_len = pos + first_zero_u8x16(v0);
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
        let mut acc = u8x16::splat(0);
        let mut i = 0usize;

        while i + 64 <= len {
            let v0 = u8x16::from_array(unsafe {
                core::ptr::read_unaligned(ptr.add(i) as *const [u8; 16])
            }) ^ target;
            let v1 = u8x16::from_array(unsafe {
                core::ptr::read_unaligned(ptr.add(i + 16) as *const [u8; 16])
            }) ^ target;
            let v2 = u8x16::from_array(unsafe {
                core::ptr::read_unaligned(ptr.add(i + 32) as *const [u8; 16])
            }) ^ target;
            let v3 = u8x16::from_array(unsafe {
                core::ptr::read_unaligned(ptr.add(i + 48) as *const [u8; 16])
            }) ^ target;
            acc |= (v0 | v1) | (v2 | v3);
            i += 64;
        }
        while i + 16 <= len {
            let v = u8x16::from_array(unsafe {
                core::ptr::read_unaligned(ptr.add(i) as *const [u8; 16])
            }) ^ target;
            acc |= v;
            i += 16;
        }
        let tail = u8x16::from_array(unsafe {
            core::ptr::read_unaligned(ptr.add(len - 16) as *const [u8; 16])
        }) ^ target;
        acc |= tail;
        acc.reduce_max() == 0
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
            if matched.any() {
                #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
                {
                    return pos + matched.to_bitmask().trailing_zeros() as usize;
                }
                #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
                {
                    let bytes: [u8; 16] = matched
                        .select(u8x16::splat(0xFF), u8x16::splat(0))
                        .to_array();
                    let lo = u64::from_le_bytes(bytes[0..8].try_into().unwrap());
                    if lo != 0 {
                        return pos + (lo.trailing_zeros() >> 3) as usize;
                    }
                    let hi = u64::from_le_bytes(bytes[8..16].try_into().unwrap());
                    return pos + 8 + (hi.trailing_zeros() >> 3) as usize;
                }
            }
            pos += 16;
        }
        find_first_pattern_meta_scalar(bytes, pos)
    }

    #[cfg(target_endian = "little")]
    #[inline(always)]
    pub unsafe fn copy_swap_u32_bytes(src: *const u8, dst: *mut u8, count: usize) {
        let mut s = src;
        let mut d = dst;
        let mut rem = count;
        unsafe {
            while rem >= 16 {
                let a0 = core::ptr::read_unaligned(s as *const [u32; 4]);
                let a1 = core::ptr::read_unaligned(s.add(16) as *const [u32; 4]);
                let a2 = core::ptr::read_unaligned(s.add(32) as *const [u32; 4]);
                let a3 = core::ptr::read_unaligned(s.add(48) as *const [u32; 4]);
                let s0 = u32x4::from_array(a0).swap_bytes().to_array();
                let s1 = u32x4::from_array(a1).swap_bytes().to_array();
                let s2 = u32x4::from_array(a2).swap_bytes().to_array();
                let s3 = u32x4::from_array(a3).swap_bytes().to_array();
                core::ptr::write_unaligned(d as *mut [u32; 4], s0);
                core::ptr::write_unaligned(d.add(16) as *mut [u32; 4], s1);
                core::ptr::write_unaligned(d.add(32) as *mut [u32; 4], s2);
                core::ptr::write_unaligned(d.add(48) as *mut [u32; 4], s3);
                s = s.add(64);
                d = d.add(64);
                rem -= 16;
            }
            while rem >= 4 {
                let a0 = core::ptr::read_unaligned(s as *const [u32; 4]);
                let s0 = u32x4::from_array(a0).swap_bytes().to_array();
                core::ptr::write_unaligned(d as *mut [u32; 4], s0);
                s = s.add(16);
                d = d.add(16);
                rem -= 4;
            }
            if rem > 0 {
                copy_swap_u32_scalar(s, d, rem);
            }
        }
    }

    #[cfg(target_endian = "little")]
    #[inline(always)]
    pub unsafe fn copy_swap_u64_bytes(src: *const u8, dst: *mut u8, count: usize) {
        let mut s = src;
        let mut d = dst;
        let mut rem = count;
        unsafe {
            while rem >= 8 {
                let a0 = core::ptr::read_unaligned(s as *const [u64; 2]);
                let a1 = core::ptr::read_unaligned(s.add(16) as *const [u64; 2]);
                let a2 = core::ptr::read_unaligned(s.add(32) as *const [u64; 2]);
                let a3 = core::ptr::read_unaligned(s.add(48) as *const [u64; 2]);
                let s0 = u64x2::from_array(a0).swap_bytes().to_array();
                let s1 = u64x2::from_array(a1).swap_bytes().to_array();
                let s2 = u64x2::from_array(a2).swap_bytes().to_array();
                let s3 = u64x2::from_array(a3).swap_bytes().to_array();
                core::ptr::write_unaligned(d as *mut [u64; 2], s0);
                core::ptr::write_unaligned(d.add(16) as *mut [u64; 2], s1);
                core::ptr::write_unaligned(d.add(32) as *mut [u64; 2], s2);
                core::ptr::write_unaligned(d.add(48) as *mut [u64; 2], s3);
                s = s.add(64);
                d = d.add(64);
                rem -= 8;
            }
            while rem >= 2 {
                let a0 = core::ptr::read_unaligned(s as *const [u64; 2]);
                let s0 = u64x2::from_array(a0).swap_bytes().to_array();
                core::ptr::write_unaligned(d as *mut [u64; 2], s0);
                s = s.add(16);
                d = d.add(16);
                rem -= 2;
            }
            if rem > 0 {
                copy_swap_u64_scalar(s, d, rem);
            }
        }
    }
}
