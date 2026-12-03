use crate::error::{OscError, Result};
use crate::types::{Inf, Nil, OscColor, OscMidi, OscTime, Symbol};
use crate::wire::{
    read_be_u32, read_osc_blob, read_osc_blob_prevalidated, read_osc_bytes_no_ascii, read_osc_str,
    read_osc_str_exact_tail, read_osc_str_prevalidated,
};

/// Common MTU size for Ethernet UDP packets.
pub const MTU: usize = 1536;

/// Maximum permitted nesting depth for OSC bundles during decoding.
const MAX_BUNDLE_DEPTH: usize = 64;

/// Lookup table mapping OSC type tag bytes to their fixed payload byte size.
/// `0xFF` marks variable-length, special-validation (`c`, `[`, `]`), or invalid tags.
const TAG_FIXED_SIZE: [u8; 256] = {
    let mut t = [0xFFu8; 256];
    t[b'T' as usize] = 0;
    t[b'F' as usize] = 0;
    t[b'N' as usize] = 0;
    t[b'I' as usize] = 0;
    t[b'i' as usize] = 4;
    t[b'f' as usize] = 4;
    t[b'r' as usize] = 4;
    t[b'm' as usize] = 4;
    t[b'h' as usize] = 8;
    t[b't' as usize] = 8;
    t[b'd' as usize] = 8;
    t
};

/// A zero-copy, fully validated OSC packet (either a message or a bundle).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OscPacket<'a> {
    Message(OscMessage<'a>),
    Bundle(OscBundle<'a>),
}

impl<'a> OscPacket<'a> {
    /// Returns the inner message if this packet is a message.
    #[inline(always)]
    pub const fn as_message(&self) -> Option<OscMessage<'a>> {
        match *self {
            Self::Message(m) => Some(m),
            Self::Bundle(_) => None,
        }
    }

    /// Returns the inner bundle if this packet is a bundle.
    #[inline(always)]
    pub const fn as_bundle(&self) -> Option<OscBundle<'a>> {
        match *self {
            Self::Bundle(b) => Some(b),
            Self::Message(_) => None,
        }
    }
}

/// A zero-copy, fully validated view of a decoded OSC message.
///
/// Arguments are not allocated into a `Vec`; instead iterate them infallibly with
/// [`args`](Self::args), extract them directly into a typed tuple with [`decode`](Self::decode),
/// or bulk-decode homogeneous numeric messages with [`decode_f32_slice`](Self::decode_f32_slice) etc.
#[derive(Clone, Copy, Debug)]
pub struct OscMessage<'a> {
    addr: &'a str,
    type_tags: &'a [u8],
    /// Exact validated argument payload bytes (trimmed to exclude any trailing padding).
    payload: &'a [u8],
    /// Cached tag byte if `decode_udp` already proved all tags are identical (`0` = mixed/unverified).
    homogeneous_tag: u8,
}

impl PartialEq for OscMessage<'_> {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.addr == other.addr
            && self.type_tags == other.type_tags
            && self.payload == other.payload
    }
}

impl Eq for OscMessage<'_> {}

impl<'a> OscMessage<'a> {
    /// Returns the OSC address pattern of this message (always starts with `'/'`).
    #[inline(always)]
    pub const fn addr(&self) -> &'a str {
        self.addr
    }

    /// Returns the raw OSC type tag bytes without the leading `','`.
    #[inline(always)]
    pub const fn type_tags(&self) -> &'a [u8] {
        self.type_tags
    }

    /// Returns the exact validated argument payload bytes.
    #[inline(always)]
    pub const fn payload(&self) -> &'a [u8] {
        self.payload
    }

    /// Returns `true` if the message has no arguments.
    #[inline(always)]
    pub const fn is_empty(&self) -> bool {
        self.type_tags.is_empty()
    }

    /// Returns a zero-copy, infallible iterator over the message's arguments.
    #[inline(always)]
    pub fn args(&self) -> impl Iterator<Item = OscArg<'a>> + Clone {
        OscArgs {
            tags: self.type_tags,
            payload: self.payload,
        }
    }

    /// Decodes the message's arguments directly into a statically typed Rust tuple
    /// (e.g. `let (x, y, z): (f32, f32, f32) = msg.decode()?;`).
    ///
    /// Performs zero heap allocations and avoids dynamic enum dispatch.
    #[inline(always)]
    pub fn decode<T: DecodeArgs<'a>>(&self) -> Result<T> {
        T::decode_args(self.type_tags, self.payload)
    }

    /// Bulk-decodes a homogeneous `f32` message (`,ffff...`) directly into `out`.
    /// Returns the number of floats written.
    #[inline]
    pub fn decode_f32_slice(&self, out: &mut [f32]) -> Result<usize> {
        decode_homogeneous_u32(
            self.type_tags,
            self.payload,
            b'f',
            self.homogeneous_tag,
            out.as_mut_ptr() as *mut u8,
            out.len(),
        )
    }

    /// Bulk-decodes a homogeneous `i32` message (`,iiii...`) directly into `out`.
    /// Returns the number of ints written.
    #[inline]
    pub fn decode_i32_slice(&self, out: &mut [i32]) -> Result<usize> {
        decode_homogeneous_u32(
            self.type_tags,
            self.payload,
            b'i',
            self.homogeneous_tag,
            out.as_mut_ptr() as *mut u8,
            out.len(),
        )
    }

    /// Bulk-decodes a homogeneous `f64` message (`,dddd...`) directly into `out`.
    /// Returns the number of doubles written.
    #[inline]
    pub fn decode_f64_slice(&self, out: &mut [f64]) -> Result<usize> {
        decode_homogeneous_u64(
            self.type_tags,
            self.payload,
            b'd',
            self.homogeneous_tag,
            out.as_mut_ptr() as *mut u8,
            out.len(),
        )
    }

    /// Bulk-decodes a homogeneous `i64` message (`,hhhh...`) directly into `out`.
    /// Returns the number of longs written.
    #[inline]
    pub fn decode_i64_slice(&self, out: &mut [i64]) -> Result<usize> {
        decode_homogeneous_u64(
            self.type_tags,
            self.payload,
            b'h',
            self.homogeneous_tag,
            out.as_mut_ptr() as *mut u8,
            out.len(),
        )
    }
}

/// A zero-copy, fully validated view of a decoded OSC bundle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OscBundle<'a> {
    timetag: OscTime,
    elements: &'a [u8],
}

impl<'a> OscBundle<'a> {
    /// Returns the bundle's NTP timetag.
    #[inline(always)]
    pub const fn timetag(&self) -> OscTime {
        self.timetag
    }

    /// Returns `true` if the bundle contains no elements.
    #[inline(always)]
    pub const fn is_empty(&self) -> bool {
        self.elements.is_empty()
    }

    /// Returns a zero-copy, infallible iterator over the bundle's child packets.
    #[inline(always)]
    pub fn packets(&self) -> impl Iterator<Item = OscPacket<'a>> + Clone {
        OscBundleIter {
            remaining: self.elements,
        }
    }
}

/// Crate-internal infallible iterator over prevalidated child packets of an [`OscBundle`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct OscBundleIter<'a> {
    remaining: &'a [u8],
}

impl<'a> Iterator for OscBundleIter<'a> {
    type Item = OscPacket<'a>;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining.is_empty() {
            return None;
        }
        debug_assert!(self.remaining.len() >= 4);
        // SAFETY: `self.remaining` was fully validated by `validate_bundle_elements`.
        unsafe {
            let size = i32::from_be_bytes(*(self.remaining.as_ptr() as *const [u8; 4])) as usize;
            let rest = self.remaining.get_unchecked(4..);
            debug_assert!(size <= rest.len());
            let elem_buf = rest.get_unchecked(..size);
            self.remaining = rest.get_unchecked(size..);
            Some(decode_packet_prevalidated(elem_buf))
        }
    }
}

/// A zero-copy, fully validated view of a decoded OSC array argument (`'[' ... ']'`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OscArray<'a> {
    type_tags: &'a [u8],
    payload: &'a [u8],
}

impl<'a> OscArray<'a> {
    /// Returns the raw type tag bytes inside this array (excluding `[` and `]`).
    #[inline(always)]
    pub const fn type_tags(&self) -> &'a [u8] {
        self.type_tags
    }

    /// Returns `true` if the array has no elements.
    #[inline(always)]
    pub const fn is_empty(&self) -> bool {
        self.type_tags.is_empty()
    }

    /// Returns a zero-copy, infallible iterator over the elements of this array.
    #[inline(always)]
    pub fn iter(&self) -> impl Iterator<Item = OscArg<'a>> + Clone {
        OscArgs {
            tags: self.type_tags,
            payload: self.payload,
        }
    }

    /// Bulk-decodes a homogeneous `f32` array directly into `out`.
    #[inline]
    pub fn decode_f32_slice(&self, out: &mut [f32]) -> Result<usize> {
        decode_homogeneous_u32(
            self.type_tags,
            self.payload,
            b'f',
            0,
            out.as_mut_ptr() as *mut u8,
            out.len(),
        )
    }

    /// Bulk-decodes a homogeneous `i32` array directly into `out`.
    #[inline]
    pub fn decode_i32_slice(&self, out: &mut [i32]) -> Result<usize> {
        decode_homogeneous_u32(
            self.type_tags,
            self.payload,
            b'i',
            0,
            out.as_mut_ptr() as *mut u8,
            out.len(),
        )
    }

    /// Bulk-decodes a homogeneous `f64` array directly into `out`.
    #[inline]
    pub fn decode_f64_slice(&self, out: &mut [f64]) -> Result<usize> {
        decode_homogeneous_u64(
            self.type_tags,
            self.payload,
            b'd',
            0,
            out.as_mut_ptr() as *mut u8,
            out.len(),
        )
    }

    /// Bulk-decodes a homogeneous `i64` array directly into `out`.
    #[inline]
    pub fn decode_i64_slice(&self, out: &mut [i64]) -> Result<usize> {
        decode_homogeneous_u64(
            self.type_tags,
            self.payload,
            b'h',
            0,
            out.as_mut_ptr() as *mut u8,
            out.len(),
        )
    }
}

#[inline]
fn decode_homogeneous_u32(
    tags: &[u8],
    payload: &[u8],
    expected_tag: u8,
    cached_tag: u8,
    dst: *mut u8,
    dst_elems: usize,
) -> Result<usize> {
    let count = tags.len();
    if count > dst_elems {
        return Err(OscError::BufferTooSmall {
            required: count,
            available: dst_elems,
        });
    }
    if cached_tag != expected_tag && !crate::simd::all_bytes_eq(tags, expected_tag) {
        return Err(OscError::TypeMismatch);
    }
    debug_assert!(payload.len() >= count * 4);
    unsafe {
        crate::simd::copy_swap_u32_bytes(payload.as_ptr(), dst, count);
    }
    Ok(count)
}

#[inline]
fn decode_homogeneous_u64(
    tags: &[u8],
    payload: &[u8],
    expected_tag: u8,
    cached_tag: u8,
    dst: *mut u8,
    dst_elems: usize,
) -> Result<usize> {
    let count = tags.len();
    if count > dst_elems {
        return Err(OscError::BufferTooSmall {
            required: count,
            available: dst_elems,
        });
    }
    if cached_tag != expected_tag && !crate::simd::all_bytes_eq(tags, expected_tag) {
        return Err(OscError::TypeMismatch);
    }
    debug_assert!(payload.len() >= count * 8);
    unsafe {
        crate::simd::copy_swap_u64_bytes(payload.as_ptr(), dst, count);
    }
    Ok(count)
}

/// A zero-copy decoded OSC argument yielded by [`OscMessage::args`] or [`OscArray::iter`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OscArg<'a> {
    Int(i32),
    Float(f32),
    String(&'a str),
    Blob(&'a [u8]),
    Long(i64),
    Time(OscTime),
    Double(f64),
    Symbol(&'a str),
    Char(char),
    Color(OscColor),
    Midi(OscMidi),
    Bool(bool),
    Nil,
    Inf,
    Array(OscArray<'a>),
}

impl<'a> OscArg<'a> {
    #[inline(always)]
    pub const fn as_int(self) -> Option<i32> {
        match self {
            Self::Int(v) => Some(v),
            _ => None,
        }
    }

    #[inline(always)]
    pub const fn as_float(self) -> Option<f32> {
        match self {
            Self::Float(v) => Some(v),
            _ => None,
        }
    }

    #[inline(always)]
    pub const fn as_str(self) -> Option<&'a str> {
        match self {
            Self::String(v) | Self::Symbol(v) => Some(v),
            _ => None,
        }
    }

    #[inline(always)]
    pub const fn as_blob(self) -> Option<&'a [u8]> {
        match self {
            Self::Blob(v) => Some(v),
            _ => None,
        }
    }

    #[inline(always)]
    pub const fn as_long(self) -> Option<i64> {
        match self {
            Self::Long(v) => Some(v),
            _ => None,
        }
    }

    #[inline(always)]
    pub const fn as_time(self) -> Option<OscTime> {
        match self {
            Self::Time(v) => Some(v),
            _ => None,
        }
    }

    #[inline(always)]
    pub const fn as_double(self) -> Option<f64> {
        match self {
            Self::Double(v) => Some(v),
            _ => None,
        }
    }

    #[inline(always)]
    pub const fn as_char(self) -> Option<char> {
        match self {
            Self::Char(v) => Some(v),
            _ => None,
        }
    }

    #[inline(always)]
    pub const fn as_color(self) -> Option<OscColor> {
        match self {
            Self::Color(v) => Some(v),
            _ => None,
        }
    }

    #[inline(always)]
    pub const fn as_midi(self) -> Option<OscMidi> {
        match self {
            Self::Midi(v) => Some(v),
            _ => None,
        }
    }

    #[inline(always)]
    pub const fn as_bool(self) -> Option<bool> {
        match self {
            Self::Bool(v) => Some(v),
            _ => None,
        }
    }

    #[inline(always)]
    pub const fn as_array(self) -> Option<OscArray<'a>> {
        match self {
            Self::Array(v) => Some(v),
            _ => None,
        }
    }
}

/// Crate-internal infallible streaming iterator over prevalidated OSC arguments.
#[derive(Clone, Copy, Debug)]
pub(crate) struct OscArgs<'a> {
    tags: &'a [u8],
    payload: &'a [u8],
}

#[inline(always)]
unsafe fn read_4_prevalidated(buf: &[u8]) -> ([u8; 4], &[u8]) {
    debug_assert!(buf.len() >= 4);
    unsafe {
        let bytes = core::ptr::read_unaligned(buf.as_ptr() as *const [u8; 4]);
        (bytes, buf.get_unchecked(4..))
    }
}

#[inline(always)]
unsafe fn read_8_prevalidated(buf: &[u8]) -> ([u8; 8], &[u8]) {
    debug_assert!(buf.len() >= 8);
    unsafe {
        let bytes = core::ptr::read_unaligned(buf.as_ptr() as *const [u8; 8]);
        (bytes, buf.get_unchecked(8..))
    }
}

impl<'a> Iterator for OscArgs<'a> {
    type Item = OscArg<'a>;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        let (&tag, rest_tags) = self.tags.split_first()?;
        self.tags = rest_tags;

        // SAFETY: `self.tags` and `self.payload` were fully validated by `decode_udp`.
        unsafe {
            let arg = match tag {
                b'f' => {
                    let (b, r) = read_4_prevalidated(self.payload);
                    self.payload = r;
                    OscArg::Float(f32::from_be_bytes(b))
                }
                b'i' => {
                    let (b, r) = read_4_prevalidated(self.payload);
                    self.payload = r;
                    OscArg::Int(i32::from_be_bytes(b))
                }
                b's' => {
                    if self.tags.is_empty() {
                        let s = read_osc_str_exact_tail(self.payload);
                        self.payload = &[];
                        OscArg::String(s)
                    } else {
                        let (s, r) = read_osc_str_prevalidated(self.payload);
                        self.payload = r;
                        OscArg::String(s)
                    }
                }
                b'b' => {
                    let (v, r) = read_osc_blob_prevalidated(self.payload);
                    self.payload = r;
                    OscArg::Blob(v)
                }
                b'h' => {
                    let (b, r) = read_8_prevalidated(self.payload);
                    self.payload = r;
                    OscArg::Long(i64::from_be_bytes(b))
                }
                b't' => {
                    let (b, r) = read_8_prevalidated(self.payload);
                    self.payload = r;
                    OscArg::Time(OscTime::from_be_bytes(b))
                }
                b'd' => {
                    let (b, r) = read_8_prevalidated(self.payload);
                    self.payload = r;
                    OscArg::Double(f64::from_be_bytes(b))
                }
                b'S' => {
                    if self.tags.is_empty() {
                        let s = read_osc_str_exact_tail(self.payload);
                        self.payload = &[];
                        OscArg::Symbol(s)
                    } else {
                        let (s, r) = read_osc_str_prevalidated(self.payload);
                        self.payload = r;
                        OscArg::Symbol(s)
                    }
                }
                b'c' => {
                    let (b, r) = read_4_prevalidated(self.payload);
                    self.payload = r;
                    OscArg::Char(char::from_u32_unchecked(u32::from_be_bytes(b)))
                }
                b'r' => {
                    let (b, r) = read_4_prevalidated(self.payload);
                    self.payload = r;
                    OscArg::Color(OscColor::from_bytes(b))
                }
                b'm' => {
                    let (b, r) = read_4_prevalidated(self.payload);
                    self.payload = r;
                    OscArg::Midi(OscMidi::from_bytes(b))
                }
                b'T' => OscArg::Bool(true),
                b'F' => OscArg::Bool(false),
                b'N' => OscArg::Nil,
                b'I' => OscArg::Inf,
                b'[' => {
                    let (arr, next_tags, next_payload) =
                        parse_array_prevalidated(self.tags, self.payload);
                    self.tags = next_tags;
                    self.payload = next_payload;
                    OscArg::Array(arr)
                }
                _ => core::hint::unreachable_unchecked(),
            };
            Some(arg)
        }
    }
}

/// Scans past a balanced prevalidated `[ ... ]` array in `tags` and slices its exact payload.
#[inline]
unsafe fn parse_array_prevalidated<'a>(
    tags: &'a [u8],
    payload: &'a [u8],
) -> (OscArray<'a>, &'a [u8], &'a [u8]) {
    let mut depth = 1usize;
    let mut idx = 0usize;
    let mut cur = payload;
    let mut fixed = 0usize;

    unsafe {
        while idx < tags.len() {
            let tag = *tags.get_unchecked(idx);
            let sz = *TAG_FIXED_SIZE.get_unchecked(tag as usize);
            if sz != 0xFF {
                fixed += sz as usize;
                idx += 1;
                continue;
            }
            if fixed > 0 {
                cur = cur.get_unchecked(fixed..);
                fixed = 0;
            }
            match tag {
                b'[' => depth += 1,
                b']' => {
                    depth -= 1;
                    if depth == 0 {
                        let inner_tags = tags.get_unchecked(..idx);
                        let consumed = payload.len() - cur.len();
                        let inner_payload = payload.get_unchecked(..consumed);
                        return (
                            OscArray {
                                type_tags: inner_tags,
                                payload: inner_payload,
                            },
                            tags.get_unchecked(idx + 1..),
                            cur,
                        );
                    }
                }
                b'c' => cur = cur.get_unchecked(4..),
                b's' | b'S' => cur = read_osc_str_prevalidated(cur).1,
                b'b' => cur = read_osc_blob_prevalidated(cur).1,
                _ => core::hint::unreachable_unchecked(),
            }
            idx += 1;
        }
        core::hint::unreachable_unchecked()
    }
}

/// Prevalidated header-only decoder used by `OscBundleIter::next` (avoids O(depth^2) re-validation).
#[inline(always)]
unsafe fn decode_packet_prevalidated(buf: &[u8]) -> OscPacket<'_> {
    debug_assert!(!buf.is_empty());
    unsafe {
        let first = *buf.get_unchecked(0);
        if first == b'/' {
            let (addr, rest) = read_osc_str_prevalidated(buf);
            let (raw_tags, payload) = crate::simd::scan_osc_str_prevalidated(rest);
            let type_tags = raw_tags.get_unchecked(1..);
            OscPacket::Message(OscMessage {
                addr,
                type_tags,
                payload,
                homogeneous_tag: 0,
            })
        } else {
            debug_assert!(buf.len() >= 16);
            let timetag =
                OscTime::from_be_bytes(core::ptr::read_unaligned(buf.as_ptr().add(8) as *const [u8; 8]));
            OscPacket::Bundle(OscBundle {
                timetag,
                elements: buf.get_unchecked(16..),
            })
        }
    }
}

// ============================================================================
// High-speed upfront validation (SIMD homogeneous fast path + LUT fixed accumulator)
// ============================================================================

/// Validates every tag and payload byte, returning `(consumed_payload_bytes, homogeneous_tag)`.
///
/// Handles 0..=4 fixed-size arguments completely inline with zero loops and zero function calls
/// (covering ~95% of real-time OSC traffic), delegating longer/variable messages to the
/// out-of-line general/SIMD validator.
#[inline(always)]
fn validate_tags_and_payload(tags: &[u8], payload: &[u8]) -> Result<(usize, u8)> {
    match tags {
        [] => Ok((0, 0)),
        &[t0] => {
            let s0 = TAG_FIXED_SIZE[t0 as usize];
            if s0 != 0xFF {
                let sz = s0 as usize;
                if sz > payload.len() {
                    return Err(OscError::UnexpectedEof);
                }
                return Ok((sz, t0));
            }
            if t0 == b's' || t0 == b'S' {
                let (_, rest) = read_osc_str(payload)?;
                return Ok((payload.len() - rest.len(), t0));
            }
            validate_tags_and_payload_slow(tags, payload)
        }
        &[t0, t1] => {
            let (s0, s1) = (TAG_FIXED_SIZE[t0 as usize], TAG_FIXED_SIZE[t1 as usize]);
            if ((s0 | s1) & 0x80) == 0 {
                let total = (s0 + s1) as usize;
                if total > payload.len() {
                    return Err(OscError::UnexpectedEof);
                }
                return Ok((total, if t0 == t1 { t0 } else { 0 }));
            }
            validate_tags_and_payload_slow(tags, payload)
        }
        &[t0, t1, t2] => {
            let (s0, s1, s2) = (
                TAG_FIXED_SIZE[t0 as usize],
                TAG_FIXED_SIZE[t1 as usize],
                TAG_FIXED_SIZE[t2 as usize],
            );
            if ((s0 | s1 | s2) & 0x80) == 0 {
                let total = (s0 + s1 + s2) as usize;
                if total > payload.len() {
                    return Err(OscError::UnexpectedEof);
                }
                return Ok((total, 0));
            }
            validate_tags_and_payload_slow(tags, payload)
        }
        &[t0, t1, t2, t3] => {
            let (s0, s1, s2, s3) = (
                TAG_FIXED_SIZE[t0 as usize],
                TAG_FIXED_SIZE[t1 as usize],
                TAG_FIXED_SIZE[t2 as usize],
                TAG_FIXED_SIZE[t3 as usize],
            );
            if ((s0 | s1 | s2 | s3) & 0x80) == 0 {
                let total = (s0 + s1 + s2 + s3) as usize;
                if total > payload.len() {
                    return Err(OscError::UnexpectedEof);
                }
                return Ok((total, 0));
            }
            validate_tags_and_payload_slow(tags, payload)
        }
        _ => validate_tags_and_payload_slow(tags, payload),
    }
}

#[inline(never)]
fn validate_tags_and_payload_slow(tags: &[u8], payload: &[u8]) -> Result<(usize, u8)> {
    // Fast path for long homogeneous fixed-size tag runs (e.g. 1024 floats/ints/doubles/bools):
    // validates all tags in 32-byte SIMD chunks and performs a single payload length check.
    if tags.len() >= 16 {
        let first = tags[0];
        let fixed_sz = TAG_FIXED_SIZE[first as usize];
        if fixed_sz != 0xFF && crate::simd::all_bytes_eq(tags, first) {
            let needed = tags
                .len()
                .checked_mul(fixed_sz as usize)
                .ok_or(OscError::UnexpectedEof)?;
            if needed > payload.len() {
                return Err(OscError::UnexpectedEof);
            }
            return Ok((needed, first));
        }
    }

    let mut cur = payload;
    let mut fixed = 0usize;
    let mut depth = 0usize;

    for &tag in tags {
        let sz = TAG_FIXED_SIZE[tag as usize];
        if sz != 0xFF {
            fixed += sz as usize;
            continue;
        }
        if fixed > 0 {
            if fixed > cur.len() {
                return Err(OscError::UnexpectedEof);
            }
            cur = unsafe { cur.get_unchecked(fixed..) };
            fixed = 0;
        }
        match tag {
            b's' | b'S' => {
                let (_, rest) = read_osc_str(cur)?;
                cur = rest;
            }
            b'b' => {
                let (_, rest) = read_osc_blob(cur)?;
                cur = rest;
            }
            b'c' => {
                let (v, rest) = read_be_u32(cur)?;
                if char::from_u32(v).is_none() {
                    return Err(OscError::InvalidChar(v));
                }
                cur = rest;
            }
            b'[' => depth += 1,
            b']' => {
                if depth == 0 {
                    return Err(OscError::UnmatchedArrayEnd);
                }
                depth -= 1;
            }
            other => return Err(OscError::UnknownTypeTag(other)),
        }
    }

    if depth != 0 {
        return Err(OscError::UnclosedArray);
    }
    if fixed > cur.len() {
        return Err(OscError::UnexpectedEof);
    }
    let consumed = (payload.len() - cur.len()) + fixed;
    Ok((consumed, 0))
}

/// Recursively validates all length-prefixed child packets in a bundle.
#[inline(never)]
fn validate_bundle_elements(mut remaining: &[u8], depth: usize) -> Result<()> {
    while !remaining.is_empty() {
        let (size_bytes, rest) = remaining
            .split_first_chunk::<4>()
            .ok_or(OscError::UnexpectedEof)?;
        let size = i32::from_be_bytes(*size_bytes);
        if size < 0 || (size as usize) > rest.len() {
            return Err(OscError::InvalidBundleElementSize(size));
        }
        let size = size as usize;
        let (elem_buf, next_remaining) =
            unsafe { (rest.get_unchecked(..size), rest.get_unchecked(size..)) };
        validate_packet_exact(elem_buf, depth)?;
        remaining = next_remaining;
    }
    Ok(())
}

/// Validates a bundle child packet, ensuring its encoded size matches the element slice exactly.
#[inline(always)]
fn validate_packet_exact(buf: &[u8], depth: usize) -> Result<()> {
    let &first = buf.first().ok_or(OscError::EmptyPacket)?;
    if first == b'/' {
        let (_, rest) = read_osc_str(buf)?;
        let (raw_tags, payload) = read_osc_bytes_no_ascii(rest)?;
        let (&comma, type_tags) = raw_tags
            .split_first()
            .ok_or(OscError::InvalidTypeTagStart)?;
        if comma != b',' {
            return Err(OscError::InvalidTypeTagStart);
        }
        let (consumed, _) = validate_tags_and_payload(type_tags, payload)?;
        if consumed != payload.len() {
            return Err(OscError::InvalidBundleElementSize(buf.len() as i32));
        }
        Ok(())
    } else if first == b'#' {
        if buf.len() < 16 {
            return Err(OscError::UnexpectedEof);
        }
        if &buf[..8] != b"#bundle\0" {
            return Err(OscError::InvalidHeader);
        }
        if depth >= MAX_BUNDLE_DEPTH {
            return Err(OscError::NestingDepthExceeded);
        }
        validate_bundle_elements(&buf[16..], depth + 1)
    } else {
        Err(OscError::InvalidHeader)
    }
}

/// Decodes and fully validates a single OSC packet (UDP datagram or framed payload)
/// with zero heap allocations.
///
/// Validates the packet header, address UTF-8, type tags, every argument payload
/// (strings, blobs, chars, nested arrays), and all nested bundle elements upfront.
/// Because the returned [`OscPacket`] is guaranteed valid, iterating [`OscMessage::args`],
/// [`OscArray::iter`], and [`OscBundle::packets`] is infallible.
#[inline(always)]
pub fn decode_udp(buf: &[u8]) -> Result<OscPacket<'_>> {
    let &first = buf.first().ok_or(OscError::EmptyPacket)?;
    if first == b'/' {
        let (addr, rest) = read_osc_str(buf)?;
        let (raw_tags, payload) = read_osc_bytes_no_ascii(rest)?;
        let (&comma, type_tags) = raw_tags
            .split_first()
            .ok_or(OscError::InvalidTypeTagStart)?;
        if comma != b',' {
            return Err(OscError::InvalidTypeTagStart);
        }
        let (consumed, homogeneous_tag) = validate_tags_and_payload(type_tags, payload)?;
        // SAFETY: `consumed <= payload.len()`.
        let exact_payload = unsafe { payload.get_unchecked(..consumed) };
        Ok(OscPacket::Message(OscMessage {
            addr,
            type_tags,
            payload: exact_payload,
            homogeneous_tag,
        }))
    } else if first == b'#' {
        if buf.len() < 16 {
            return Err(OscError::UnexpectedEof);
        }
        if &buf[..8] != b"#bundle\0" {
            return Err(OscError::InvalidHeader);
        }
        let elements = &buf[16..];
        validate_bundle_elements(elements, 1)?;
        let timetag = OscTime::from_be_bytes(buf[8..16].try_into().unwrap());
        Ok(OscPacket::Bundle(OscBundle { timetag, elements }))
    } else {
        Err(OscError::InvalidHeader)
    }
}

/// Decodes and fully validates one length-prefixed OSC packet from a TCP stream buffer
/// (OSC 1.0 int32 framing).
///
/// Returns `Ok((remaining_buf, Some(packet)))` when a complete packet is present,
/// or `Ok((buf, None))` when more bytes are needed from the stream.
#[inline]
pub fn decode_tcp(buf: &[u8]) -> Result<(&[u8], Option<OscPacket<'_>>)> {
    let Some((len_bytes, rest)) = buf.split_first_chunk::<4>() else {
        return Ok((buf, None));
    };
    let pkt_len = i32::from_be_bytes(*len_bytes);
    if pkt_len < 0 {
        return Err(OscError::InvalidBundleElementSize(pkt_len));
    }
    let pkt_len = pkt_len as usize;
    if pkt_len > rest.len() {
        return Ok((buf, None));
    }
    let (pkt_buf, remainder) = rest.split_at(pkt_len);
    let pkt = decode_udp(pkt_buf)?;
    Ok((remainder, Some(pkt)))
}

// ============================================================================
// Sealed typed tuple decoding (`OscMessage::decode::<(f32, i32, &str)>()`)
// Uses prevalidated payload reads + O(1) last-string tail extraction!
// ============================================================================

mod sealed {
    use super::*;

    pub(crate) trait DecodeArg<'a>: Sized {
        /// # Safety
        /// `payload` must be valid for the corresponding prevalidated `tag`.
        /// If `IS_LAST` is true, `payload` must end at the exact end of this argument.
        unsafe fn decode_arg<const IS_LAST: bool>(
            tag: u8,
            payload: &'a [u8],
        ) -> Result<(Self, &'a [u8])>;
    }

    pub(crate) trait DecodeArgsSealed<'a>: Sized {
        fn decode_args(tags: &'a [u8], payload: &'a [u8]) -> Result<Self>;
    }

    impl<'a> DecodeArg<'a> for i32 {
        #[inline(always)]
        unsafe fn decode_arg<const IS_LAST: bool>(
            tag: u8,
            payload: &'a [u8],
        ) -> Result<(Self, &'a [u8])> {
            if tag != b'i' {
                return Err(OscError::TypeMismatch);
            }
            let (b, rest) = unsafe { read_4_prevalidated(payload) };
            Ok((i32::from_be_bytes(b), rest))
        }
    }

    impl<'a> DecodeArg<'a> for f32 {
        #[inline(always)]
        unsafe fn decode_arg<const IS_LAST: bool>(
            tag: u8,
            payload: &'a [u8],
        ) -> Result<(Self, &'a [u8])> {
            if tag != b'f' {
                return Err(OscError::TypeMismatch);
            }
            let (b, rest) = unsafe { read_4_prevalidated(payload) };
            Ok((f32::from_be_bytes(b), rest))
        }
    }

    impl<'a> DecodeArg<'a> for &'a str {
        #[inline(always)]
        unsafe fn decode_arg<const IS_LAST: bool>(
            tag: u8,
            payload: &'a [u8],
        ) -> Result<(Self, &'a [u8])> {
            if tag != b's' && tag != b'S' {
                return Err(OscError::TypeMismatch);
            }
            if IS_LAST {
                Ok((unsafe { read_osc_str_exact_tail(payload) }, &[]))
            } else {
                Ok(unsafe { read_osc_str_prevalidated(payload) })
            }
        }
    }

    impl<'a> DecodeArg<'a> for Symbol<'a> {
        #[inline(always)]
        unsafe fn decode_arg<const IS_LAST: bool>(
            tag: u8,
            payload: &'a [u8],
        ) -> Result<(Self, &'a [u8])> {
            if tag != b'S' {
                return Err(OscError::TypeMismatch);
            }
            if IS_LAST {
                Ok((Symbol(unsafe { read_osc_str_exact_tail(payload) }), &[]))
            } else {
                let (s, rest) = unsafe { read_osc_str_prevalidated(payload) };
                Ok((Symbol(s), rest))
            }
        }
    }

    impl<'a> DecodeArg<'a> for &'a [u8] {
        #[inline(always)]
        unsafe fn decode_arg<const IS_LAST: bool>(
            tag: u8,
            payload: &'a [u8],
        ) -> Result<(Self, &'a [u8])> {
            if tag != b'b' {
                return Err(OscError::TypeMismatch);
            }
            Ok(unsafe { read_osc_blob_prevalidated(payload) })
        }
    }

    impl<'a> DecodeArg<'a> for i64 {
        #[inline(always)]
        unsafe fn decode_arg<const IS_LAST: bool>(
            tag: u8,
            payload: &'a [u8],
        ) -> Result<(Self, &'a [u8])> {
            if tag != b'h' {
                return Err(OscError::TypeMismatch);
            }
            let (b, rest) = unsafe { read_8_prevalidated(payload) };
            Ok((i64::from_be_bytes(b), rest))
        }
    }

    impl<'a> DecodeArg<'a> for OscTime {
        #[inline(always)]
        unsafe fn decode_arg<const IS_LAST: bool>(
            tag: u8,
            payload: &'a [u8],
        ) -> Result<(Self, &'a [u8])> {
            if tag != b't' {
                return Err(OscError::TypeMismatch);
            }
            let (b, rest) = unsafe { read_8_prevalidated(payload) };
            Ok((OscTime::from_be_bytes(b), rest))
        }
    }

    impl<'a> DecodeArg<'a> for f64 {
        #[inline(always)]
        unsafe fn decode_arg<const IS_LAST: bool>(
            tag: u8,
            payload: &'a [u8],
        ) -> Result<(Self, &'a [u8])> {
            if tag != b'd' {
                return Err(OscError::TypeMismatch);
            }
            let (b, rest) = unsafe { read_8_prevalidated(payload) };
            Ok((f64::from_be_bytes(b), rest))
        }
    }

    impl<'a> DecodeArg<'a> for char {
        #[inline(always)]
        unsafe fn decode_arg<const IS_LAST: bool>(
            tag: u8,
            payload: &'a [u8],
        ) -> Result<(Self, &'a [u8])> {
            if tag != b'c' {
                return Err(OscError::TypeMismatch);
            }
            let (b, rest) = unsafe { read_4_prevalidated(payload) };
            Ok((unsafe { char::from_u32_unchecked(u32::from_be_bytes(b)) }, rest))
        }
    }

    impl<'a> DecodeArg<'a> for OscColor {
        #[inline(always)]
        unsafe fn decode_arg<const IS_LAST: bool>(
            tag: u8,
            payload: &'a [u8],
        ) -> Result<(Self, &'a [u8])> {
            if tag != b'r' {
                return Err(OscError::TypeMismatch);
            }
            let (b, rest) = unsafe { read_4_prevalidated(payload) };
            Ok((OscColor::from_bytes(b), rest))
        }
    }

    impl<'a> DecodeArg<'a> for OscMidi {
        #[inline(always)]
        unsafe fn decode_arg<const IS_LAST: bool>(
            tag: u8,
            payload: &'a [u8],
        ) -> Result<(Self, &'a [u8])> {
            if tag != b'm' {
                return Err(OscError::TypeMismatch);
            }
            let (b, rest) = unsafe { read_4_prevalidated(payload) };
            Ok((OscMidi::from_bytes(b), rest))
        }
    }

    impl<'a> DecodeArg<'a> for bool {
        #[inline(always)]
        unsafe fn decode_arg<const IS_LAST: bool>(
            tag: u8,
            payload: &'a [u8],
        ) -> Result<(Self, &'a [u8])> {
            match tag {
                b'T' => Ok((true, payload)),
                b'F' => Ok((false, payload)),
                _ => Err(OscError::TypeMismatch),
            }
        }
    }

    impl<'a> DecodeArg<'a> for Nil {
        #[inline(always)]
        unsafe fn decode_arg<const IS_LAST: bool>(
            tag: u8,
            payload: &'a [u8],
        ) -> Result<(Self, &'a [u8])> {
            if tag != b'N' {
                return Err(OscError::TypeMismatch);
            }
            Ok((Nil, payload))
        }
    }

    impl<'a> DecodeArg<'a> for Inf {
        #[inline(always)]
        unsafe fn decode_arg<const IS_LAST: bool>(
            tag: u8,
            payload: &'a [u8],
        ) -> Result<(Self, &'a [u8])> {
            if tag != b'I' {
                return Err(OscError::TypeMismatch);
            }
            Ok((Inf, payload))
        }
    }

    impl<'a> DecodeArgsSealed<'a> for () {
        #[inline(always)]
        fn decode_args(tags: &'a [u8], _payload: &'a [u8]) -> Result<Self> {
            if !tags.is_empty() {
                return Err(OscError::ArgCountMismatch);
            }
            Ok(())
        }
    }

    macro_rules! impl_decode_args_tuple {
        ($count:expr; $(($idx:tt, $T:ident, $var:ident)),+; ($last_idx:tt, $LastT:ident, $last_var:ident)) => {
            impl<'a, $($T: DecodeArg<'a>,)+ $LastT: DecodeArg<'a>> DecodeArgsSealed<'a>
                for ($($T,)+ $LastT,)
            {
                #[inline(always)]
                fn decode_args(tags: &'a [u8], payload: &'a [u8]) -> Result<Self> {
                    if tags.len() != $count {
                        return Err(OscError::ArgCountMismatch);
                    }
                    unsafe {
                        $(
                            let ($var, payload) = $T::decode_arg::<false>(*tags.get_unchecked($idx), payload)?;
                        )+
                        let ($last_var, _) = $LastT::decode_arg::<true>(*tags.get_unchecked($last_idx), payload)?;
                        Ok(($($var,)+ $last_var,))
                    }
                }
            }
            impl<'a, $($T: DecodeArg<'a>,)+ $LastT: DecodeArg<'a>> super::DecodeArgs<'a>
                for ($($T,)+ $LastT,)
            {}
        };
        (1; ($last_idx:tt, $LastT:ident, $last_var:ident)) => {
            impl<'a, $LastT: DecodeArg<'a>> DecodeArgsSealed<'a> for ($LastT,) {
                #[inline(always)]
                fn decode_args(tags: &'a [u8], payload: &'a [u8]) -> Result<Self> {
                    if tags.len() != 1 {
                        return Err(OscError::ArgCountMismatch);
                    }
                    unsafe {
                        let ($last_var, _) = $LastT::decode_arg::<true>(*tags.get_unchecked(0), payload)?;
                        Ok(($last_var,))
                    }
                }
            }
            impl<'a, $LastT: DecodeArg<'a>> super::DecodeArgs<'a> for ($LastT,) {}
        };
    }

    impl<'a> super::DecodeArgs<'a> for () {}

    impl_decode_args_tuple!(1; (0, A, a));
    impl_decode_args_tuple!(2; (0, A, a); (1, B, b));
    impl_decode_args_tuple!(3; (0, A, a), (1, B, b); (2, C, c));
    impl_decode_args_tuple!(4; (0, A, a), (1, B, b), (2, C, c); (3, D, d));
    impl_decode_args_tuple!(5; (0, A, a), (1, B, b), (2, C, c), (3, D, d); (4, E, e));
    impl_decode_args_tuple!(6; (0, A, a), (1, B, b), (2, C, c), (3, D, d), (4, E, e); (5, F, f));
    impl_decode_args_tuple!(7; (0, A, a), (1, B, b), (2, C, c), (3, D, d), (4, E, e), (5, F, f); (6, G, g));
    impl_decode_args_tuple!(8; (0, A, a), (1, B, b), (2, C, c), (3, D, d), (4, E, e), (5, F, f), (6, G, g); (7, H, h));
    impl_decode_args_tuple!(9; (0, A, a), (1, B, b), (2, C, c), (3, D, d), (4, E, e), (5, F, f), (6, G, g), (7, H, h); (8, I, i));
    impl_decode_args_tuple!(10; (0, A, a), (1, B, b), (2, C, c), (3, D, d), (4, E, e), (5, F, f), (6, G, g), (7, H, h), (8, I, i); (9, J, j));
    impl_decode_args_tuple!(11; (0, A, a), (1, B, b), (2, C, c), (3, D, d), (4, E, e), (5, F, f), (6, G, g), (7, H, h), (8, I, i), (9, J, j); (10, K, k));
    impl_decode_args_tuple!(12; (0, A, a), (1, B, b), (2, C, c), (3, D, d), (4, E, e), (5, F, f), (6, G, g), (7, H, h), (8, I, i), (9, J, j), (10, K, k); (11, L, l));
}

/// Sealed trait for decoding all arguments of an [`OscMessage`] into a statically typed tuple.
#[allow(private_bounds)]
pub trait DecodeArgs<'a>: sealed::DecodeArgsSealed<'a> {}
