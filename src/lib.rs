#![doc = include_str!("../README.md")]

#![cfg_attr(not(feature = "std"), no_std)]
#![cfg_attr(feature = "simd", feature(portable_simd))]

mod address;
mod decoder;
mod encoder;
mod error;
mod simd;
mod types;
mod wire;

#[cfg(feature = "wasm")]
pub mod wasm;

pub use address::{Matcher, match_address_pattern, verify_address, verify_address_pattern};
pub use decoder::{
    DecodeArgs, MTU, OscArg, OscArray, OscBundle, OscMessage, OscPacket, decode_tcp, decode_udp,
};
pub use encoder::{
    EncodeArgs, Writer, encode_message, encode_packet, encoded_message_size, packet_encoded_size,
};
#[cfg(feature = "alloc")]
pub use encoder::{
    VecWriter, encode_message_into_vec, encode_message_to_vec, encode_packet_into_vec,
    encode_packet_to_vec,
};
pub use error::{OscError, Result};
pub use types::{Inf, Nil, OscColor, OscMidi, OscPacketRef, OscTime, OscValue, Symbol};

#[cfg(test)]
mod no_std_tests {
    use super::*;

    #[test]
    fn no_std_encode_decode_roundtrip() {
        let mut buf = [0u8; 256];
        let args = (42i32, 0.5f32, true, "osc", &[1u8, 2, 3][..], Nil, Inf);
        let expected_size = encoded_message_size("/no_std/test", &args);
        let n = encode_message(&mut buf, "/no_std/test", args).unwrap();
        assert_eq!(n, expected_size);

        let pkt = decode_udp(&buf[..n]).unwrap();
        let msg = pkt.as_message().unwrap();
        assert_eq!(msg.addr(), "/no_std/test");
        let decoded: (i32, f32, bool, &str, &[u8], Nil, Inf) = msg.decode().unwrap();
        assert_eq!(decoded, (42, 0.5, true, "osc", &[1u8, 2, 3][..], Nil, Inf));
    }

    #[test]
    fn no_std_writer_bundle_and_matcher() {
        let mut buf = [0u8; 256];
        let mut w = Writer::new(&mut buf);
        w.bundle(OscTime::IMMEDIATE, |b| {
            b.message("/ch/1/gain", &[0.25f32, 0.5, 0.75, 1.0])?;
            Ok(())
        })
        .unwrap();

        let pkt = decode_udp(w.as_bytes()).unwrap();
        let bundle = pkt.as_bundle().unwrap();
        let child = bundle.packets().next().unwrap().as_message().unwrap();

        let matcher = Matcher::new("/ch/[0-9]/{gain,pan}").unwrap();
        assert!(matcher.match_address(child.addr()));

        let mut out = [0.0f32; 4];
        assert_eq!(child.decode_f32_slice(&mut out).unwrap(), 4);
        assert_eq!(out, [0.25, 0.5, 0.75, 1.0]);
    }
}
