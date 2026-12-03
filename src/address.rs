use crate::error::{OscError, Result};

/// Lookup table of valid plain OSC address characters (printable ASCII 0x21..=0x7E
/// excluding reserved pattern characters: `' '`, `'#'`, `'*'`, `','`, `'/'`, `'?'`,
/// `'['`, `']'`, `'{'`, `'}'`).
const ALLOWED_ADDR_BYTE: [bool; 256] = {
    let mut table = [false; 256];
    let mut i = 0x21usize;
    while i <= 0x7E {
        table[i] = !matches!(
            i as u8,
            b' ' | b'#' | b'*' | b',' | b'/' | b'?' | b'[' | b']' | b'{' | b'}'
        );
        i += 1;
    }
    table
};

#[inline(always)]
const fn is_addr_byte(b: u8) -> bool {
    ALLOWED_ADDR_BYTE[b as usize]
}

/// Validates that `address` is a well-formed plain OSC method address
/// (starts with `'/'`, non-empty segments, no wildcard characters or trailing `'/'`).
#[inline]
pub fn verify_address(address: &str) -> Result<()> {
    let bytes = address.as_bytes();
    if bytes.is_empty() || bytes[0] != b'/' {
        return Err(OscError::InvalidAddress);
    }
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'/' {
            return Err(OscError::InvalidAddress);
        }
        i += 1;
        let seg_start = i;
        while i < bytes.len() && bytes[i] != b'/' {
            if !is_addr_byte(bytes[i]) {
                return Err(OscError::InvalidAddress);
            }
            i += 1;
        }
        if i == seg_start {
            return Err(OscError::InvalidAddress);
        }
    }
    Ok(())
}

/// Validates that `pattern` is a well-formed OSC 1.0 address pattern.
pub fn verify_address_pattern(pattern: &str) -> Result<()> {
    let bytes = pattern.as_bytes();
    if bytes.is_empty() || bytes[0] != b'/' {
        return Err(OscError::InvalidAddressPattern);
    }
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'/' {
            return Err(OscError::InvalidAddressPattern);
        }
        i += 1;
        let seg_start = i;
        while i < bytes.len() && bytes[i] != b'/' {
            match bytes[i] {
                b'*' | b'?' => i += 1,
                b'[' => {
                    i += 1;
                    if i < bytes.len() && bytes[i] == b'!' {
                        i += 1;
                    }
                    let class_start = i;
                    while i < bytes.len() && bytes[i] != b']' {
                        let c = bytes[i];
                        if !is_addr_byte(c) {
                            return Err(OscError::InvalidAddressPattern);
                        }
                        if i + 2 < bytes.len() && bytes[i + 1] == b'-' && bytes[i + 2] != b']' {
                            let hi = bytes[i + 2];
                            if !is_addr_byte(hi) || c >= hi {
                                return Err(OscError::InvalidAddressPattern);
                            }
                            i += 3;
                        } else {
                            i += 1;
                        }
                    }
                    if i == class_start || i >= bytes.len() || bytes[i] != b']' {
                        return Err(OscError::InvalidAddressPattern);
                    }
                    i += 1; // consume ']'
                }
                b'{' => {
                    i += 1;
                    let mut alt_len = 0usize;
                    let mut closed = false;
                    while i < bytes.len() {
                        match bytes[i] {
                            b'}' => {
                                if alt_len == 0 {
                                    return Err(OscError::InvalidAddressPattern);
                                }
                                i += 1;
                                closed = true;
                                break;
                            }
                            b',' => {
                                if alt_len == 0 {
                                    return Err(OscError::InvalidAddressPattern);
                                }
                                alt_len = 0;
                                i += 1;
                            }
                            b if is_addr_byte(b) => {
                                alt_len += 1;
                                i += 1;
                            }
                            _ => return Err(OscError::InvalidAddressPattern),
                        }
                    }
                    if !closed {
                        return Err(OscError::InvalidAddressPattern);
                    }
                }
                b if is_addr_byte(b) => i += 1,
                _ => return Err(OscError::InvalidAddressPattern),
            }
        }
        if i == seg_start {
            return Err(OscError::InvalidAddressPattern);
        }
    }
    Ok(())
}

/// Zero-allocation OSC 1.0 address pattern matcher.
///
/// Supports:
/// - `?` matching any single character within an address segment (not `'/'`)
/// - `*` matching zero or more characters within an address segment (not `'/'`)
/// - `[abc]`, `[a-z]`, `[!a-z]` character classes (within an address segment)
/// - `{foo,bar}` comma-separated alternatives
/// - literal characters
#[inline]
pub fn match_address_pattern(pattern: &str, address: &str) -> bool {
    let p = pattern.as_bytes();
    let a = address.as_bytes();
    if p == a {
        return true;
    }
    match_bytes(p, a)
}

#[inline(always)]
fn match_char_class(class: &[u8], ch: u8) -> bool {
    if ch == b'/' {
        return false;
    }
    let (negated, body) = if let Some(rest) = class.strip_prefix(b"!") {
        (true, rest)
    } else {
        (false, class)
    };
    let mut matched = false;
    let mut i = 0;
    while i < body.len() {
        if i + 2 < body.len() && body[i + 1] == b'-' {
            if ch >= body[i] && ch <= body[i + 2] {
                matched = true;
                break;
            }
            i += 3;
        } else {
            if ch == body[i] {
                matched = true;
                break;
            }
            i += 1;
        }
    }
    matched ^ negated
}

#[inline]
fn match_bytes(p: &[u8], a: &[u8]) -> bool {
    let mut pi = 0usize;
    let mut ai = 0usize;
    let mut star_pi: Option<usize> = None;
    let mut star_ai = 0usize;

    loop {
        if pi < p.len() {
            match p[pi] {
                b'*' => {
                    while pi < p.len() && p[pi] == b'*' {
                        pi += 1;
                    }
                    star_pi = Some(pi);
                    star_ai = ai;
                    continue;
                }
                b'/' => {
                    if ai < a.len() && a[ai] == b'/' {
                        pi += 1;
                        ai += 1;
                        // '*' cannot cross '/' boundaries.
                        star_pi = None;
                        continue;
                    }
                }
                b'?' => {
                    if ai < a.len() && a[ai] != b'/' {
                        pi += 1;
                        ai += 1;
                        continue;
                    }
                }
                b'[' => {
                    // Fast path for single ASCII range like `[0-9]` or `[a-z]`.
                    if pi + 4 < p.len()
                        && p[pi + 1] != b'!'
                        && p[pi + 2] == b'-'
                        && p[pi + 4] == b']'
                    {
                        if ai < a.len() {
                            let ch = a[ai];
                            if ch != b'/' && ch >= p[pi + 1] && ch <= p[pi + 3] {
                                pi += 5;
                                ai += 1;
                                continue;
                            }
                        }
                    } else if let Some(rel_end) = p[pi + 1..].iter().position(|&b| b == b']') {
                        let class_end = pi + 1 + rel_end;
                        if ai < a.len() && match_char_class(&p[pi + 1..class_end], a[ai]) {
                            pi = class_end + 1;
                            ai += 1;
                            continue;
                        }
                    } else {
                        return false;
                    }
                }
                b'{' => {
                    if let Some(rel_end) = p[pi + 1..].iter().position(|&b| b == b'}') {
                        let brace_end = pi + 1 + rel_end;
                        let body = &p[pi + 1..brace_end];
                        let rest_p = &p[brace_end + 1..];
                        let rem_a = &a[ai..];

                        // Fast path when `{...}` is the final component in the pattern (no recursion).
                        if rest_p.is_empty() {
                            let mut alt_start = 0usize;
                            for idx in 0..=body.len() {
                                if idx == body.len() || body[idx] == b',' {
                                    if rem_a == &body[alt_start..idx] {
                                        return true;
                                    }
                                    alt_start = idx + 1;
                                }
                            }
                        } else {
                            let mut alt_start = 0usize;
                            for idx in 0..=body.len() {
                                if idx == body.len() || body[idx] == b',' {
                                    let alt = &body[alt_start..idx];
                                    if rem_a.starts_with(alt)
                                        && match_bytes(rest_p, &rem_a[alt.len()..])
                                    {
                                        return true;
                                    }
                                    alt_start = idx + 1;
                                }
                            }
                        }
                        // Fall through to star backtrack if no alternative matched here.
                    } else {
                        return false;
                    }
                }
                lit => {
                    if ai < a.len() && a[ai] == lit {
                        pi += 1;
                        ai += 1;
                        continue;
                    }
                }
            }
        } else if ai == a.len() {
            return true;
        }

        // Backtrack to the most recent '*' in the current segment if possible.
        if let Some(sp) = star_pi
            && star_ai < a.len()
            && a[star_ai] != b'/'
        {
            star_ai += 1;
            ai = star_ai;
            pi = sp;
            continue;
        }

        return false;
    }
}

/// A validated, zero-allocation OSC address pattern matcher.
///
/// Precomputes the static literal prefix length so common path prefixes (like `/oscillator/`)
/// are checked with a single bulk byte-slice comparison while still performing zero heap allocations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Matcher<'a> {
    pattern: &'a str,
    prefix_len: usize,
}

impl<'a> Matcher<'a> {
    /// Validates `pattern` and creates a new `Matcher` with zero heap allocations.
    #[inline]
    pub fn new(pattern: &'a str) -> Result<Self> {
        verify_address_pattern(pattern)?;
        let prefix_len = crate::simd::find_first_pattern_meta(pattern.as_bytes());
        Ok(Self {
            pattern,
            prefix_len,
        })
    }

    /// Returns the underlying pattern string.
    #[inline(always)]
    pub const fn pattern(&self) -> &'a str {
        self.pattern
    }

    /// Returns `true` if `address` matches this pattern.
    #[inline]
    pub fn match_address(&self, address: &str) -> bool {
        let p = self.pattern.as_bytes();
        let a = address.as_bytes();
        if self.prefix_len == p.len() {
            return p == a;
        }
        if !a.starts_with(&p[..self.prefix_len]) {
            return false;
        }
        match_bytes(&p[self.prefix_len..], &a[self.prefix_len..])
    }
}
