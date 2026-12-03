use criterion::{Criterion, Throughput, black_box, criterion_group, criterion_main};

use fastosc::{
    Matcher, OscPacket, OscPacketRef, OscTime, OscValue, Writer, decode_udp, encode_message,
    encode_message_to_vec, encode_packet, encode_packet_into_vec, encode_packet_to_vec,
};
use oscr::wire::Serialize as OscrSerialize;

fn bench_decode(c: &mut Criterion) {
    // 1. Typical VRChat / real-time audio message: address + 1 float.
    let small_msg_bytes = encode_message_to_vec("/avatar/parameters/VelocityX", (0.5f32,));

    let mut group = c.benchmark_group("decode/small_message_1f");
    group.throughput(Throughput::Bytes(small_msg_bytes.len() as u64));

    group.bench_function("rosc", |b| {
        b.iter(|| black_box(rosc::decoder::decode_udp(black_box(&small_msg_bytes)).unwrap()))
    });
    group.bench_function("osc_codec10", |b| {
        b.iter(|| black_box(osc_codec10::decode_message(black_box(&small_msg_bytes)).unwrap()))
    });
    group.bench_function("tinyosc", |b| {
        b.iter(|| black_box(tinyosc::Message::deserialize(black_box(&small_msg_bytes)).unwrap()))
    });
    group.bench_function("oscr", |b| {
        b.iter(|| {
            let pkt = oscr::wire::parse_packet(black_box(&small_msg_bytes)).unwrap();
            if let oscr::PacketRef::Message(m) = pkt {
                let addr = m.pattern_raw().to_str().unwrap();
                let arg = m.args().next().unwrap().unwrap();
                black_box((addr, arg));
            }
        })
    });
    group.bench_function("fastosc/decode_udp", |b| {
        b.iter(|| black_box(decode_udp(black_box(&small_msg_bytes)).unwrap()))
    });
    group.bench_function("fastosc/decode_and_extract_tuple", |b| {
        b.iter(|| {
            let pkt = decode_udp(black_box(&small_msg_bytes)).unwrap();
            let msg = pkt.as_message().unwrap();
            let (v,): (f32,) = msg.decode().unwrap();
            black_box((msg.addr(), v))
        })
    });
    group.finish();

    // 2. rosc's own benchmark packet: Lemur bundle (72 bytes, 1 message with 4 floats).
    let lemur_bundle: [u8; 72] = [
        35, 98, 117, 110, 100, 108, 101, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 52, 47, 79, 83, 67,
        73, 76, 76, 65, 84, 79, 82, 83, 47, 79, 83, 67, 50, 47, 65, 68, 83, 82, 47, 122, 0, 0, 0,
        0, 44, 102, 102, 102, 102, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ];

    let mut group = c.benchmark_group("decode/lemur_bundle_4f");
    group.throughput(Throughput::Bytes(lemur_bundle.len() as u64));

    group.bench_function("rosc", |b| {
        b.iter(|| black_box(rosc::decoder::decode_udp(black_box(&lemur_bundle)).unwrap()))
    });
    group.bench_function("osc_codec10", |b| {
        b.iter(|| black_box(osc_codec10::decode_bundle(black_box(&lemur_bundle)).unwrap()))
    });
    group.bench_function("fastosc/decode_udp", |b| {
        b.iter(|| black_box(decode_udp(black_box(&lemur_bundle)).unwrap()))
    });
    group.bench_function("fastosc/decode_and_iterate_all", |b| {
        b.iter(|| {
            let pkt = decode_udp(black_box(&lemur_bundle)).unwrap();
            let bundle = pkt.as_bundle().unwrap();
            let mut sum = 0.0f32;
            for child in bundle.packets() {
                let msg = child.as_message().unwrap();
                let (a, b_, c_, d): (f32, f32, f32, f32) = msg.decode().unwrap();
                sum += a + b_ + c_ + d;
            }
            black_box(sum)
        })
    });
    group.finish();

    // 3. Large mixed message: 100 strings + 100 ints + 100 floats.
    let string_pool: Vec<String> = (0..100).map(|i| format!("param_value_{i:04}")).collect();
    let mut mixed_vals = Vec::with_capacity(300);
    for (i, s) in string_pool.iter().enumerate() {
        mixed_vals.push(OscValue::String(s.as_str()));
        mixed_vals.push(OscValue::Int(i as i32));
        mixed_vals.push(OscValue::Float(i as f32 * 0.25));
    }
    let mixed_bytes = encode_packet_to_vec(&OscPacketRef::Message {
        addr: "/mixer/channels/batch",
        args: &mixed_vals,
    });

    let mut group = c.benchmark_group("decode/large_mixed_300args");
    group.throughput(Throughput::Bytes(mixed_bytes.len() as u64));

    group.bench_function("rosc", |b| {
        b.iter(|| black_box(rosc::decoder::decode_udp(black_box(&mixed_bytes)).unwrap()))
    });
    group.bench_function("osc_codec10", |b| {
        b.iter(|| black_box(osc_codec10::decode_message(black_box(&mixed_bytes)).unwrap()))
    });
    group.bench_function("tinyosc", |b| {
        b.iter(|| black_box(tinyosc::Message::deserialize(black_box(&mixed_bytes)).unwrap()))
    });
    group.bench_function("oscr", |b| {
        b.iter(|| {
            let pkt = oscr::wire::parse_packet(black_box(&mixed_bytes)).unwrap();
            let mut acc = 0usize;
            if let oscr::PacketRef::Message(m) = pkt {
                for arg in m.args() {
                    match arg.unwrap() {
                        oscr::ArgRef::String(s) => acc += s.len(),
                        oscr::ArgRef::Int32(v) => acc = acc.wrapping_add(v as usize),
                        oscr::ArgRef::Float(f) => acc = acc.wrapping_add(f.to_bits() as usize),
                        _ => {}
                    }
                }
            }
            black_box(acc)
        })
    });
    group.bench_function("fastosc", |b| {
        b.iter(|| {
            let pkt = decode_udp(black_box(&mixed_bytes)).unwrap();
            let msg = pkt.as_message().unwrap();
            let mut acc = 0usize;
            for arg in msg.args() {
                match arg {
                    fastosc::OscArg::String(s) => acc += s.len(),
                    fastosc::OscArg::Int(v) => acc = acc.wrapping_add(v as usize),
                    fastosc::OscArg::Float(f) => acc = acc.wrapping_add(f.to_bits() as usize),
                    _ => {}
                }
            }
            black_box(acc)
        })
    });
    group.finish();

    // 4. Long 1024-byte ASCII string argument (highlights SIMD string scanning + ASCII check).
    let long_str = "a".repeat(1024);
    let long_str_bytes = encode_message_to_vec("/chat/message/payload/long", (long_str.as_str(),));

    let mut group = c.benchmark_group("decode/long_string_1kb");
    group.throughput(Throughput::Bytes(long_str_bytes.len() as u64));

    group.bench_function("rosc", |b| {
        b.iter(|| black_box(rosc::decoder::decode_udp(black_box(&long_str_bytes)).unwrap()))
    });
    group.bench_function("osc_codec10", |b| {
        b.iter(|| black_box(osc_codec10::decode_message(black_box(&long_str_bytes)).unwrap()))
    });
    group.bench_function("tinyosc", |b| {
        b.iter(|| black_box(tinyosc::Message::deserialize(black_box(&long_str_bytes)).unwrap()))
    });
    group.bench_function("oscr", |b| {
        b.iter(|| {
            let pkt = oscr::wire::parse_packet(black_box(&long_str_bytes)).unwrap();
            if let oscr::PacketRef::Message(m) = pkt
                && let oscr::ArgRef::String(s) = m.args().next().unwrap().unwrap()
            {
                black_box(s.to_str().unwrap());
            }
        })
    });
    group.bench_function("fastosc", |b| {
        b.iter(|| {
            let pkt = decode_udp(black_box(&long_str_bytes)).unwrap();
            let (s,): (&str,) = pkt.as_message().unwrap().decode().unwrap();
            black_box(s)
        })
    });
    group.finish();

    // 5. Bulk 1024 floats (audio FFT / blendshapes - highlights SIMD tag check + SIMD bswap).
    let floats_1024: Vec<f32> = (0..1024).map(|i| i as f32 * 0.01).collect();
    let floats_1024_bytes = encode_message_to_vec("/dsp/fft/spectrum", floats_1024.as_slice());

    let mut group = c.benchmark_group("decode/bulk_1024_floats");
    group.throughput(Throughput::Bytes(floats_1024_bytes.len() as u64));

    group.bench_function("rosc", |b| {
        b.iter(|| black_box(rosc::decoder::decode_udp(black_box(&floats_1024_bytes)).unwrap()))
    });
    group.bench_function("osc_codec10", |b| {
        b.iter(|| black_box(osc_codec10::decode_message(black_box(&floats_1024_bytes)).unwrap()))
    });
    group.bench_function("oscr", |b| {
        let mut out = vec![0.0f32; 1024];
        b.iter(|| {
            let pkt = oscr::wire::parse_packet(black_box(&floats_1024_bytes)).unwrap();
            if let oscr::PacketRef::Message(m) = pkt {
                for (slot, arg) in out.iter_mut().zip(m.args()) {
                    if let oscr::ArgRef::Float(v) = arg.unwrap() {
                        *slot = v;
                    }
                }
            }
            black_box(out[1023])
        })
    });
    group.bench_function("fastosc/decode_f32_slice", |b| {
        let mut out = vec![0.0f32; 1024];
        b.iter(|| {
            let pkt = decode_udp(black_box(&floats_1024_bytes)).unwrap();
            let n = pkt.as_message().unwrap().decode_f32_slice(&mut out).unwrap();
            black_box((n, out[1023]))
        })
    });
    group.finish();

    // 6. Bundle with 64 messages.
    let mut batch_buf = vec![0u8; 8192];
    let mut sw = Writer::new(&mut batch_buf);
    let batch_len = sw
        .bundle(OscTime::IMMEDIATE, |b| {
            for i in 0..64 {
                b.message("/synth/voice/update", (i, i as f32 * 110.0, 0.75f32, true))?;
            }
            Ok(())
        })
        .unwrap();
    let batch_bytes = &batch_buf[..batch_len];

    let mut group = c.benchmark_group("decode/bundle_64_msgs");
    group.throughput(Throughput::Bytes(batch_bytes.len() as u64));

    group.bench_function("rosc", |b| {
        b.iter(|| black_box(rosc::decoder::decode_udp(black_box(batch_bytes)).unwrap()))
    });
    group.bench_function("fastosc", |b| {
        b.iter(|| {
            let pkt = decode_udp(black_box(batch_bytes)).unwrap();
            let mut acc = 0u64;
            if let OscPacket::Bundle(bundle) = pkt {
                for child in bundle.packets() {
                    let msg = child.as_message().unwrap();
                    let (id, freq, amp, active): (i32, f32, f32, bool) = msg.decode().unwrap();
                    acc = acc
                        .wrapping_add(id as u64)
                        .wrapping_add(freq.to_bits() as u64)
                        .wrapping_add(amp.to_bits() as u64)
                        .wrapping_add(active as u64);
                }
            }
            black_box(acc)
        })
    });
    group.finish();
}

fn bench_encode(c: &mut Criterion) {
    // 1. Small typical message: /avatar/parameters/VelocityX ,f 0.5
    let rosc_small = rosc::OscPacket::Message(rosc::OscMessage {
        addr: "/avatar/parameters/VelocityX".into(),
        args: vec![rosc::OscType::Float(0.5)],
    });
    let codec10_small = osc_types10::Message::new(
        "/avatar/parameters/VelocityX",
        vec![osc_types10::OscType::Float(0.5)],
    );
    let tiny_small = tinyosc::Message {
        path: "/avatar/parameters/VelocityX",
        arguments: vec![tinyosc::Argument::f(0.5)],
    };
    let mut oscr_mb = oscr::Message::builder();
    let oscr_small = oscr_mb
        .address(oscr::Address::new("/avatar/parameters/VelocityX").unwrap())
        .arg(oscr::Arg::Float(0.5))
        .build();
    let fast_small_args = [OscValue::Float(0.5)];
    let fast_small = OscPacketRef::Message {
        addr: "/avatar/parameters/VelocityX",
        args: &fast_small_args,
    };
    let expected_small = rosc::encoder::encode(&rosc_small).unwrap();

    let mut group = c.benchmark_group("encode/small_message_1f");
    group.throughput(Throughput::Bytes(expected_small.len() as u64));

    group.bench_function("rosc/alloc", |b| {
        b.iter(|| black_box(rosc::encoder::encode(black_box(&rosc_small)).unwrap()))
    });
    group.bench_function("rosc/reused_vec", |b| {
        let mut buf = Vec::with_capacity(256);
        b.iter(|| {
            buf.clear();
            rosc::encoder::encode_into(black_box(&rosc_small), &mut buf).unwrap();
            black_box(buf.len())
        })
    });
    group.bench_function("osc_codec10/alloc", |b| {
        b.iter(|| black_box(osc_codec10::encode_message(black_box(&codec10_small))))
    });
    group.bench_function("tinyosc/alloc", |b| {
        b.iter(|| black_box(tiny_small.serialize().unwrap()))
    });
    group.bench_function("oscr/slice", |b| {
        let mut buf = [0u8; 256];
        b.iter(|| {
            let mut slice = buf.as_mut_slice();
            oscr_small.serialize(&mut slice).unwrap();
            black_box(256 - slice.len())
        })
    });
    group.bench_function("fastosc/packet_into_vec", |b| {
        let mut buf = Vec::with_capacity(256);
        b.iter(|| {
            buf.clear();
            black_box(encode_packet_into_vec(&mut buf, black_box(&fast_small)))
        })
    });
    group.bench_function("fastosc/tuple_to_slice", |b| {
        let mut buf = [0u8; 256];
        b.iter(|| {
            let n = encode_message(
                &mut buf,
                black_box("/avatar/parameters/VelocityX"),
                (black_box(0.5f32),),
            )
            .unwrap();
            black_box(n)
        })
    });
    group.finish();

    // 2. 1000 ints (mirrors rosc's encoder_bench.rs + showcases SIMD I32Args).
    let raw_ints: Vec<i32> = (0..1000).collect();
    let rosc_1000i = rosc::OscPacket::Message(rosc::OscMessage {
        addr: "/OSC/Ints".into(),
        args: raw_ints.iter().copied().map(rosc::OscType::Int).collect(),
    });
    let codec10_1000i = osc_types10::Message::new(
        "/OSC/Ints",
        raw_ints
            .iter()
            .copied()
            .map(osc_types10::OscType::Int)
            .collect(),
    );
    let tiny_1000i = tinyosc::Message {
        path: "/OSC/Ints",
        arguments: raw_ints.iter().copied().map(tinyosc::Argument::i).collect(),
    };
    let mut oscr_1000i_b = oscr::Message::builder();
    oscr_1000i_b.address(oscr::Address::new("/OSC/Ints").unwrap());
    for &v in &raw_ints {
        oscr_1000i_b.arg(oscr::Arg::Int32(v));
    }
    let oscr_1000i = oscr_1000i_b.build();
    let fast_1000i_args: Vec<OscValue<'_>> = raw_ints.iter().copied().map(OscValue::Int).collect();
    let fast_1000i = OscPacketRef::Message {
        addr: "/OSC/Ints",
        args: &fast_1000i_args,
    };
    let expected_1000i = rosc::encoder::encode(&rosc_1000i).unwrap();

    let mut group = c.benchmark_group("encode/1000_ints");
    group.throughput(Throughput::Bytes(expected_1000i.len() as u64));

    group.bench_function("rosc/reused_vec", |b| {
        let mut buf = Vec::with_capacity(8192);
        b.iter(|| {
            buf.clear();
            rosc::encoder::encode_into(black_box(&rosc_1000i), &mut buf).unwrap();
            black_box(buf.len())
        })
    });
    group.bench_function("osc_codec10/alloc", |b| {
        b.iter(|| black_box(osc_codec10::encode_message(black_box(&codec10_1000i))))
    });
    group.bench_function("tinyosc/alloc", |b| {
        b.iter(|| black_box(tiny_1000i.serialize().unwrap()))
    });
    group.bench_function("oscr/slice", |b| {
        let mut buf = vec![0u8; 8192];
        b.iter(|| {
            let mut slice = buf.as_mut_slice();
            oscr_1000i.serialize(&mut slice).unwrap();
            black_box(8192 - slice.len())
        })
    });
    group.bench_function("fastosc/dynamic_packet_to_slice", |b| {
        let mut buf = vec![0u8; 8192];
        b.iter(|| black_box(encode_packet(&mut buf, black_box(&fast_1000i)).unwrap()))
    });
    group.bench_function("fastosc/slice_simd_to_slice", |b| {
        let mut buf = vec![0u8; 8192];
        b.iter(|| {
            let n = encode_message(&mut buf, "/OSC/Ints", black_box(raw_ints.as_slice())).unwrap();
            black_box(n)
        })
    });
    group.finish();

    // 3. 1000 strings.
    let strings: Vec<String> = (0..1000).map(|i| i.to_string()).collect();
    let rosc_1000s = rosc::OscPacket::Message(rosc::OscMessage {
        addr: "/OSC/Strings".into(),
        args: strings
            .iter()
            .map(|s| rosc::OscType::String(s.clone()))
            .collect(),
    });
    let codec10_1000s = osc_types10::Message::new(
        "/OSC/Strings",
        strings
            .iter()
            .map(|s| osc_types10::OscType::String(s.as_str()))
            .collect(),
    );
    let mut oscr_1000s_b = oscr::Message::builder();
    oscr_1000s_b.address(oscr::Address::new("/OSC/Strings").unwrap());
    for s in &strings {
        oscr_1000s_b.arg(oscr::Arg::String(oscr::ZString::from(s.as_str())));
    }
    let oscr_1000s = oscr_1000s_b.build();
    let fast_1000s_args: Vec<OscValue<'_>> =
        strings.iter().map(|s| OscValue::String(s.as_str())).collect();
    let fast_1000s = OscPacketRef::Message {
        addr: "/OSC/Strings",
        args: &fast_1000s_args,
    };
    let expected_1000s = rosc::encoder::encode(&rosc_1000s).unwrap();

    let mut group = c.benchmark_group("encode/1000_strings");
    group.throughput(Throughput::Bytes(expected_1000s.len() as u64));

    group.bench_function("rosc/reused_vec", |b| {
        let mut buf = Vec::with_capacity(8192);
        b.iter(|| {
            buf.clear();
            rosc::encoder::encode_into(black_box(&rosc_1000s), &mut buf).unwrap();
            black_box(buf.len())
        })
    });
    group.bench_function("osc_codec10/alloc", |b| {
        b.iter(|| black_box(osc_codec10::encode_message(black_box(&codec10_1000s))))
    });
    group.bench_function("oscr/slice", |b| {
        let mut buf = vec![0u8; 8192];
        b.iter(|| {
            let mut slice = buf.as_mut_slice();
            oscr_1000s.serialize(&mut slice).unwrap();
            black_box(8192 - slice.len())
        })
    });
    group.bench_function("fastosc/packet_to_slice", |b| {
        let mut buf = vec![0u8; 8192];
        b.iter(|| black_box(encode_packet(&mut buf, black_box(&fast_1000s)).unwrap()))
    });
    group.finish();

    // 4. Bundle with 64 messages.
    let rosc_bundle = rosc::OscPacket::Bundle(rosc::OscBundle {
        timetag: rosc::OscTime {
            seconds: 0,
            fractional: 1,
        },
        content: (0..64)
            .map(|i| {
                rosc::OscPacket::Message(rosc::OscMessage {
                    addr: "/synth/voice/update".into(),
                    args: vec![
                        rosc::OscType::Int(i),
                        rosc::OscType::Float(i as f32 * 110.0),
                        rosc::OscType::Float(0.75),
                        rosc::OscType::Bool(true),
                    ],
                })
            })
            .collect(),
    });
    let mut oscr_bb = oscr::Bundle::builder();
    oscr_bb.time(oscr::TimeTag::IMMEDIATE);
    for i in 0..64 {
        let mut mb = oscr::Message::builder();
        let m = mb
            .address(oscr::Address::new("/synth/voice/update").unwrap())
            .arg(oscr::Arg::Int32(i))
            .arg(oscr::Arg::Float(i as f32 * 110.0))
            .arg(oscr::Arg::Float(0.75))
            .arg(oscr::Arg::True)
            .build();
        oscr_bb.message(m);
    }
    let oscr_bundle = oscr_bb.build();
    let fast_arg_rows: Vec<[OscValue<'static>; 4]> = (0..64)
        .map(|i| {
            [
                OscValue::Int(i),
                OscValue::Float(i as f32 * 110.0),
                OscValue::Float(0.75),
                OscValue::Bool(true),
            ]
        })
        .collect();
    let fast_children: Vec<OscPacketRef<'_>> = fast_arg_rows
        .iter()
        .map(|row| OscPacketRef::Message {
            addr: "/synth/voice/update",
            args: row.as_slice(),
        })
        .collect();
    let fast_bundle = OscPacketRef::Bundle {
        timetag: OscTime::IMMEDIATE,
        packets: &fast_children,
    };
    let expected_bundle = rosc::encoder::encode(&rosc_bundle).unwrap();

    let mut group = c.benchmark_group("encode/bundle_64_msgs");
    group.throughput(Throughput::Bytes(expected_bundle.len() as u64));

    group.bench_function("rosc/reused_vec", |b| {
        let mut buf = Vec::with_capacity(8192);
        b.iter(|| {
            buf.clear();
            rosc::encoder::encode_into(black_box(&rosc_bundle), &mut buf).unwrap();
            black_box(buf.len())
        })
    });
    group.bench_function("oscr/slice", |b| {
        let mut buf = vec![0u8; 8192];
        b.iter(|| {
            let mut slice = buf.as_mut_slice();
            oscr_bundle.serialize(&mut slice).unwrap();
            black_box(8192 - slice.len())
        })
    });
    group.bench_function("fastosc/packet_alloc", |b| {
        b.iter(|| black_box(encode_packet_to_vec(black_box(&fast_bundle))))
    });
    group.bench_function("fastosc/slice_writer", |b| {
        let mut buf = vec![0u8; 8192];
        b.iter(|| {
            let mut sw = Writer::new(&mut buf);
            let n = sw
                .bundle(OscTime::IMMEDIATE, |bw| {
                    for i in 0..64 {
                        bw.message("/synth/voice/update", (i, i as f32 * 110.0, 0.75f32, true))?;
                    }
                    Ok(())
                })
                .unwrap();
            black_box(n)
        })
    });
    group.finish();
}

fn bench_address_matching(c: &mut Criterion) {
    let pattern = "/oscillator/[0-9]/{frequency,phase}";
    let addr_hit = "/oscillator/7/phase";
    let addr_miss = "/oscillator/7/detune";

    let rosc_matcher = rosc::address::Matcher::new(pattern).unwrap();
    let rosc_hit = rosc::address::OscAddress::new(addr_hit.into()).unwrap();
    let rosc_miss = rosc::address::OscAddress::new(addr_miss.into()).unwrap();

    let fast_matcher = Matcher::new(pattern).unwrap();

    let mut group = c.benchmark_group("address/match_pattern");
    group.bench_function("rosc/matcher_new", |b| {
        b.iter(|| black_box(rosc::address::Matcher::new(black_box(pattern)).unwrap()))
    });
    group.bench_function("fastosc/matcher_new", |b| {
        b.iter(|| black_box(Matcher::new(black_box(pattern)).unwrap()))
    });
    group.bench_function("rosc/match_hit", |b| {
        b.iter(|| black_box(rosc_matcher.match_address(black_box(&rosc_hit))))
    });
    group.bench_function("fastosc/match_hit", |b| {
        b.iter(|| black_box(fast_matcher.match_address(black_box(addr_hit))))
    });
    group.bench_function("rosc/match_miss", |b| {
        b.iter(|| black_box(rosc_matcher.match_address(black_box(&rosc_miss))))
    });
    group.bench_function("fastosc/match_miss", |b| {
        b.iter(|| black_box(fast_matcher.match_address(black_box(addr_miss))))
    });
    group.finish();
}

criterion_group!(benches, bench_decode, bench_encode, bench_address_matching);
criterion_main!(benches);
