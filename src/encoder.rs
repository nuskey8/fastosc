#[cfg(feature = "alloc")]
extern crate alloc;

#[cfg(feature = "alloc")]
use alloc::vec::Vec;
use core::ptr;

use crate::error::{OscError, Result};
use crate::types::{Inf, Nil, OscColor, OscMidi, OscPacketRef, OscTime, OscValue, Symbol};
use crate::wire::{padded_blob_len, padded_str_len};

/// Crate-internal unchecked cursor writing directly into a pre-validated contiguous byte region.
///
/// Safety invariant: every caller MUST ensure the underlying buffer has at least
/// as many bytes available as all subsequent writes combined, and every byte in the
/// written span is initialized before exposing the region as `&[u8]`.
pub(crate) struct RawWriter {
    cur: *mut u8,
}

impl RawWriter {
    #[inline(always)]
    unsafe fn new(ptr: *mut u8) -> Self {
        Self { cur: ptr }
    }

    #[inline(always)]
    unsafe fn write_u8(&mut self, b: u8) {
        unsafe {
            *self.cur = b;
            self.cur = self.cur.add(1);
        }
    }

    #[inline(always)]
    unsafe fn write_bytes(&mut self, src: &[u8]) {
        let len = src.len();
        unsafe {
            ptr::copy_nonoverlapping(src.as_ptr(), self.cur, len);
            self.cur = self.cur.add(len);
        }
    }

    #[inline(always)]
    unsafe fn write_u32_be(&mut self, v: u32) {
        unsafe {
            ptr::write_unaligned(self.cur as *mut [u8; 4], v.to_be_bytes());
            self.cur = self.cur.add(4);
        }
    }

    #[inline(always)]
    unsafe fn write_i32_be(&mut self, v: i32) {
        unsafe {
            ptr::write_unaligned(self.cur as *mut [u8; 4], v.to_be_bytes());
            self.cur = self.cur.add(4);
        }
    }

    #[inline(always)]
    unsafe fn write_i64_be(&mut self, v: i64) {
        unsafe {
            ptr::write_unaligned(self.cur as *mut [u8; 8], v.to_be_bytes());
            self.cur = self.cur.add(8);
        }
    }

    #[inline(always)]
    unsafe fn write_f32_be(&mut self, v: f32) {
        unsafe {
            ptr::write_unaligned(self.cur as *mut [u8; 4], v.to_be_bytes());
            self.cur = self.cur.add(4);
        }
    }

    #[inline(always)]
    unsafe fn write_f64_be(&mut self, v: f64) {
        unsafe {
            ptr::write_unaligned(self.cur as *mut [u8; 8], v.to_be_bytes());
            self.cur = self.cur.add(8);
        }
    }

    #[inline(always)]
    unsafe fn write_osc_str(&mut self, s: &str) {
        let bytes = s.as_bytes();
        let len = bytes.len();
        let padded = padded_str_len(len);
        unsafe {
            if len < 4 {
                ptr::write_unaligned(self.cur as *mut u32, 0);
                let src = bytes.as_ptr();
                if len >= 1 {
                    *self.cur = *src;
                }
                if len >= 2 {
                    *self.cur.add(1) = *src.add(1);
                }
                if len == 3 {
                    *self.cur.add(2) = *src.add(2);
                }
                self.cur = self.cur.add(4);
                return;
            }
            ptr::write_unaligned(self.cur.add(padded - 4) as *mut u32, 0);
            if len <= 16 {
                let src = bytes.as_ptr();
                if len >= 8 {
                    let head = ptr::read_unaligned(src as *const u64);
                    let tail = ptr::read_unaligned(src.add(len - 8) as *const u64);
                    ptr::write_unaligned(self.cur as *mut u64, head);
                    ptr::write_unaligned(self.cur.add(len - 8) as *mut u64, tail);
                } else {
                    let head = ptr::read_unaligned(src as *const u32);
                    let tail = ptr::read_unaligned(src.add(len - 4) as *const u32);
                    ptr::write_unaligned(self.cur as *mut u32, head);
                    ptr::write_unaligned(self.cur.add(len - 4) as *mut u32, tail);
                }
            } else {
                #[cfg(feature = "simd")]
                {
                    if len <= 32 {
                        let src = bytes.as_ptr();
                        let head = core::simd::u8x16::from_array(ptr::read_unaligned(
                            src as *const [u8; 16],
                        ));
                        ptr::write_unaligned(self.cur as *mut [u8; 16], head.to_array());
                        if len <= 20 {
                            let tail = ptr::read_unaligned(src.add(len - 4) as *const u32);
                            ptr::write_unaligned(self.cur.add(len - 4) as *mut u32, tail);
                        } else if len <= 24 {
                            let tail = ptr::read_unaligned(src.add(len - 8) as *const u64);
                            ptr::write_unaligned(self.cur.add(len - 8) as *mut u64, tail);
                        } else {
                            let tail = core::simd::u8x16::from_array(ptr::read_unaligned(
                                src.add(len - 16) as *const [u8; 16],
                            ));
                            ptr::write_unaligned(
                                self.cur.add(len - 16) as *mut [u8; 16],
                                tail.to_array(),
                            );
                        }
                        self.cur = self.cur.add(padded);
                        return;
                    }
                    if len <= 64 {
                        let src = bytes.as_ptr();
                        let head = core::simd::u8x32::from_array(ptr::read_unaligned(
                            src as *const [u8; 32],
                        ));
                        let tail = core::simd::u8x32::from_array(ptr::read_unaligned(
                            src.add(len - 32) as *const [u8; 32],
                        ));
                        ptr::write_unaligned(self.cur as *mut [u8; 32], head.to_array());
                        ptr::write_unaligned(
                            self.cur.add(len - 32) as *mut [u8; 32],
                            tail.to_array(),
                        );
                        self.cur = self.cur.add(padded);
                        return;
                    }
                }
                ptr::copy_nonoverlapping(bytes.as_ptr(), self.cur, len);
            }
            self.cur = self.cur.add(padded);
        }
    }

    #[inline(always)]
    unsafe fn write_osc_blob(&mut self, blob: &[u8]) {
        let len = blob.len();
        let padded = padded_blob_len(len);
        unsafe {
            self.write_u32_be(len as u32);
            if padded > 0 {
                ptr::write_unaligned(self.cur.add(padded - 4) as *mut u32, 0);
                ptr::copy_nonoverlapping(blob.as_ptr(), self.cur, len);
                self.cur = self.cur.add(padded);
            }
        }
    }

    #[inline(always)]
    unsafe fn write_str_nul_padding(&mut self, raw_len: usize) {
        let pad = 4 - (raw_len & 3);
        unsafe {
            let mut i = 0;
            while i < pad {
                *self.cur.add(i) = 0;
                i += 1;
            }
            self.cur = self.cur.add(pad);
        }
    }
}

// ============================================================================
// Size computation for dynamic OscPacketRef
// ============================================================================

#[cold]
#[inline(never)]
fn value_sizes_array(items: &[OscValue<'_>]) -> (usize, usize) {
    let mut tag_len = 2;
    let mut data_len = 0;
    for item in items {
        let (t, d) = value_sizes(item);
        tag_len += t;
        data_len += d;
    }
    (tag_len, data_len)
}

#[inline(always)]
fn value_sizes(v: &OscValue<'_>) -> (usize, usize) {
    match *v {
        OscValue::Int(_)
        | OscValue::Float(_)
        | OscValue::Char(_)
        | OscValue::Color(_)
        | OscValue::Midi(_) => (1, 4),
        OscValue::Long(_) | OscValue::Time(_) | OscValue::Double(_) => (1, 8),
        OscValue::String(s) | OscValue::Symbol(s) => (1, padded_str_len(s.len())),
        OscValue::Blob(b) => (1, 4 + padded_blob_len(b.len())),
        OscValue::Bool(_) | OscValue::Nil | OscValue::Inf => (1, 0),
        OscValue::Array(items) => value_sizes_array(items),
    }
}

/// Computes the exact encoded byte length of an [`OscPacketRef`].
#[inline]
pub fn packet_encoded_size(packet: &OscPacketRef<'_>) -> usize {
    match *packet {
        OscPacketRef::Message { addr, args } => {
            let addr_len = padded_str_len(addr.len());
            let mut tag_len = 1usize;
            let mut data_len = 0usize;
            for arg in args {
                let (t, d) = value_sizes(arg);
                tag_len += t;
                data_len += d;
            }
            addr_len + padded_str_len(tag_len) + data_len
        }
        OscPacketRef::Bundle { packets, .. } => {
            let mut total = 16;
            for pkt in packets {
                total += 4 + packet_encoded_size(pkt);
            }
            total
        }
    }
}

#[cold]
#[inline(never)]
unsafe fn write_value_data_array(w: &mut RawWriter, items: &[OscValue<'_>]) {
    unsafe {
        for item in items {
            write_value_data(w, item);
        }
    }
}

#[inline(always)]
unsafe fn write_value_data(w: &mut RawWriter, v: &OscValue<'_>) {
    unsafe {
        match *v {
            OscValue::Int(x) => w.write_i32_be(x),
            OscValue::Float(x) => w.write_f32_be(x),
            OscValue::String(s) | OscValue::Symbol(s) => w.write_osc_str(s),
            OscValue::Blob(b) => w.write_osc_blob(b),
            OscValue::Long(x) => w.write_i64_be(x),
            OscValue::Time(t) => w.write_bytes(&t.to_be_bytes()),
            OscValue::Double(x) => w.write_f64_be(x),
            OscValue::Char(c) => w.write_u32_be(c as u32),
            OscValue::Color(c) => w.write_bytes(&c.to_bytes()),
            OscValue::Midi(m) => w.write_bytes(&m.to_bytes()),
            OscValue::Bool(_) | OscValue::Nil | OscValue::Inf => {}
            OscValue::Array(items) => write_value_data_array(w, items),
        }
    }
}

// ============================================================================
// True 2-pass dynamic encoders
// ============================================================================

#[inline(always)]
fn push_slice_byte(dst: &mut [u8], pos: &mut usize, b: u8) -> Result<()> {
    if *pos >= dst.len() {
        return Err(OscError::BufferTooSmall {
            required: *pos + 1,
            available: dst.len(),
        });
    }
    dst[*pos] = b;
    *pos += 1;
    Ok(())
}

#[cold]
#[inline(never)]
fn slice_write_array_tags(
    dst: &mut [u8],
    pos: &mut usize,
    data_len: &mut usize,
    items: &[OscValue<'_>],
) -> Result<()> {
    push_slice_byte(dst, pos, b'[')?;
    for item in items {
        match *item {
            OscValue::Int(_) => {
                push_slice_byte(dst, pos, b'i')?;
                *data_len += 4;
            }
            OscValue::Float(_) => {
                push_slice_byte(dst, pos, b'f')?;
                *data_len += 4;
            }
            OscValue::String(s) => {
                push_slice_byte(dst, pos, b's')?;
                *data_len += padded_str_len(s.len());
            }
            OscValue::Blob(b) => {
                push_slice_byte(dst, pos, b'b')?;
                *data_len += 4 + padded_blob_len(b.len());
            }
            OscValue::Long(_) => {
                push_slice_byte(dst, pos, b'h')?;
                *data_len += 8;
            }
            OscValue::Time(_) => {
                push_slice_byte(dst, pos, b't')?;
                *data_len += 8;
            }
            OscValue::Double(_) => {
                push_slice_byte(dst, pos, b'd')?;
                *data_len += 8;
            }
            OscValue::Symbol(s) => {
                push_slice_byte(dst, pos, b'S')?;
                *data_len += padded_str_len(s.len());
            }
            OscValue::Char(_) => {
                push_slice_byte(dst, pos, b'c')?;
                *data_len += 4;
            }
            OscValue::Color(_) => {
                push_slice_byte(dst, pos, b'r')?;
                *data_len += 4;
            }
            OscValue::Midi(_) => {
                push_slice_byte(dst, pos, b'm')?;
                *data_len += 4;
            }
            OscValue::Bool(b) => {
                push_slice_byte(dst, pos, if b { b'T' } else { b'F' })?;
            }
            OscValue::Nil => {
                push_slice_byte(dst, pos, b'N')?;
            }
            OscValue::Inf => {
                push_slice_byte(dst, pos, b'I')?;
            }
            OscValue::Array(sub) => {
                slice_write_array_tags(dst, pos, data_len, sub)?;
            }
        }
    }
    push_slice_byte(dst, pos, b']')?;
    Ok(())
}

#[inline]
fn encode_message_ref_to_slice(addr: &str, args: &[OscValue<'_>], dst: &mut [u8]) -> Result<usize> {
    let addr_padded = padded_str_len(addr.len());
    let min_header = addr_padded + padded_str_len(1 + args.len());
    if min_header > dst.len() {
        return Err(OscError::BufferTooSmall {
            required: min_header,
            available: dst.len(),
        });
    }

    let start_ptr = dst.as_mut_ptr();
    let mut pos = addr_padded;
    unsafe {
        let mut w = RawWriter::new(start_ptr);
        w.write_osc_str(addr);
        *start_ptr.add(pos) = b',';
    }
    pos += 1;

    let mut data_len = 0usize;
    let mut has_array = false;
    for arg in args {
        if has_array && pos >= dst.len() {
            return Err(OscError::BufferTooSmall {
                required: pos + 1,
                available: dst.len(),
            });
        }
        let tag = match *arg {
            OscValue::Int(_) => {
                data_len += 4;
                b'i'
            }
            OscValue::Float(_) => {
                data_len += 4;
                b'f'
            }
            OscValue::String(s) => {
                data_len += padded_str_len(s.len());
                b's'
            }
            OscValue::Blob(b) => {
                data_len += 4 + padded_blob_len(b.len());
                b'b'
            }
            OscValue::Long(_) => {
                data_len += 8;
                b'h'
            }
            OscValue::Time(_) => {
                data_len += 8;
                b't'
            }
            OscValue::Double(_) => {
                data_len += 8;
                b'd'
            }
            OscValue::Symbol(s) => {
                data_len += padded_str_len(s.len());
                b'S'
            }
            OscValue::Char(_) => {
                data_len += 4;
                b'c'
            }
            OscValue::Color(_) => {
                data_len += 4;
                b'r'
            }
            OscValue::Midi(_) => {
                data_len += 4;
                b'm'
            }
            OscValue::Bool(true) => b'T',
            OscValue::Bool(false) => b'F',
            OscValue::Nil => b'N',
            OscValue::Inf => b'I',
            OscValue::Array(items) => {
                has_array = true;
                slice_write_array_tags(dst, &mut pos, &mut data_len, items)?;
                continue;
            }
        };
        unsafe {
            *start_ptr.add(pos) = tag;
        }
        pos += 1;
    }

    let raw_tag_len = pos - addr_padded;
    let pad = 4 - (raw_tag_len & 3);
    let total = pos + pad + data_len;
    if total > dst.len() {
        return Err(OscError::BufferTooSmall {
            required: total,
            available: dst.len(),
        });
    }

    unsafe {
        let mut w = RawWriter::new(start_ptr.add(pos));
        w.write_str_nul_padding(raw_tag_len);
        if data_len > 0 {
            for arg in args {
                write_value_data(&mut w, arg);
            }
        }
        debug_assert_eq!(w.cur.offset_from(start_ptr) as usize, total);
    }

    Ok(total)
}

#[inline]
fn encode_bundle_ref_to_slice(
    timetag: OscTime,
    packets: &[OscPacketRef<'_>],
    dst: &mut [u8],
) -> Result<usize> {
    if dst.len() < 16 {
        return Err(OscError::BufferTooSmall {
            required: 16,
            available: dst.len(),
        });
    }
    dst[..8].copy_from_slice(b"#bundle\0");
    dst[8..16].copy_from_slice(&timetag.to_be_bytes());
    let mut pos = 16;
    for child in packets {
        if dst.len() - pos < 4 {
            return Err(OscError::BufferTooSmall {
                required: pos + 4,
                available: dst.len(),
            });
        }
        let len_pos = pos;
        pos += 4;
        let child_len = encode_packet(&mut dst[pos..], child)?;
        dst[len_pos..len_pos + 4].copy_from_slice(&(child_len as u32).to_be_bytes());
        pos += child_len;
    }
    Ok(pos)
}

/// Encodes an [`OscPacketRef`] directly into a caller-provided byte slice with zero allocations.
///
/// For performance, message addresses and string arguments are written as-is without scanning for
/// leading `'/'` or interior NUL (`'\0'`) bytes; callers should pass valid OSC addresses and
/// NUL-free strings (see [`verify_address`](crate::verify_address)).
///
/// Returns the number of bytes written.
#[inline]
pub fn encode_packet(dst: &mut [u8], packet: &OscPacketRef<'_>) -> Result<usize> {
    match *packet {
        OscPacketRef::Message { addr, args } => encode_message_ref_to_slice(addr, args, dst),
        OscPacketRef::Bundle { timetag, packets } => {
            encode_bundle_ref_to_slice(timetag, packets, dst)
        }
    }
}

#[cfg(feature = "alloc")]
#[cold]
#[inline(never)]
fn vec_write_array_tags(buf: &mut Vec<u8>, data_len: &mut usize, items: &[OscValue<'_>]) {
    buf.push(b'[');
    for item in items {
        match *item {
            OscValue::Int(_) => {
                buf.push(b'i');
                *data_len += 4;
            }
            OscValue::Float(_) => {
                buf.push(b'f');
                *data_len += 4;
            }
            OscValue::String(s) => {
                buf.push(b's');
                *data_len += padded_str_len(s.len());
            }
            OscValue::Blob(b) => {
                buf.push(b'b');
                *data_len += 4 + padded_blob_len(b.len());
            }
            OscValue::Long(_) => {
                buf.push(b'h');
                *data_len += 8;
            }
            OscValue::Time(_) => {
                buf.push(b't');
                *data_len += 8;
            }
            OscValue::Double(_) => {
                buf.push(b'd');
                *data_len += 8;
            }
            OscValue::Symbol(s) => {
                buf.push(b'S');
                *data_len += padded_str_len(s.len());
            }
            OscValue::Char(_) => {
                buf.push(b'c');
                *data_len += 4;
            }
            OscValue::Color(_) => {
                buf.push(b'r');
                *data_len += 4;
            }
            OscValue::Midi(_) => {
                buf.push(b'm');
                *data_len += 4;
            }
            OscValue::Bool(b) => buf.push(if b { b'T' } else { b'F' }),
            OscValue::Nil => buf.push(b'N'),
            OscValue::Inf => buf.push(b'I'),
            OscValue::Array(sub) => vec_write_array_tags(buf, data_len, sub),
        }
    }
    buf.push(b']');
}

#[cfg(feature = "alloc")]
#[inline]
fn encode_message_ref_into_vec(addr: &str, args: &[OscValue<'_>], buf: &mut Vec<u8>) -> usize {
    let start_len = buf.len();
    let addr_padded = padded_str_len(addr.len());
    let tags_est = padded_str_len(1 + args.len());
    buf.reserve(addr_padded + tags_est + args.len() * 4);

    unsafe {
        let base = buf.as_mut_ptr().add(start_len);
        let mut w = RawWriter::new(base);
        w.write_osc_str(addr);
        w.write_u8(b',');

        let mut data_len = 0usize;
        let mut tag_count = 1usize;
        let mut idx = 0usize;

        while idx < args.len() {
            let tag = match args[idx] {
                OscValue::Int(_) => {
                    data_len += 4;
                    b'i'
                }
                OscValue::Float(_) => {
                    data_len += 4;
                    b'f'
                }
                OscValue::String(s) => {
                    data_len += padded_str_len(s.len());
                    b's'
                }
                OscValue::Blob(b) => {
                    data_len += 4 + padded_blob_len(b.len());
                    b'b'
                }
                OscValue::Long(_) => {
                    data_len += 8;
                    b'h'
                }
                OscValue::Time(_) => {
                    data_len += 8;
                    b't'
                }
                OscValue::Double(_) => {
                    data_len += 8;
                    b'd'
                }
                OscValue::Symbol(s) => {
                    data_len += padded_str_len(s.len());
                    b'S'
                }
                OscValue::Char(_) => {
                    data_len += 4;
                    b'c'
                }
                OscValue::Color(_) => {
                    data_len += 4;
                    b'r'
                }
                OscValue::Midi(_) => {
                    data_len += 4;
                    b'm'
                }
                OscValue::Bool(true) => b'T',
                OscValue::Bool(false) => b'F',
                OscValue::Nil => b'N',
                OscValue::Inf => b'I',
                OscValue::Array(_) => {
                    buf.set_len(start_len + addr_padded + tag_count);
                    for remaining_arg in &args[idx..] {
                        match *remaining_arg {
                            OscValue::Int(_) => {
                                buf.push(b'i');
                                data_len += 4;
                            }
                            OscValue::Float(_) => {
                                buf.push(b'f');
                                data_len += 4;
                            }
                            OscValue::String(s) => {
                                buf.push(b's');
                                data_len += padded_str_len(s.len());
                            }
                            OscValue::Blob(b) => {
                                buf.push(b'b');
                                data_len += 4 + padded_blob_len(b.len());
                            }
                            OscValue::Long(_) => {
                                buf.push(b'h');
                                data_len += 8;
                            }
                            OscValue::Time(_) => {
                                buf.push(b't');
                                data_len += 8;
                            }
                            OscValue::Double(_) => {
                                buf.push(b'd');
                                data_len += 8;
                            }
                            OscValue::Symbol(s) => {
                                buf.push(b'S');
                                data_len += padded_str_len(s.len());
                            }
                            OscValue::Char(_) => {
                                buf.push(b'c');
                                data_len += 4;
                            }
                            OscValue::Color(_) => {
                                buf.push(b'r');
                                data_len += 4;
                            }
                            OscValue::Midi(_) => {
                                buf.push(b'm');
                                data_len += 4;
                            }
                            OscValue::Bool(b) => buf.push(if b { b'T' } else { b'F' }),
                            OscValue::Nil => buf.push(b'N'),
                            OscValue::Inf => buf.push(b'I'),
                            OscValue::Array(items) => {
                                vec_write_array_tags(buf, &mut data_len, items)
                            }
                        }
                    }
                    let raw_tag_len = buf.len() - (start_len + addr_padded);
                    let pad = 4 - (raw_tag_len & 3);
                    buf.reserve(pad + data_len);
                    let payload_start = buf.len();
                    let mut w2 = RawWriter::new(buf.as_mut_ptr().add(payload_start));
                    w2.write_str_nul_padding(raw_tag_len);
                    if data_len > 0 {
                        for arg in args {
                            write_value_data(&mut w2, arg);
                        }
                    }
                    buf.set_len(payload_start + pad + data_len);
                    return buf.len() - start_len;
                }
            };
            w.write_u8(tag);
            tag_count += 1;
            idx += 1;
        }

        w.write_str_nul_padding(tag_count);
        let header_len = addr_padded + padded_str_len(tag_count);
        buf.set_len(start_len + header_len);

        if data_len > 0 {
            buf.reserve(data_len);
            let mut w2 = RawWriter::new(buf.as_mut_ptr().add(start_len + header_len));
            for arg in args {
                write_value_data(&mut w2, arg);
            }
            buf.set_len(start_len + header_len + data_len);
        }
        header_len + data_len
    }
}

#[cfg(feature = "alloc")]
#[inline]
fn encode_bundle_ref_into_vec(
    timetag: OscTime,
    packets: &[OscPacketRef<'_>],
    buf: &mut Vec<u8>,
) -> usize {
    let start_len = buf.len();
    buf.reserve(16 + packets.len() * 32);
    buf.extend_from_slice(b"#bundle\0");
    buf.extend_from_slice(&timetag.to_be_bytes());
    for child in packets {
        let len_pos = buf.len();
        buf.extend_from_slice(&[0u8; 4]);
        let child_len = encode_packet_into_vec(buf, child);
        buf[len_pos..len_pos + 4].copy_from_slice(&(child_len as u32).to_be_bytes());
    }
    buf.len() - start_len
}

/// Appends an encoded [`OscPacketRef`] into `buf` using a fast 2-pass encoder.
///
/// Returns the number of bytes appended.
#[cfg(feature = "alloc")]
#[inline]
pub fn encode_packet_into_vec(buf: &mut Vec<u8>, packet: &OscPacketRef<'_>) -> usize {
    match *packet {
        OscPacketRef::Message { addr, args } => encode_message_ref_into_vec(addr, args, buf),
        OscPacketRef::Bundle { timetag, packets } => {
            encode_bundle_ref_into_vec(timetag, packets, buf)
        }
    }
}

/// Encodes an [`OscPacketRef`] into a newly allocated `Vec<u8>`.
#[cfg(feature = "alloc")]
#[inline]
pub fn encode_packet_to_vec(packet: &OscPacketRef<'_>) -> Vec<u8> {
    let mut buf = Vec::new();
    encode_packet_into_vec(&mut buf, packet);
    buf
}

// ============================================================================
// Sealed statically typed tuple & homogeneous slice encoding (`EncodeArgs`)
// ============================================================================

mod sealed {
    use super::*;

    pub(crate) trait EncodeArg {
        fn tag_len(&self) -> usize;
        fn data_len(&self) -> usize;
        unsafe fn write_tag(&self, w: &mut RawWriter);
        unsafe fn write_data(&self, w: &mut RawWriter);
    }

    pub(crate) trait EncodeArgsSealed {
        fn args_sizes(&self) -> (usize, usize);
        unsafe fn write_tags(&self, w: &mut RawWriter);
        unsafe fn write_data(&self, w: &mut RawWriter);
    }

    impl EncodeArg for i32 {
        #[inline(always)]
        fn tag_len(&self) -> usize {
            1
        }
        #[inline(always)]
        fn data_len(&self) -> usize {
            4
        }
        #[inline(always)]
        unsafe fn write_tag(&self, w: &mut RawWriter) {
            unsafe { w.write_u8(b'i') }
        }
        #[inline(always)]
        unsafe fn write_data(&self, w: &mut RawWriter) {
            unsafe { w.write_i32_be(*self) }
        }
    }

    impl EncodeArg for f32 {
        #[inline(always)]
        fn tag_len(&self) -> usize {
            1
        }
        #[inline(always)]
        fn data_len(&self) -> usize {
            4
        }
        #[inline(always)]
        unsafe fn write_tag(&self, w: &mut RawWriter) {
            unsafe { w.write_u8(b'f') }
        }
        #[inline(always)]
        unsafe fn write_data(&self, w: &mut RawWriter) {
            unsafe { w.write_f32_be(*self) }
        }
    }

    impl EncodeArg for &str {
        #[inline(always)]
        fn tag_len(&self) -> usize {
            1
        }
        #[inline(always)]
        fn data_len(&self) -> usize {
            padded_str_len(self.len())
        }
        #[inline(always)]
        unsafe fn write_tag(&self, w: &mut RawWriter) {
            unsafe { w.write_u8(b's') }
        }
        #[inline(always)]
        unsafe fn write_data(&self, w: &mut RawWriter) {
            unsafe { w.write_osc_str(self) }
        }
    }

    #[cfg(feature = "alloc")]
    impl EncodeArg for alloc::string::String {
        #[inline(always)]
        fn tag_len(&self) -> usize {
            1
        }
        #[inline(always)]
        fn data_len(&self) -> usize {
            padded_str_len(self.len())
        }
        #[inline(always)]
        unsafe fn write_tag(&self, w: &mut RawWriter) {
            unsafe { w.write_u8(b's') }
        }
        #[inline(always)]
        unsafe fn write_data(&self, w: &mut RawWriter) {
            unsafe { w.write_osc_str(self.as_str()) }
        }
    }

    impl EncodeArg for Symbol<'_> {
        #[inline(always)]
        fn tag_len(&self) -> usize {
            1
        }
        #[inline(always)]
        fn data_len(&self) -> usize {
            padded_str_len(self.0.len())
        }
        #[inline(always)]
        unsafe fn write_tag(&self, w: &mut RawWriter) {
            unsafe { w.write_u8(b'S') }
        }
        #[inline(always)]
        unsafe fn write_data(&self, w: &mut RawWriter) {
            unsafe { w.write_osc_str(self.0) }
        }
    }

    impl EncodeArg for &[u8] {
        #[inline(always)]
        fn tag_len(&self) -> usize {
            1
        }
        #[inline(always)]
        fn data_len(&self) -> usize {
            4 + padded_blob_len(self.len())
        }
        #[inline(always)]
        unsafe fn write_tag(&self, w: &mut RawWriter) {
            unsafe { w.write_u8(b'b') }
        }
        #[inline(always)]
        unsafe fn write_data(&self, w: &mut RawWriter) {
            unsafe { w.write_osc_blob(self) }
        }
    }

    impl EncodeArg for i64 {
        #[inline(always)]
        fn tag_len(&self) -> usize {
            1
        }
        #[inline(always)]
        fn data_len(&self) -> usize {
            8
        }
        #[inline(always)]
        unsafe fn write_tag(&self, w: &mut RawWriter) {
            unsafe { w.write_u8(b'h') }
        }
        #[inline(always)]
        unsafe fn write_data(&self, w: &mut RawWriter) {
            unsafe { w.write_i64_be(*self) }
        }
    }

    impl EncodeArg for OscTime {
        #[inline(always)]
        fn tag_len(&self) -> usize {
            1
        }
        #[inline(always)]
        fn data_len(&self) -> usize {
            8
        }
        #[inline(always)]
        unsafe fn write_tag(&self, w: &mut RawWriter) {
            unsafe { w.write_u8(b't') }
        }
        #[inline(always)]
        unsafe fn write_data(&self, w: &mut RawWriter) {
            unsafe { w.write_bytes(&self.to_be_bytes()) }
        }
    }

    impl EncodeArg for f64 {
        #[inline(always)]
        fn tag_len(&self) -> usize {
            1
        }
        #[inline(always)]
        fn data_len(&self) -> usize {
            8
        }
        #[inline(always)]
        unsafe fn write_tag(&self, w: &mut RawWriter) {
            unsafe { w.write_u8(b'd') }
        }
        #[inline(always)]
        unsafe fn write_data(&self, w: &mut RawWriter) {
            unsafe { w.write_f64_be(*self) }
        }
    }

    impl EncodeArg for char {
        #[inline(always)]
        fn tag_len(&self) -> usize {
            1
        }
        #[inline(always)]
        fn data_len(&self) -> usize {
            4
        }
        #[inline(always)]
        unsafe fn write_tag(&self, w: &mut RawWriter) {
            unsafe { w.write_u8(b'c') }
        }
        #[inline(always)]
        unsafe fn write_data(&self, w: &mut RawWriter) {
            unsafe { w.write_u32_be(*self as u32) }
        }
    }

    impl EncodeArg for OscColor {
        #[inline(always)]
        fn tag_len(&self) -> usize {
            1
        }
        #[inline(always)]
        fn data_len(&self) -> usize {
            4
        }
        #[inline(always)]
        unsafe fn write_tag(&self, w: &mut RawWriter) {
            unsafe { w.write_u8(b'r') }
        }
        #[inline(always)]
        unsafe fn write_data(&self, w: &mut RawWriter) {
            unsafe { w.write_bytes(&self.to_bytes()) }
        }
    }

    impl EncodeArg for OscMidi {
        #[inline(always)]
        fn tag_len(&self) -> usize {
            1
        }
        #[inline(always)]
        fn data_len(&self) -> usize {
            4
        }
        #[inline(always)]
        unsafe fn write_tag(&self, w: &mut RawWriter) {
            unsafe { w.write_u8(b'm') }
        }
        #[inline(always)]
        unsafe fn write_data(&self, w: &mut RawWriter) {
            unsafe { w.write_bytes(&self.to_bytes()) }
        }
    }

    impl EncodeArg for bool {
        #[inline(always)]
        fn tag_len(&self) -> usize {
            1
        }
        #[inline(always)]
        fn data_len(&self) -> usize {
            0
        }
        #[inline(always)]
        unsafe fn write_tag(&self, w: &mut RawWriter) {
            unsafe { w.write_u8(if *self { b'T' } else { b'F' }) }
        }
        #[inline(always)]
        unsafe fn write_data(&self, _w: &mut RawWriter) {}
    }

    impl EncodeArg for Nil {
        #[inline(always)]
        fn tag_len(&self) -> usize {
            1
        }
        #[inline(always)]
        fn data_len(&self) -> usize {
            0
        }
        #[inline(always)]
        unsafe fn write_tag(&self, w: &mut RawWriter) {
            unsafe { w.write_u8(b'N') }
        }
        #[inline(always)]
        unsafe fn write_data(&self, _w: &mut RawWriter) {}
    }

    impl EncodeArg for Inf {
        #[inline(always)]
        fn tag_len(&self) -> usize {
            1
        }
        #[inline(always)]
        fn data_len(&self) -> usize {
            0
        }
        #[inline(always)]
        unsafe fn write_tag(&self, w: &mut RawWriter) {
            unsafe { w.write_u8(b'I') }
        }
        #[inline(always)]
        unsafe fn write_data(&self, _w: &mut RawWriter) {}
    }

    #[cold]
    #[inline(never)]
    unsafe fn write_value_tag_array(w: &mut RawWriter, items: &[OscValue<'_>]) {
        unsafe {
            w.write_u8(b'[');
            for item in items {
                item.write_tag(w);
            }
            w.write_u8(b']');
        }
    }

    impl EncodeArg for OscValue<'_> {
        #[inline(always)]
        fn tag_len(&self) -> usize {
            value_sizes(self).0
        }
        #[inline(always)]
        fn data_len(&self) -> usize {
            value_sizes(self).1
        }
        #[inline(always)]
        unsafe fn write_tag(&self, w: &mut RawWriter) {
            unsafe {
                match *self {
                    OscValue::Int(_) => w.write_u8(b'i'),
                    OscValue::Float(_) => w.write_u8(b'f'),
                    OscValue::String(_) => w.write_u8(b's'),
                    OscValue::Blob(_) => w.write_u8(b'b'),
                    OscValue::Long(_) => w.write_u8(b'h'),
                    OscValue::Time(_) => w.write_u8(b't'),
                    OscValue::Double(_) => w.write_u8(b'd'),
                    OscValue::Symbol(_) => w.write_u8(b'S'),
                    OscValue::Char(_) => w.write_u8(b'c'),
                    OscValue::Color(_) => w.write_u8(b'r'),
                    OscValue::Midi(_) => w.write_u8(b'm'),
                    OscValue::Bool(true) => w.write_u8(b'T'),
                    OscValue::Bool(false) => w.write_u8(b'F'),
                    OscValue::Nil => w.write_u8(b'N'),
                    OscValue::Inf => w.write_u8(b'I'),
                    OscValue::Array(items) => write_value_tag_array(w, items),
                }
            }
        }
        #[inline(always)]
        unsafe fn write_data(&self, w: &mut RawWriter) {
            unsafe { write_value_data(w, self) }
        }
    }

    impl<T: EncodeArg + ?Sized> EncodeArg for &T {
        #[inline(always)]
        fn tag_len(&self) -> usize {
            (**self).tag_len()
        }
        #[inline(always)]
        fn data_len(&self) -> usize {
            (**self).data_len()
        }
        #[inline(always)]
        unsafe fn write_tag(&self, w: &mut RawWriter) {
            unsafe { (**self).write_tag(w) }
        }
        #[inline(always)]
        unsafe fn write_data(&self, w: &mut RawWriter) {
            unsafe { (**self).write_data(w) }
        }
    }

    impl EncodeArgsSealed for () {
        #[inline(always)]
        fn args_sizes(&self) -> (usize, usize) {
            (0, 0)
        }
        #[inline(always)]
        unsafe fn write_tags(&self, _w: &mut RawWriter) {}
        #[inline(always)]
        unsafe fn write_data(&self, _w: &mut RawWriter) {}
    }
    impl super::EncodeArgs for () {}

    // Direct SIMD-accelerated bulk encoding for homogeneous numeric slices `&[T]` and `[T; N]`.
    macro_rules! impl_bulk_slice_args {
        ($ty:ty, $tag:expr, $elem_bytes:expr, $swap_fn:path) => {
            impl EncodeArgsSealed for &[$ty] {
                #[inline(always)]
                fn args_sizes(&self) -> (usize, usize) {
                    (self.len(), self.len() * $elem_bytes)
                }
                #[inline(always)]
                unsafe fn write_tags(&self, w: &mut RawWriter) {
                    let len = self.len();
                    unsafe {
                        ptr::write_bytes(w.cur, $tag, len);
                        w.cur = w.cur.add(len);
                    }
                }
                #[inline(always)]
                unsafe fn write_data(&self, w: &mut RawWriter) {
                    let len = self.len();
                    unsafe {
                        $swap_fn(self.as_ptr() as *const u8, w.cur, len);
                        w.cur = w.cur.add(len * $elem_bytes);
                    }
                }
            }
            impl super::EncodeArgs for &[$ty] {}

            impl<const N: usize> EncodeArgsSealed for &[$ty; N] {
                #[inline(always)]
                fn args_sizes(&self) -> (usize, usize) {
                    self.as_slice().args_sizes()
                }
                #[inline(always)]
                unsafe fn write_tags(&self, w: &mut RawWriter) {
                    unsafe { self.as_slice().write_tags(w) }
                }
                #[inline(always)]
                unsafe fn write_data(&self, w: &mut RawWriter) {
                    unsafe { self.as_slice().write_data(w) }
                }
            }
            impl<const N: usize> super::EncodeArgs for &[$ty; N] {}
        };
    }

    impl_bulk_slice_args!(f32, b'f', 4, crate::simd::copy_swap_u32_bytes);
    impl_bulk_slice_args!(i32, b'i', 4, crate::simd::copy_swap_u32_bytes);
    impl_bulk_slice_args!(f64, b'd', 8, crate::simd::copy_swap_u64_bytes);
    impl_bulk_slice_args!(i64, b'h', 8, crate::simd::copy_swap_u64_bytes);

    impl EncodeArgsSealed for &[OscValue<'_>] {
        #[inline]
        fn args_sizes(&self) -> (usize, usize) {
            let mut tag_len = 0;
            let mut data_len = 0;
            for arg in *self {
                let (t, d) = value_sizes(arg);
                tag_len += t;
                data_len += d;
            }
            (tag_len, data_len)
        }
        #[inline]
        unsafe fn write_tags(&self, w: &mut RawWriter) {
            unsafe {
                for arg in *self {
                    arg.write_tag(w);
                }
            }
        }
        #[inline]
        unsafe fn write_data(&self, w: &mut RawWriter) {
            unsafe {
                for arg in *self {
                    write_value_data(w, arg);
                }
            }
        }
    }
    impl super::EncodeArgs for &[OscValue<'_>] {}

    impl<const N: usize> EncodeArgsSealed for [OscValue<'_>; N] {
        #[inline]
        fn args_sizes(&self) -> (usize, usize) {
            self.as_slice().args_sizes()
        }
        #[inline]
        unsafe fn write_tags(&self, w: &mut RawWriter) {
            unsafe { self.as_slice().write_tags(w) }
        }
        #[inline]
        unsafe fn write_data(&self, w: &mut RawWriter) {
            unsafe { self.as_slice().write_data(w) }
        }
    }
    impl<const N: usize> super::EncodeArgs for [OscValue<'_>; N] {}

    macro_rules! impl_encode_args_tuple {
        ($(($idx:tt, $T:ident)),+) => {
            impl<$($T: EncodeArg),+> EncodeArgsSealed for ($($T,)+) {
                #[inline(always)]
                fn args_sizes(&self) -> (usize, usize) {
                    let tag_len = 0 $(+ self.$idx.tag_len())+;
                    let data_len = 0 $(+ self.$idx.data_len())+;
                    (tag_len, data_len)
                }
                #[inline(always)]
                unsafe fn write_tags(&self, w: &mut RawWriter) {
                    unsafe {
                        $(self.$idx.write_tag(w);)+
                    }
                }
                #[inline(always)]
                unsafe fn write_data(&self, w: &mut RawWriter) {
                    unsafe {
                        $(self.$idx.write_data(w);)+
                    }
                }
            }
            impl<$($T: EncodeArg),+> super::EncodeArgs for ($($T,)+) {}
        };
    }

    impl_encode_args_tuple!((0, A));
    impl_encode_args_tuple!((0, A), (1, B));
    impl_encode_args_tuple!((0, A), (1, B), (2, C));
    impl_encode_args_tuple!((0, A), (1, B), (2, C), (3, D));
    impl_encode_args_tuple!((0, A), (1, B), (2, C), (3, D), (4, E));
    impl_encode_args_tuple!((0, A), (1, B), (2, C), (3, D), (4, E), (5, F));
    impl_encode_args_tuple!((0, A), (1, B), (2, C), (3, D), (4, E), (5, F), (6, G));
    impl_encode_args_tuple!((0, A), (1, B), (2, C), (3, D), (4, E), (5, F), (6, G), (7, H));
    impl_encode_args_tuple!((0, A), (1, B), (2, C), (3, D), (4, E), (5, F), (6, G), (7, H), (8, I));
    impl_encode_args_tuple!((0, A), (1, B), (2, C), (3, D), (4, E), (5, F), (6, G), (7, H), (8, I), (9, J));
    impl_encode_args_tuple!((0, A), (1, B), (2, C), (3, D), (4, E), (5, F), (6, G), (7, H), (8, I), (9, J), (10, K));
    impl_encode_args_tuple!((0, A), (1, B), (2, C), (3, D), (4, E), (5, F), (6, G), (7, H), (8, I), (9, J), (10, K), (11, L));
}

/// Sealed trait representing a sequence of OSC message arguments:
/// tuples `()`, `(A,)`, ..., `(A, ..., L)`, homogeneous numeric slices (`&[f32]`, `&[i32]`,
/// `&[f64]`, `&[i64]`), or dynamic `&[OscValue]`.
#[allow(private_bounds)]
pub trait EncodeArgs: sealed::EncodeArgsSealed {}

#[inline(always)]
unsafe fn write_typed_message<A: EncodeArgs>(
    w: &mut RawWriter,
    addr: &str,
    args: &A,
    raw_tag_len: usize,
    data_len: usize,
) {
    unsafe {
        w.write_osc_str(addr);
        w.write_u8(b',');
        args.write_tags(w);
        w.write_str_nul_padding(raw_tag_len);
        if data_len > 0 {
            args.write_data(w);
        }
    }
}

/// Computes the exact encoded byte length of a message with `addr` and `args`.
#[inline(always)]
pub fn encoded_message_size<A: EncodeArgs>(addr: &str, args: &A) -> usize {
    let (tags_no_comma, data_len) = args.args_sizes();
    padded_str_len(addr.len()) + padded_str_len(1 + tags_no_comma) + data_len
}

/// Encodes an OSC message directly into a caller-provided slice with zero heap allocations.
///
/// For performance, `addr` and string arguments are written as-is without checking for a leading
/// `'/'` or interior NUL (`'\0'`) bytes; callers should ensure valid OSC addresses and NUL-free
/// strings (see [`verify_address`](crate::verify_address)).
///
/// Example:
/// ```
/// let mut buf = [0u8; 64];
/// let n = fastosc::encode_message(&mut buf, "/pos", (1.0f32, 2.0f32, 3.0f32)).unwrap();
/// ```
#[inline]
pub fn encode_message<A: EncodeArgs>(dst: &mut [u8], addr: &str, args: A) -> Result<usize> {
    let (tags_no_comma, data_len) = args.args_sizes();
    let raw_tag_len = 1 + tags_no_comma;
    let total = padded_str_len(addr.len()) + padded_str_len(raw_tag_len) + data_len;
    if total > dst.len() {
        return Err(OscError::BufferTooSmall {
            required: total,
            available: dst.len(),
        });
    }
    unsafe {
        let start = dst.as_mut_ptr();
        let mut w = RawWriter::new(start);
        write_typed_message(&mut w, addr, &args, raw_tag_len, data_len);
        debug_assert_eq!(w.cur.offset_from(start) as usize, total);
    }
    Ok(total)
}

/// Appends an encoded OSC message into `buf` with at most a single reservation.
#[cfg(feature = "alloc")]
#[inline]
pub fn encode_message_into_vec<A: EncodeArgs>(buf: &mut Vec<u8>, addr: &str, args: A) -> usize {
    let (tags_no_comma, data_len) = args.args_sizes();
    let raw_tag_len = 1 + tags_no_comma;
    let total = padded_str_len(addr.len()) + padded_str_len(raw_tag_len) + data_len;
    let old_len = buf.len();
    buf.reserve(total);
    unsafe {
        let start = buf.as_mut_ptr().add(old_len);
        let mut w = RawWriter::new(start);
        write_typed_message(&mut w, addr, &args, raw_tag_len, data_len);
        debug_assert_eq!(w.cur.offset_from(start) as usize, total);
        buf.set_len(old_len + total);
    }
    total
}

/// Encodes an OSC message into a newly allocated, exact-sized `Vec<u8>`.
#[cfg(feature = "alloc")]
#[inline]
pub fn encode_message_to_vec<A: EncodeArgs>(addr: &str, args: A) -> Vec<u8> {
    let (tags_no_comma, data_len) = args.args_sizes();
    let raw_tag_len = 1 + tags_no_comma;
    let total = padded_str_len(addr.len()) + padded_str_len(raw_tag_len) + data_len;
    let mut buf = Vec::with_capacity(total);
    unsafe {
        let start = buf.as_mut_ptr();
        let mut w = RawWriter::new(start);
        write_typed_message(&mut w, addr, &args, raw_tag_len, data_len);
        debug_assert_eq!(w.cur.offset_from(start) as usize, total);
        buf.set_len(total);
    }
    buf
}

// ============================================================================
// Unified streaming Writer (slice-based) & VecWriter (alloc)
// ============================================================================

/// Zero-allocation streaming writer for encoding OSC messages and nested bundles
/// directly into a caller-provided `&mut [u8]` buffer.
pub struct Writer<'a> {
    buf: &'a mut [u8],
    pos: usize,
    in_bundle: bool,
}

impl<'a> Writer<'a> {
    /// Creates a new writer starting at offset 0 of `buf`.
    #[inline(always)]
    pub fn new(buf: &'a mut [u8]) -> Self {
        Self {
            buf,
            pos: 0,
            in_bundle: false,
        }
    }

    /// Returns the number of bytes written so far.
    #[inline(always)]
    pub const fn len(&self) -> usize {
        self.pos
    }

    /// Returns `true` if no bytes have been written yet.
    #[inline(always)]
    pub const fn is_empty(&self) -> bool {
        self.pos == 0
    }

    /// Returns the written bytes as a slice.
    #[inline(always)]
    pub fn as_bytes(&self) -> &[u8] {
        &self.buf[..self.pos]
    }

    /// Consumes the writer and returns the written slice.
    #[inline(always)]
    pub fn finish(self) -> &'a [u8] {
        &self.buf[..self.pos]
    }

    /// Writes an OSC message (automatically length-prefixed when called inside [`bundle`](Self::bundle)).
    ///
    /// On error (e.g. [`OscError::BufferTooSmall`]), the writer's cursor position is left unchanged.
    #[inline(always)]
    pub fn message<A: EncodeArgs>(&mut self, addr: &str, args: A) -> Result<usize> {
        if self.in_bundle {
            let avail = self.buf.len() - self.pos;
            if avail < 4 {
                return Err(OscError::BufferTooSmall {
                    required: 4 + encoded_message_size(addr, &args),
                    available: avail,
                });
            }
            let len_pos = self.pos;
            let written =
                encode_message(&mut self.buf[len_pos + 4..], addr, args).map_err(|e| match e {
                    OscError::BufferTooSmall { required, .. } => OscError::BufferTooSmall {
                        required: 4 + required,
                        available: avail,
                    },
                    other => other,
                })?;
            self.buf[len_pos..len_pos + 4].copy_from_slice(&(written as u32).to_be_bytes());
            self.pos = len_pos + 4 + written;
            Ok(4 + written)
        } else {
            let written = encode_message(&mut self.buf[self.pos..], addr, args)?;
            self.pos += written;
            Ok(written)
        }
    }

    /// Writes a top-level OSC message with an OSC 1.0 TCP int32 length prefix.
    #[inline]
    pub fn tcp_message<A: EncodeArgs>(&mut self, addr: &str, args: A) -> Result<usize> {
        let msg_len = encoded_message_size(addr, &args);
        let needed = 4 + msg_len;
        let avail = self.buf.len() - self.pos;
        if needed > avail {
            return Err(OscError::BufferTooSmall {
                required: needed,
                available: avail,
            });
        }
        self.buf[self.pos..self.pos + 4].copy_from_slice(&(msg_len as u32).to_be_bytes());
        self.pos += 4;
        let written = encode_message(&mut self.buf[self.pos..], addr, args)?;
        debug_assert_eq!(written, msg_len);
        self.pos += written;
        Ok(needed)
    }

    /// Writes an OSC bundle (potentially nested) directly into the slice with zero intermediate buffers.
    ///
    /// If the closure returns an error, the writer's cursor position is rolled back to where the
    /// bundle started.
    #[inline(always)]
    pub fn bundle<F>(&mut self, timetag: OscTime, f: F) -> Result<usize>
    where
        F: FnOnce(&mut Writer<'_>) -> Result<()>,
    {
        let start = self.pos;
        let len_pos = if self.in_bundle {
            let avail = self.buf.len() - self.pos;
            if avail < 20 {
                return Err(OscError::BufferTooSmall {
                    required: 20,
                    available: avail,
                });
            }
            let lp = self.pos;
            self.pos += 4;
            Some(lp)
        } else {
            let avail = self.buf.len() - self.pos;
            if avail < 16 {
                return Err(OscError::BufferTooSmall {
                    required: 16,
                    available: avail,
                });
            }
            None
        };

        let elem_start = self.pos;
        self.buf[self.pos..self.pos + 8].copy_from_slice(b"#bundle\0");
        self.buf[self.pos + 8..self.pos + 16].copy_from_slice(&timetag.to_be_bytes());
        self.pos += 16;

        let mut child = Writer {
            buf: self.buf,
            pos: self.pos,
            in_bundle: true,
        };
        if let Err(e) = f(&mut child) {
            self.pos = start;
            return Err(e);
        }
        self.pos = child.pos;

        if let Some(lp) = len_pos {
            let elem_len = (self.pos - elem_start) as u32;
            self.buf[lp..lp + 4].copy_from_slice(&elem_len.to_be_bytes());
        }
        Ok(self.pos - start)
    }
}

/// Streaming writer appending OSC messages and nested bundles directly into a `Vec<u8>`.
#[cfg(feature = "alloc")]
pub struct VecWriter<'a> {
    buf: &'a mut Vec<u8>,
    in_bundle: bool,
}

#[cfg(feature = "alloc")]
impl<'a> VecWriter<'a> {
    #[inline(always)]
    pub fn new(buf: &'a mut Vec<u8>) -> Self {
        Self {
            buf,
            in_bundle: false,
        }
    }

    /// Writes an OSC message (automatically length-prefixed when called inside [`bundle`](Self::bundle)).
    #[inline(always)]
    pub fn message<A: EncodeArgs>(&mut self, addr: &str, args: A) -> usize {
        if self.in_bundle {
            let msg_len = encoded_message_size(addr, &args);
            self.buf.reserve(4 + msg_len);
            self.buf.extend_from_slice(&(msg_len as u32).to_be_bytes());
            let written = encode_message_into_vec(self.buf, addr, args);
            debug_assert_eq!(written, msg_len);
            4 + written
        } else {
            encode_message_into_vec(self.buf, addr, args)
        }
    }

    /// Writes an OSC bundle (potentially nested) directly into the underlying `Vec<u8>`.
    #[inline(always)]
    pub fn bundle<F>(&mut self, timetag: OscTime, f: F) -> usize
    where
        F: FnOnce(&mut VecWriter<'_>),
    {
        let start = self.buf.len();
        let len_pos = if self.in_bundle {
            let lp = self.buf.len();
            self.buf.reserve(20);
            self.buf.extend_from_slice(&[0u8; 4]);
            Some(lp)
        } else {
            self.buf.reserve(16);
            None
        };

        let elem_start = self.buf.len();
        self.buf.extend_from_slice(b"#bundle\0");
        self.buf.extend_from_slice(&timetag.to_be_bytes());

        let mut child = VecWriter {
            buf: self.buf,
            in_bundle: true,
        };
        f(&mut child);

        if let Some(lp) = len_pos {
            let elem_len = (self.buf.len() - elem_start) as u32;
            self.buf[lp..lp + 4].copy_from_slice(&elem_len.to_be_bytes());
        }
        self.buf.len() - start
    }
}
