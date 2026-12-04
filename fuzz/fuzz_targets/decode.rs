#![no_main]

use std::hint::black_box;

use fastosc::{OscArg, OscPacket, decode_tcp, decode_udp};
use libfuzzer_sys::fuzz_target;

fn visit_args<'a>(args: impl Iterator<Item = OscArg<'a>>) {
    for arg in args {
        match arg {
            OscArg::Array(array) => visit_args(array.iter()),
            value => {
                black_box(value);
            }
        }
    }
}

fn visit_packet(packet: OscPacket<'_>) {
    match packet {
        OscPacket::Message(message) => visit_args(message.args()),
        OscPacket::Bundle(bundle) => {
            for child in bundle.packets() {
                visit_packet(child);
            }
        }
    }
}

fuzz_target!(|data: &[u8]| {
    if let Ok(packet) = decode_udp(data) {
        visit_packet(packet);
    }
    if let Ok((_, Some(packet))) = decode_tcp(data) {
        visit_packet(packet);
    }
});
