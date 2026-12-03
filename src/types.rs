/// An OSC 64-bit fixed-point NTP timestamp.
///
/// `seconds` is the number of seconds since midnight on January 1, 1900.
/// `fractional` is in units of 1 / 2^32 seconds.
///
/// The special value [`OscTime::IMMEDIATE`] (`seconds = 0, fractional = 1`)
/// means "immediately".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OscTime {
    pub seconds: u32,
    pub fractional: u32,
}

impl OscTime {
    /// Special OSC timetag meaning "immediately" (`seconds = 0, fractional = 1`).
    pub const IMMEDIATE: Self = Self {
        seconds: 0,
        fractional: 1,
    };

    /// Creates a new `OscTime`.
    #[inline(always)]
    pub const fn new(seconds: u32, fractional: u32) -> Self {
        Self {
            seconds,
            fractional,
        }
    }

    /// Encodes as an 8-byte big-endian array.
    #[inline(always)]
    pub const fn to_be_bytes(self) -> [u8; 8] {
        let combined = ((self.seconds as u64) << 32) | (self.fractional as u64);
        combined.to_be_bytes()
    }

    /// Decodes from an 8-byte big-endian array.
    #[inline(always)]
    pub const fn from_be_bytes(bytes: [u8; 8]) -> Self {
        let combined = u64::from_be_bytes(bytes);
        Self {
            seconds: (combined >> 32) as u32,
            fractional: combined as u32,
        }
    }
}

impl From<(u32, u32)> for OscTime {
    #[inline(always)]
    fn from((seconds, fractional): (u32, u32)) -> Self {
        Self {
            seconds,
            fractional,
        }
    }
}

impl From<OscTime> for (u32, u32) {
    #[inline(always)]
    fn from(t: OscTime) -> Self {
        (t.seconds, t.fractional)
    }
}

#[cfg(feature = "std")]
mod time_std {
    use super::OscTime;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    /// Seconds between 1900-01-01 (NTP epoch) and 1970-01-01 (Unix epoch).
    const JAN_1970: u64 = 2_208_988_800;
    const TWO_POW_32: f64 = 4_294_967_296.0;

    impl TryFrom<SystemTime> for OscTime {
        type Error = std::time::SystemTimeError;

        fn try_from(time: SystemTime) -> Result<Self, Self::Error> {
            let dur = time.duration_since(UNIX_EPOCH)?;
            let secs = dur.as_secs().wrapping_add(JAN_1970) as u32;
            let frac = ((dur.subsec_nanos() as f64) * (TWO_POW_32 / 1_000_000_000.0)) as u32;
            Ok(OscTime {
                seconds: secs,
                fractional: frac,
            })
        }
    }

    impl From<OscTime> for SystemTime {
        fn from(time: OscTime) -> Self {
            let secs = (time.seconds as u64).saturating_sub(JAN_1970);
            let nanos = ((time.fractional as f64) * (1_000_000_000.0 / TWO_POW_32)) as u32;
            UNIX_EPOCH + Duration::new(secs, nanos)
        }
    }
}

/// 32-bit RGBA color (OSC 1.1 `'r'` tag).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct OscColor {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    pub alpha: u8,
}

impl OscColor {
    #[inline(always)]
    pub const fn new(red: u8, green: u8, blue: u8, alpha: u8) -> Self {
        Self {
            red,
            green,
            blue,
            alpha,
        }
    }

    #[inline(always)]
    pub const fn to_bytes(self) -> [u8; 4] {
        [self.red, self.green, self.blue, self.alpha]
    }

    #[inline(always)]
    pub const fn from_bytes(bytes: [u8; 4]) -> Self {
        Self {
            red: bytes[0],
            green: bytes[1],
            blue: bytes[2],
            alpha: bytes[3],
        }
    }
}

/// 4-byte MIDI message (OSC 1.1 `'m'` tag).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct OscMidi {
    pub port: u8,
    pub status: u8,
    pub data1: u8,
    pub data2: u8,
}

impl OscMidi {
    #[inline(always)]
    pub const fn new(port: u8, status: u8, data1: u8, data2: u8) -> Self {
        Self {
            port,
            status,
            data1,
            data2,
        }
    }

    #[inline(always)]
    pub const fn to_bytes(self) -> [u8; 4] {
        [self.port, self.status, self.data1, self.data2]
    }

    #[inline(always)]
    pub const fn from_bytes(bytes: [u8; 4]) -> Self {
        Self {
            port: bytes[0],
            status: bytes[1],
            data1: bytes[2],
            data2: bytes[3],
        }
    }
}

/// Marker type for the OSC Nil (`'N'`) argument.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Nil;

/// Marker type for the OSC Impulse / Infinitum (`'I'`) argument.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Inf;

/// Wrapper for an OSC Symbol (`'S'`) argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Symbol<'a>(pub &'a str);

/// A zero-copy borrowed OSC value suitable for dynamic encoding without heap allocations.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OscValue<'a> {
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
    Array(&'a [OscValue<'a>]),
}

impl<'a> From<i32> for OscValue<'a> {
    #[inline(always)]
    fn from(v: i32) -> Self {
        Self::Int(v)
    }
}

impl<'a> From<f32> for OscValue<'a> {
    #[inline(always)]
    fn from(v: f32) -> Self {
        Self::Float(v)
    }
}

impl<'a> From<&'a str> for OscValue<'a> {
    #[inline(always)]
    fn from(v: &'a str) -> Self {
        Self::String(v)
    }
}

impl<'a> From<&'a [u8]> for OscValue<'a> {
    #[inline(always)]
    fn from(v: &'a [u8]) -> Self {
        Self::Blob(v)
    }
}

impl<'a> From<i64> for OscValue<'a> {
    #[inline(always)]
    fn from(v: i64) -> Self {
        Self::Long(v)
    }
}

impl<'a> From<OscTime> for OscValue<'a> {
    #[inline(always)]
    fn from(v: OscTime) -> Self {
        Self::Time(v)
    }
}

impl<'a> From<f64> for OscValue<'a> {
    #[inline(always)]
    fn from(v: f64) -> Self {
        Self::Double(v)
    }
}

impl<'a> From<Symbol<'a>> for OscValue<'a> {
    #[inline(always)]
    fn from(v: Symbol<'a>) -> Self {
        Self::Symbol(v.0)
    }
}

impl<'a> From<char> for OscValue<'a> {
    #[inline(always)]
    fn from(v: char) -> Self {
        Self::Char(v)
    }
}

impl<'a> From<OscColor> for OscValue<'a> {
    #[inline(always)]
    fn from(v: OscColor) -> Self {
        Self::Color(v)
    }
}

impl<'a> From<OscMidi> for OscValue<'a> {
    #[inline(always)]
    fn from(v: OscMidi) -> Self {
        Self::Midi(v)
    }
}

impl<'a> From<bool> for OscValue<'a> {
    #[inline(always)]
    fn from(v: bool) -> Self {
        Self::Bool(v)
    }
}

impl<'a> From<Nil> for OscValue<'a> {
    #[inline(always)]
    fn from(_: Nil) -> Self {
        Self::Nil
    }
}

impl<'a> From<Inf> for OscValue<'a> {
    #[inline(always)]
    fn from(_: Inf) -> Self {
        Self::Inf
    }
}

impl<'a> From<&'a [OscValue<'a>]> for OscValue<'a> {
    #[inline(always)]
    fn from(v: &'a [OscValue<'a>]) -> Self {
        Self::Array(v)
    }
}

/// A zero-copy borrowed OSC packet (message or bundle) for dynamic encoding.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OscPacketRef<'a> {
    Message {
        addr: &'a str,
        args: &'a [OscValue<'a>],
    },
    Bundle {
        timetag: OscTime,
        packets: &'a [OscPacketRef<'a>],
    },
}
