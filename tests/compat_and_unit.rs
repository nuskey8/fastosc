use fastosc::{
    Inf, Matcher, Nil, OscArg, OscColor, OscError, OscMidi, OscPacket, OscPacketRef, OscTime,
    OscValue, Symbol, VecWriter, Writer, decode_tcp, decode_udp, encode_message,
    encode_message_into_vec, encode_message_to_vec, encode_packet, encode_packet_into_vec,
    encode_packet_to_vec, encoded_message_size, match_address_pattern, packet_encoded_size,
    verify_address, verify_address_pattern,
};

#[test]
fn roundtrip_all_osc_types_and_rosc_byte_compat() {
    let nested_inner = [OscValue::Int(10), OscValue::Float(2.5)];
    let array_items = [
        OscValue::String("hi"),
        OscValue::Array(&nested_inner),
        OscValue::Bool(true),
    ];

    let args = [
        OscValue::Int(-42),
        OscValue::Float(3.5),
        OscValue::String("hello world"),
        OscValue::Blob(&[1, 2, 3, 4, 5]),
        OscValue::Long(0x0123_4567_89AB_CDEF),
        OscValue::Time(OscTime::new(123456, 789012)),
        OscValue::Double(-9876.54321),
        OscValue::Char('A'),
        OscValue::Color(OscColor::new(10, 20, 30, 255)),
        OscValue::Midi(OscMidi::new(1, 0x90, 60, 127)),
        OscValue::Bool(true),
        OscValue::Bool(false),
        OscValue::Nil,
        OscValue::Inf,
        OscValue::Array(&array_items),
    ];

    let fast_pkt = OscPacketRef::Message {
        addr: "/test/all",
        args: &args,
    };
    let fast_bytes = encode_packet_to_vec(&fast_pkt);

    // Build identical packet in rosc and compare wire bytes byte-for-byte!
    let rosc_pkt = rosc::OscPacket::Message(rosc::OscMessage {
        addr: "/test/all".into(),
        args: vec![
            rosc::OscType::Int(-42),
            rosc::OscType::Float(3.5),
            rosc::OscType::String("hello world".into()),
            rosc::OscType::Blob(vec![1, 2, 3, 4, 5]),
            rosc::OscType::Long(0x0123_4567_89AB_CDEF),
            rosc::OscType::Time(rosc::OscTime {
                seconds: 123456,
                fractional: 789012,
            }),
            rosc::OscType::Double(-9876.54321),
            rosc::OscType::Char('A'),
            rosc::OscType::Color(rosc::OscColor {
                red: 10,
                green: 20,
                blue: 30,
                alpha: 255,
            }),
            rosc::OscType::Midi(rosc::OscMidiMessage {
                port: 1,
                status: 0x90,
                data1: 60,
                data2: 127,
            }),
            rosc::OscType::Bool(true),
            rosc::OscType::Bool(false),
            rosc::OscType::Nil,
            rosc::OscType::Inf,
            rosc::OscType::Array(rosc::OscArray {
                content: vec![
                    rosc::OscType::String("hi".into()),
                    rosc::OscType::Array(rosc::OscArray {
                        content: vec![rosc::OscType::Int(10), rosc::OscType::Float(2.5)],
                    }),
                    rosc::OscType::Bool(true),
                ],
            }),
        ],
    });
    let rosc_bytes = rosc::encoder::encode(&rosc_pkt).unwrap();
    assert_eq!(fast_bytes, rosc_bytes);

    // Base slice encoding matches identically.
    let mut slice_buf = [0u8; 512];
    let n = encode_packet(&mut slice_buf, &fast_pkt).unwrap();
    assert_eq!(&slice_buf[..n], fast_bytes.as_slice());

    // Vec append matches identically.
    let mut appended = Vec::new();
    let n2 = encode_packet_into_vec(&mut appended, &fast_pkt);
    assert_eq!(n2, fast_bytes.len());
    assert_eq!(appended, fast_bytes);

    // Decode with fastosc (full upfront validation, infallible iterators!).
    let decoded = decode_udp(&fast_bytes).unwrap();
    let msg = decoded.as_message().unwrap();
    assert_eq!(msg.addr(), "/test/all");
    let decoded_args: Vec<OscArg<'_>> = msg.args().collect();
    assert_eq!(decoded_args.len(), 15);
    assert_eq!(decoded_args[0], OscArg::Int(-42));
    assert_eq!(decoded_args[1], OscArg::Float(3.5));
    assert_eq!(decoded_args[2], OscArg::String("hello world"));
    assert_eq!(decoded_args[3], OscArg::Blob(&[1, 2, 3, 4, 5]));
    assert_eq!(decoded_args[4], OscArg::Long(0x0123_4567_89AB_CDEF));
    assert_eq!(decoded_args[5], OscArg::Time(OscTime::new(123456, 789012)));
    assert_eq!(decoded_args[6], OscArg::Double(-9876.54321));
    assert_eq!(decoded_args[7], OscArg::Char('A'));
    assert_eq!(decoded_args[8], OscArg::Color(OscColor::new(10, 20, 30, 255)));
    assert_eq!(decoded_args[9], OscArg::Midi(OscMidi::new(1, 0x90, 60, 127)));
    assert_eq!(decoded_args[10], OscArg::Bool(true));
    assert_eq!(decoded_args[11], OscArg::Bool(false));
    assert_eq!(decoded_args[12], OscArg::Nil);
    assert_eq!(decoded_args[13], OscArg::Inf);

    let outer_arr = decoded_args[14].as_array().unwrap();
    let outer_items: Vec<_> = outer_arr.iter().collect();
    assert_eq!(outer_items.len(), 3);
    assert_eq!(outer_items[0], OscArg::String("hi"));
    let inner_arr = outer_items[1].as_array().unwrap();
    let inner_items: Vec<_> = inner_arr.iter().collect();
    assert_eq!(inner_items, vec![OscArg::Int(10), OscArg::Float(2.5)]);
    assert_eq!(outer_items[2], OscArg::Bool(true));

    // Also decode fastosc bytes with rosc!
    let (rosc_rem, rosc_decoded) = rosc::decoder::decode_udp(&fast_bytes).unwrap();
    assert!(rosc_rem.is_empty());
    assert_eq!(rosc_decoded, rosc_pkt);
}

#[test]
fn symbol_and_unicode_strings_and_all_alignments() {
    for len in 0..=40 {
        let s: String = (0..len)
            .map(|i| match i % 5 {
                0 => '\x01',
                1 => 'a',
                2 => 'Z',
                3 => '\x7f',
                _ => '/',
            })
            .collect();
        let bytes = encode_message_to_vec("/align", (s.as_str(), Symbol(s.as_str())));
        let pkt = decode_udp(&bytes).unwrap();
        let msg = pkt.as_message().unwrap();
        let (s1, Symbol(s2)): (&str, Symbol<'_>) = msg.decode().unwrap();
        assert_eq!(s1, s);
        assert_eq!(s2, s);
    }

    let utf8_samples = [
        "あ",
        "aあ",
        "abあ",
        "abcあ",
        "abcdあ",
        "こんにちは世界",
        "🎵OSC🎶高速実装🚀",
        "éàüö",
    ];
    for sample in utf8_samples {
        let bytes = encode_message_to_vec("/utf8", (sample, 123i32));
        let pkt = decode_udp(&bytes).unwrap();
        let (decoded, num): (&str, i32) = pkt.as_message().unwrap().decode().unwrap();
        assert_eq!(decoded, sample);
        assert_eq!(num, 123);

        // Also test when string is the LAST argument (exact-tail O(1) path).
        let bytes_last = encode_message_to_vec("/utf8_last", (123i32, sample));
        let pkt_last = decode_udp(&bytes_last).unwrap();
        let (num2, decoded2): (i32, &str) = pkt_last.as_message().unwrap().decode().unwrap();
        assert_eq!(num2, 123);
        assert_eq!(decoded2, sample);
    }
}

#[test]
fn blobs_all_lengths_0_to_20() {
    for len in 0..=20 {
        let data: Vec<u8> = (0..len).map(|i| (i * 17 + 1) as u8).collect();
        let bytes = encode_message_to_vec("/blob", (data.as_slice(), 99i32));
        let pkt = decode_udp(&bytes).unwrap();
        let (decoded, tail): (&[u8], i32) = pkt.as_message().unwrap().decode().unwrap();
        assert_eq!(decoded, data.as_slice());
        assert_eq!(tail, 99);
    }
}

#[test]
fn typed_tuple_encode_and_decode() {
    let mut buf = [0u8; 256];
    let n = encode_message(
        &mut buf,
        "/avatar/parameters/Velocity",
        (1.25f32, -0.5f32, 42i32, true, "ok", Nil, Inf),
    )
    .unwrap();

    let pkt = decode_udp(&buf[..n]).unwrap();
    let msg = pkt.as_message().unwrap();
    assert_eq!(msg.addr(), "/avatar/parameters/Velocity");

    let (vx, vy, id, flag, label, _, _): (f32, f32, i32, bool, &str, Nil, Inf) =
        msg.decode().unwrap();
    assert_eq!(vx, 1.25);
    assert_eq!(vy, -0.5);
    assert_eq!(id, 42);
    assert!(flag);
    assert_eq!(label, "ok");

    assert_eq!(msg.decode::<(f32, f32)>(), Err(OscError::ArgCountMismatch));
    assert_eq!(
        msg.decode::<(i32, f32, i32, bool, &str, Nil, Inf)>(),
        Err(OscError::TypeMismatch)
    );

    let nums = [
        OscValue::Int(1),
        OscValue::Int(2),
        OscValue::Int(3),
        OscValue::Int(4),
    ];
    let mut v = Vec::new();
    encode_message_into_vec(&mut v, "/arr", (OscValue::Array(&nums),));
    let msg = decode_udp(&v).unwrap().as_message().unwrap();
    let arr = msg.args().next().unwrap().as_array().unwrap();
    let vals: Vec<i32> = arr.iter().map(|a| a.as_int().unwrap()).collect();
    assert_eq!(vals, vec![1, 2, 3, 4]);
}

#[test]
fn nested_bundles_writer_vec_writer_and_rosc_compat() {
    let raw_lemur: [u8; 72] = [
        35, 98, 117, 110, 100, 108, 101, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 52, 47, 79, 83, 67,
        73, 76, 76, 65, 84, 79, 82, 83, 47, 79, 83, 67, 50, 47, 65, 68, 83, 82, 47, 122, 0, 0, 0,
        0, 44, 102, 102, 102, 102, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ];
    let pkt = decode_udp(&raw_lemur).unwrap();
    let b = pkt.as_bundle().unwrap();
    assert_eq!(b.timetag(), OscTime::IMMEDIATE);
    let children: Vec<_> = b.packets().collect();
    assert_eq!(children.len(), 1);
    let m = children[0].as_message().unwrap();
    assert_eq!(m.addr(), "/OSCILLATORS/OSC2/ADSR/z");
    assert_eq!(m.decode::<(f32, f32, f32, f32)>().unwrap(), (0.0, 0.0, 0.0, 0.0));

    let mut slice_buf = [0u8; 512];
    let mut sw = Writer::new(&mut slice_buf);
    sw.bundle(OscTime::new(100, 200), |b| {
        b.message("/a", (1i32, 2.0f32))?;
        b.bundle(OscTime::IMMEDIATE, |inner| {
            inner.message("/b/c", ("hello", true))?;
            Ok(())
        })?;
        Ok(())
    })
    .unwrap();
    let sw_bytes = sw.finish();

    let mut vw_buf = Vec::new();
    let mut vw = VecWriter::new(&mut vw_buf);
    vw.bundle(OscTime::new(100, 200), |b| {
        b.message("/a", (1i32, 2.0f32));
        b.bundle(OscTime::IMMEDIATE, |inner| {
            inner.message("/b/c", ("hello", true));
        });
    });

    let inner_msg = OscPacketRef::Message {
        addr: "/b/c",
        args: &[OscValue::String("hello"), OscValue::Bool(true)],
    };
    let inner_bundle = OscPacketRef::Bundle {
        timetag: OscTime::IMMEDIATE,
        packets: &[inner_msg],
    };
    let outer_msg = OscPacketRef::Message {
        addr: "/a",
        args: &[OscValue::Int(1), OscValue::Float(2.0)],
    };
    let outer_bundle = OscPacketRef::Bundle {
        timetag: OscTime::new(100, 200),
        packets: &[outer_msg, inner_bundle],
    };
    let ref_bytes = encode_packet_to_vec(&outer_bundle);

    let rosc_bundle = rosc::OscPacket::Bundle(rosc::OscBundle {
        timetag: rosc::OscTime {
            seconds: 100,
            fractional: 200,
        },
        content: vec![
            rosc::OscPacket::Message(rosc::OscMessage {
                addr: "/a".into(),
                args: vec![rosc::OscType::Int(1), rosc::OscType::Float(2.0)],
            }),
            rosc::OscPacket::Bundle(rosc::OscBundle {
                timetag: rosc::OscTime {
                    seconds: 0,
                    fractional: 1,
                },
                content: vec![rosc::OscPacket::Message(rosc::OscMessage {
                    addr: "/b/c".into(),
                    args: vec![
                        rosc::OscType::String("hello".into()),
                        rosc::OscType::Bool(true),
                    ],
                })],
            }),
        ],
    });
    let rosc_bytes = rosc::encoder::encode(&rosc_bundle).unwrap();

    assert_eq!(sw_bytes, rosc_bytes.as_slice());
    assert_eq!(vw_buf, rosc_bytes);
    assert_eq!(ref_bytes, rosc_bytes);

    let decoded = decode_udp(sw_bytes).unwrap();
    let b = decoded.as_bundle().unwrap();
    assert_eq!(b.timetag(), OscTime::new(100, 200));
    let mut it = b.packets();
    let first = it.next().unwrap().as_message().unwrap();
    assert_eq!(first.addr(), "/a");
    assert_eq!(first.decode::<(i32, f32)>().unwrap(), (1, 2.0));
    let second = it.next().unwrap().as_bundle().unwrap();
    assert_eq!(second.timetag(), OscTime::IMMEDIATE);
    let inner = second.packets().next().unwrap().as_message().unwrap();
    assert_eq!(inner.addr(), "/b/c");
    assert_eq!(inner.decode::<(&str, bool)>().unwrap(), ("hello", true));
    assert!(it.next().is_none());
}

#[test]
fn tcp_framing_multiple_and_partial() {
    let mut buf = [0u8; 256];
    let mut w = Writer::new(&mut buf);
    w.tcp_message("/one", (1i32,)).unwrap();
    w.tcp_message("/two", (2.5f32, "hi")).unwrap();
    let total = w.len();

    buf[total..total + 4].copy_from_slice(&32u32.to_be_bytes());
    buf[total + 4..total + 10].copy_from_slice(b"/three");
    let mut stream = &buf[..total + 10];

    let (rest, p1) = decode_tcp(stream).unwrap();
    stream = rest;
    let p1 = p1.unwrap().as_message().unwrap();
    assert_eq!(p1.addr(), "/one");
    assert_eq!(p1.decode::<(i32,)>().unwrap(), (1,));

    let (rest, p2) = decode_tcp(stream).unwrap();
    stream = rest;
    let p2 = p2.unwrap().as_message().unwrap();
    assert_eq!(p2.addr(), "/two");
    assert_eq!(p2.decode::<(f32, &str)>().unwrap(), (2.5, "hi"));

    let (rem, p3) = decode_tcp(stream).unwrap();
    assert!(p3.is_none());
    assert_eq!(rem.len(), 10);

    let (rem, pkt) = decode_tcp(&[0, 1]).unwrap();
    assert!(pkt.is_none());
    assert_eq!(rem, &[0, 1]);
}

#[test]
fn malformed_packets_rejected() {
    assert_eq!(decode_udp(&[]), Err(OscError::EmptyPacket));
    assert_eq!(decode_udp(b"bad\0"), Err(OscError::InvalidHeader));
    assert_eq!(
        decode_udp(b"#bundl\0\0\0\0\0\0\0\0\0\x01"),
        Err(OscError::InvalidHeader)
    );
    assert_eq!(decode_udp(b"#bundle\0\0\0\0"), Err(OscError::UnexpectedEof));
    assert_eq!(
        decode_udp(b"/a\0\0bad\0"),
        Err(OscError::InvalidTypeTagStart)
    );
    assert_eq!(decode_udp(b"/abc"), Err(OscError::UnterminatedString));
    assert_eq!(decode_udp(b"/a\0"), Err(OscError::UnexpectedEof));
    assert_eq!(decode_udp(b"/\xff\xfe\0,\0\0\0"), Err(OscError::InvalidUtf8));
    // All argument/structure errors are now caught immediately by `decode_udp`!
    assert_eq!(
        decode_udp(b"/a\0\0,z\0\0"),
        Err(OscError::UnknownTypeTag(b'z'))
    );
    assert_eq!(
        decode_udp(b"/a\0\0,f\0\0\x00\x01"),
        Err(OscError::UnexpectedEof)
    );
    assert_eq!(
        decode_udp(b"/a\0\0,[i\0\0\0\0\x01"),
        Err(OscError::UnclosedArray)
    );
    assert_eq!(
        decode_udp(b"/a\0\0,]\0\0"),
        Err(OscError::UnmatchedArrayEnd)
    );
    assert_eq!(
        decode_udp(b"/a\0\0,c\0\0\x00\x00\xD8\x00"),
        Err(OscError::InvalidChar(0xD800))
    );
    let bad_bundle = [
        b'#', b'b', b'u', b'n', b'd', b'l', b'e', 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 100,
    ];
    assert_eq!(
        decode_udp(&bad_bundle),
        Err(OscError::InvalidBundleElementSize(100))
    );
    let mut tiny = [0u8; 4];
    assert!(matches!(
        encode_message(&mut tiny, "/hello", (1i32,)),
        Err(OscError::BufferTooSmall { .. })
    ));
}

#[test]
fn address_validation_and_pattern_matching() {
    assert!(verify_address("/oscillator/1/frequency").is_ok());
    assert!(verify_address("").is_err());
    assert!(verify_address("no_slash").is_err());
    assert!(verify_address("/trailing/").is_err());
    assert!(verify_address("/double//slash").is_err());
    assert!(verify_address("/has*wildcard").is_err());

    assert!(verify_address_pattern("/oscillator/[0-9]/{frequency,phase}").is_ok());
    assert!(verify_address_pattern("/oscillator/[!a-z]/*").is_ok());
    assert!(verify_address_pattern("/bad/[z-a]").is_err());
    assert!(verify_address_pattern("/bad/[!]").is_err());
    assert!(verify_address_pattern("/bad/{a,}").is_err());

    let m = Matcher::new("/oscillator/[0-9]/{frequency,phase}").unwrap();
    assert!(m.match_address("/oscillator/1/frequency"));
    assert!(m.match_address("/oscillator/8/phase"));
    assert!(!m.match_address("/oscillator/4/detune"));
    assert!(!m.match_address("/oscillator/a/phase"));

    assert!(match_address_pattern("/a/[!0-9]/c", "/a/x/c"));
    assert!(!match_address_pattern("/a/[!0-9]/c", "/a/5/c"));
    assert!(match_address_pattern("/a/?/c", "/a/z/c"));
    assert!(!match_address_pattern("/a/?/c", "/a///c"));
    assert!(match_address_pattern("/a/*/c", "/a/hello_world/c"));
    assert!(!match_address_pattern("/a/*/c", "/a/x/y/c"));

    assert!(match_address_pattern("/*{ab,a}c", "/xxabac"));
    assert!(match_address_pattern("/*a*b*c", "/123a456b789c"));
    assert!(match_address_pattern("/a*a*a*b", "/aaaaaaaaaaab"));
    assert!(!match_address_pattern("/a*a*a*a*a*b", "/aaaaaaaaaaaaaaaaaaaaaaaaac"));

    let cases = [
        ("/oscillator/[0-9]/{frequency,phase}", "/oscillator/3/frequency", true),
        ("/oscillator/[0-9]/{frequency,phase}", "/oscillator/3/gain", false),
        ("/track/*/volume", "/track/drums/volume", true),
        ("/track/*/volume", "/track/drums/sub/volume", false),
        ("/ch/?/mute", "/ch/4/mute", true),
        ("/ch/?/mute", "/ch/14/mute", false),
    ];
    for (pat, addr, expected) in cases {
        let fm = Matcher::new(pat).unwrap();
        let rm = rosc::address::Matcher::new(pat).unwrap();
        let rosc_addr = rosc::address::OscAddress::new(addr.to_string()).unwrap();
        assert_eq!(fm.match_address(addr), expected);
        assert_eq!(rm.match_address(&rosc_addr), expected);
    }
}

#[test]
fn decode_packet_types_smoke() {
    let bytes = encode_message_to_vec("/ping", ());
    match decode_udp(&bytes).unwrap() {
        OscPacket::Message(m) => {
            assert_eq!(m.addr(), "/ping");
            assert!(m.is_empty());
            assert_eq!(m.decode::<()>().unwrap(), ());
        }
        OscPacket::Bundle(_) => panic!("expected message"),
    }
}

#[test]
fn simd_bulk_typed_slices_and_long_strings() {
    for len in [0, 1, 3, 4, 7, 8, 15, 16, 17, 31, 32, 33, 64, 67] {
        let floats: Vec<f32> = (0..len).map(|i| (i as f32) * 0.125 - 4.0).collect();
        let bytes = encode_message_to_vec("/simd/f32", floats.as_slice());
        let rosc_pkt = rosc::OscPacket::Message(rosc::OscMessage {
            addr: "/simd/f32".into(),
            args: floats.iter().copied().map(rosc::OscType::Float).collect(),
        });
        assert_eq!(bytes, rosc::encoder::encode(&rosc_pkt).unwrap());
        let msg = decode_udp(&bytes).unwrap().as_message().unwrap();
        let mut out = vec![0.0f32; len];
        assert_eq!(msg.decode_f32_slice(&mut out).unwrap(), len);
        assert_eq!(out, floats);

        let ints: Vec<i32> = (0..len).map(|i| (i as i32) * 100_003 - 500_000).collect();
        let bytes = encode_message_to_vec("/simd/i32", ints.as_slice());
        let msg = decode_udp(&bytes).unwrap().as_message().unwrap();
        let mut out_i = vec![0i32; len];
        assert_eq!(msg.decode_i32_slice(&mut out_i).unwrap(), len);
        assert_eq!(out_i, ints);

        let doubles: Vec<f64> = (0..len).map(|i| (i as f64) * 1.23456789 - 10.0).collect();
        let bytes = encode_message_to_vec("/simd/f64", doubles.as_slice());
        let msg = decode_udp(&bytes).unwrap().as_message().unwrap();
        let mut out_d = vec![0.0f64; len];
        assert_eq!(msg.decode_f64_slice(&mut out_d).unwrap(), len);
        assert_eq!(out_d, doubles);

        let longs: Vec<i64> = (0..len)
            .map(|i| (i as i64).wrapping_mul(0x0102_0304_0506_0708))
            .collect();
        let bytes = encode_message_to_vec("/simd/i64", longs.as_slice());
        let msg = decode_udp(&bytes).unwrap().as_message().unwrap();
        let mut out_h = vec![0i64; len];
        assert_eq!(msg.decode_i64_slice(&mut out_h).unwrap(), len);
        assert_eq!(out_h, longs);
    }

    let mut mixed_vals: Vec<OscValue<'_>> = (0..40).map(|i| OscValue::Float(i as f32)).collect();
    mixed_vals[39] = OscValue::Int(1);
    let bytes = encode_packet_to_vec(&OscPacketRef::Message {
        addr: "/simd/mismatch",
        args: &mixed_vals,
    });
    let msg = decode_udp(&bytes).unwrap().as_message().unwrap();
    let mut out = [0.0f32; 40];
    assert_eq!(msg.decode_f32_slice(&mut out), Err(OscError::TypeMismatch));

    for len in 0..=100 {
        let s: String = (0..len).map(|i| (b'a' + (i % 26) as u8) as char).collect();
        let bytes = encode_message_to_vec("/long/ascii/string/address/path", (s.as_str(),));
        let pkt = decode_udp(&bytes).unwrap();
        let (decoded,): (&str,) = pkt.as_message().unwrap().decode().unwrap();
        assert_eq!(decoded, s);

        let mut utf8 = s.clone();
        utf8.push('音');
        let bytes_u = encode_message_to_vec("/long/utf8/string", (utf8.as_str(),));
        let pkt_u = decode_udp(&bytes_u).unwrap();
        let (decoded_u,): (&str,) = pkt_u.as_message().unwrap().decode().unwrap();
        assert_eq!(decoded_u, utf8);
    }
}

#[test]
fn standalone_and_bundle_child_message_equality() {
    // 1-arg float message (homogeneous_tag = b'f' standalone vs 0 inside bundle).
    let standalone_bytes = encode_message_to_vec("/eq/float", (1.25f32,));
    let mut bundle_buf = [0u8; 128];
    let mut w = Writer::new(&mut bundle_buf);
    w.bundle(OscTime::IMMEDIATE, |b| {
        b.message("/eq/float", (1.25f32,))?;
        Ok(())
    })
    .unwrap();

    let standalone_msg = decode_udp(&standalone_bytes).unwrap().as_message().unwrap();
    let bundle = decode_udp(w.as_bytes()).unwrap().as_bundle().unwrap();
    let child_msg = bundle.packets().next().unwrap().as_message().unwrap();
    assert_eq!(standalone_msg, child_msg);

    // 1-arg string message (homogeneous_tag = b's' standalone vs 0 inside bundle).
    let standalone_str = encode_message_to_vec("/eq/str", ("hello",));
    let mut bundle_buf2 = [0u8; 128];
    let mut w2 = Writer::new(&mut bundle_buf2);
    w2.bundle(OscTime::IMMEDIATE, |b| {
        b.message("/eq/str", ("hello",))?;
        Ok(())
    })
    .unwrap();

    let standalone_msg2 = decode_udp(&standalone_str).unwrap().as_message().unwrap();
    let bundle2 = decode_udp(w2.as_bytes()).unwrap().as_bundle().unwrap();
    let child_msg2 = bundle2.packets().next().unwrap().as_message().unwrap();
    assert_eq!(standalone_msg2, child_msg2);

    // 20-arg homogeneous float message (SIMD homogeneous_tag path vs bundle).
    let floats = [1.0f32; 20];
    let standalone_bulk = encode_message_to_vec("/eq/bulk", &floats);
    let mut bundle_buf3 = [0u8; 256];
    let mut w3 = Writer::new(&mut bundle_buf3);
    w3.bundle(OscTime::IMMEDIATE, |b| {
        b.message("/eq/bulk", &floats)?;
        Ok(())
    })
    .unwrap();

    let standalone_msg3 = decode_udp(&standalone_bulk).unwrap().as_message().unwrap();
    let bundle3 = decode_udp(w3.as_bytes()).unwrap().as_bundle().unwrap();
    let child_msg3 = bundle3.packets().next().unwrap().as_message().unwrap();
    assert_eq!(standalone_msg3, child_msg3);
}

#[test]
fn negated_char_class_with_hyphen_matches_correctly() {
    // `/[!-_]` means any character EXCEPT '-' and '_', NOT the positive range '!'..='_'.
    let m = Matcher::new("/[!-_]").unwrap();
    assert!(m.match_address("/a"));
    assert!(m.match_address("/0"));
    assert!(m.match_address("/!"));
    assert!(!m.match_address("/-"));
    assert!(!m.match_address("/_"));
    assert!(!m.match_address("//"));

    assert!(match_address_pattern("/[!-_]", "/a"));
    assert!(!match_address_pattern("/[!-_]", "/-"));
    assert!(!match_address_pattern("/[!-_]", "/_"));
}

#[test]
fn bundle_nesting_depth_limit_enforced() {
    fn build_nested_bundle(depth: usize) -> Vec<u8> {
        let mut inner = encode_message_to_vec("/leaf", (1i32,));
        for _ in 0..depth {
            let mut outer = Vec::with_capacity(20 + inner.len());
            outer.extend_from_slice(b"#bundle\0");
            outer.extend_from_slice(&OscTime::IMMEDIATE.to_be_bytes());
            outer.extend_from_slice(&(inner.len() as u32).to_be_bytes());
            outer.extend_from_slice(&inner);
            inner = outer;
        }
        inner
    }

    // Depth 64 is accepted.
    let ok_bundle = build_nested_bundle(64);
    assert!(decode_udp(&ok_bundle).is_ok());

    // Depth 65 and deeply nested packets are rejected cleanly without stack overflow.
    let too_deep = build_nested_bundle(65);
    assert_eq!(decode_udp(&too_deep), Err(OscError::NestingDepthExceeded));

    let adversarial = build_nested_bundle(256);
    assert_eq!(
        decode_udp(&adversarial),
        Err(OscError::NestingDepthExceeded)
    );
}

#[test]
fn writer_rolls_back_cursor_on_buffer_too_small() {
    // 1. Writer::message inside a bundle leaves pos untouched on BufferTooSmall.
    let mut buf = [0u8; 64];
    let mut w = Writer::new(&mut buf);
    let err = w.bundle(OscTime::IMMEDIATE, |b| {
        b.message("/ok", (1i32,))?;
        let pos_before = b.len();
        let res = b.message(
            "/this/message/is/far/too/long/for/the/remaining/buffer",
            (1i32, 2i32, 3i32, 4i32),
        );
        assert!(matches!(res, Err(OscError::BufferTooSmall { .. })));
        assert_eq!(b.len(), pos_before);
        res?;
        Ok(())
    });
    assert!(matches!(err, Err(OscError::BufferTooSmall { .. })));
    // 2. Writer::bundle rolls back outer cursor to 0 on closure error.
    assert_eq!(w.len(), 0);
    assert!(w.is_empty());

    // After rollback, the writer can still be reused cleanly.
    w.message("/recover", (7i32,)).unwrap();
    let msg = decode_udp(w.as_bytes()).unwrap().as_message().unwrap();
    assert_eq!(msg.addr(), "/recover");
    assert_eq!(msg.decode::<(i32,)>().unwrap(), (7,));
}

#[test]
fn osc_time_system_time_roundtrip() {
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    let t = UNIX_EPOCH + Duration::new(1_700_000_000, 500_000_000);
    let osc_time = OscTime::try_from(t).unwrap();
    let back = SystemTime::from(osc_time);
    let diff = back
        .duration_since(t)
        .or_else(|e| Ok::<Duration, ()>(e.duration()))
        .unwrap();
    assert!(diff < Duration::from_nanos(2));

    let pair: (u32, u32) = osc_time.into();
    assert_eq!(OscTime::from(pair), osc_time);
}

#[test]
fn osc_array_bulk_slice_decoders() {
    let f_vals = [OscValue::Float(1.5), OscValue::Float(-2.5), OscValue::Float(3.0)];
    let i_vals = [OscValue::Int(10), OscValue::Int(-20), OscValue::Int(30)];
    let d_vals = [OscValue::Double(1.25), OscValue::Double(-4.5)];
    let h_vals = [OscValue::Long(100_000_000_000), OscValue::Long(-999_999_999_999)];

    let bytes = encode_message_to_vec(
        "/arrays",
        (
            OscValue::Array(&f_vals),
            OscValue::Array(&i_vals),
            OscValue::Array(&d_vals),
            OscValue::Array(&h_vals),
        ),
    );
    let msg = decode_udp(&bytes).unwrap().as_message().unwrap();
    let mut args = msg.args();

    let fa = args.next().unwrap().as_array().unwrap();
    let mut fout = [0.0f32; 3];
    assert_eq!(fa.decode_f32_slice(&mut fout).unwrap(), 3);
    assert_eq!(fout, [1.5, -2.5, 3.0]);
    assert_eq!(fa.decode_i32_slice(&mut [0; 3]), Err(OscError::TypeMismatch));
    assert!(matches!(
        fa.decode_f32_slice(&mut [0.0; 2]),
        Err(OscError::BufferTooSmall {
            required: 3,
            available: 2
        })
    ));

    let ia = args.next().unwrap().as_array().unwrap();
    let mut iout = [0i32; 3];
    assert_eq!(ia.decode_i32_slice(&mut iout).unwrap(), 3);
    assert_eq!(iout, [10, -20, 30]);

    let da = args.next().unwrap().as_array().unwrap();
    let mut dout = [0.0f64; 2];
    assert_eq!(da.decode_f64_slice(&mut dout).unwrap(), 2);
    assert_eq!(dout, [1.25, -4.5]);

    let ha = args.next().unwrap().as_array().unwrap();
    let mut hout = [0i64; 2];
    assert_eq!(ha.decode_i64_slice(&mut hout).unwrap(), 2);
    assert_eq!(hout, [100_000_000_000, -999_999_999_999]);
}

#[test]
fn size_helpers_fixed_arrays_and_max_tuple() {
    // 12-element tuple (maximum supported arity).
    type Tuple12<'a> = (
        i32,
        f32,
        &'a str,
        &'a [u8],
        i64,
        OscTime,
        f64,
        Symbol<'a>,
        char,
        OscColor,
        OscMidi,
        bool,
    );
    let tuple12: Tuple12<'_> = (
        1i32,
        2.0f32,
        "three",
        &[4u8, 5][..],
        6i64,
        OscTime::new(7, 8),
        9.5f64,
        Symbol("sym"),
        'X',
        OscColor::new(1, 2, 3, 4),
        OscMidi::new(0, 0x90, 60, 100),
        true,
    );
    let expected = encoded_message_size("/tuple12", &tuple12);
    let bytes = encode_message_to_vec("/tuple12", tuple12);
    assert_eq!(bytes.len(), expected);

    let msg = decode_udp(&bytes).unwrap().as_message().unwrap();
    let decoded: Tuple12<'_> = msg.decode().unwrap();
    assert_eq!(decoded, tuple12);

    // Fixed-size numeric array references &[T; N] and packet_encoded_size.
    let fixed_f = [1.0f32, 2.0, 3.0, 4.0];
    let bytes_f = encode_message_to_vec("/fixed/f", &fixed_f);
    assert_eq!(bytes_f.len(), encoded_message_size("/fixed/f", &&fixed_f));
    let mut out_f = [0.0f32; 4];
    assert_eq!(
        decode_udp(&bytes_f)
            .unwrap()
            .as_message()
            .unwrap()
            .decode_f32_slice(&mut out_f)
            .unwrap(),
        4
    );
    assert_eq!(out_f, fixed_f);

    let child = OscPacketRef::Message {
        addr: "/size",
        args: &[OscValue::Int(1), OscValue::String("hello"), OscValue::Blob(&[1, 2, 3])],
    };
    let bundle = OscPacketRef::Bundle {
        timetag: OscTime::IMMEDIATE,
        packets: &[child],
    };
    let encoded_bundle = encode_packet_to_vec(&bundle);
    assert_eq!(encoded_bundle.len(), packet_encoded_size(&bundle));
}
