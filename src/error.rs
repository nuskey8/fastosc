use core::fmt;

/// Errors that can occur when decoding, encoding, or matching OSC packets.
///
/// This type is `Copy` and never allocates on the heap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum OscError {
    /// Input buffer is empty.
    EmptyPacket,
    /// Input buffer ended before the packet or argument was complete.
    UnexpectedEof,
    /// Destination buffer is too small to hold the encoded packet.
    BufferTooSmall { required: usize, available: usize },
    /// Packet does not begin with `/` (message) or `#bundle` (bundle).
    InvalidHeader,
    /// Message type tag string does not start with `,`.
    InvalidTypeTagStart,
    /// Encountered an unsupported or unknown OSC type tag byte.
    UnknownTypeTag(u8),
    /// String or address contained invalid UTF-8 bytes.
    InvalidUtf8,
    /// OSC string was not terminated by a NUL byte within the buffer.
    UnterminatedString,
    /// Character argument was not a valid Unicode scalar value.
    InvalidChar(u32),
    /// Encountered `]` without a matching `[` in type tags.
    UnmatchedArrayEnd,
    /// Encountered `[` without a matching `]` in type tags.
    UnclosedArray,
    /// Bundle element size was negative or exceeded remaining buffer length.
    InvalidBundleElementSize(i32),
    /// Bundle nesting exceeded the maximum supported depth.
    NestingDepthExceeded,
    /// OSC method address failed validation.
    InvalidAddress,
    /// OSC address pattern failed validation.
    InvalidAddressPattern,
    /// Argument type tag did not match the requested Rust type.
    TypeMismatch,
    /// Number of message arguments did not match the requested tuple arity.
    ArgCountMismatch,
}

impl fmt::Display for OscError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyPacket => f.write_str("empty OSC packet"),
            Self::UnexpectedEof => f.write_str("unexpected end of OSC packet"),
            Self::BufferTooSmall {
                required,
                available,
            } => write!(
                f,
                "output buffer too small: required {required} bytes, available {available} bytes"
            ),
            Self::InvalidHeader => f.write_str("invalid OSC packet header"),
            Self::InvalidTypeTagStart => f.write_str("OSC type tag string must start with ','"),
            Self::UnknownTypeTag(tag) => write!(f, "unknown OSC type tag: 0x{tag:02x}"),
            Self::InvalidUtf8 => f.write_str("invalid UTF-8 in OSC string"),
            Self::UnterminatedString => f.write_str("unterminated OSC string"),
            Self::InvalidChar(v) => write!(f, "invalid Unicode scalar value in OSC char: 0x{v:x}"),
            Self::UnmatchedArrayEnd => f.write_str("unmatched ']' in OSC type tags"),
            Self::UnclosedArray => f.write_str("unclosed '[' in OSC type tags"),
            Self::InvalidBundleElementSize(sz) => {
                write!(f, "invalid OSC bundle element size: {sz}")
            }
            Self::NestingDepthExceeded => f.write_str("OSC bundle nesting depth exceeded"),
            Self::InvalidAddress => f.write_str("invalid OSC address"),
            Self::InvalidAddressPattern => f.write_str("invalid OSC address pattern"),
            Self::TypeMismatch => f.write_str("OSC argument type mismatch"),
            Self::ArgCountMismatch => f.write_str("OSC argument count mismatch"),
        }
    }
}

impl core::error::Error for OscError {}

/// Convenience result alias for OSC operations.
pub type Result<T> = core::result::Result<T, OscError>;
