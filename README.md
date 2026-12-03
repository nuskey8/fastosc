# fastosc

Ultra-fast, zero-copy, zero-allocation Open Sound Control (OSC 1.0/1.1) library for Rust

[![Crates.io version](https://img.shields.io/crates/v/fastosc.svg?style=flat-square)](https://crates.io/crates/fastosc)
[![docs.rs docs](https://img.shields.io/badge/docs-latest-blue.svg?style=flat-square)](https://docs.rs/fastosc)

![benchmarks](assets/bench.svg)

English | [日本語](README.ja.md)

## Overview

`fastosc` is a high-speed Open Sound Control (OSC 1.0/1.1) implementation for Rust. It has zero dependencies, supports `no_std`, and runs approximately 2.0x to 30.0x faster than competing crates such as [rosc](https://github.com/klingtnet/rosc). Additionally, enabling the `simd` feature flag switches to a faster implementation using `std::simd`.

## Installation

```sh
cargo add fastosc
```

## Quick Start

```rust
use fastosc::{OscPacket, decode_udp, encode_message};

fn main() -> fastosc::Result<()> {
    let mut buf = [0u8; 256];

    let n = encode_message(&mut buf, "/synth/note", (60i32, 0.85f32, true, "lead"))?;

    if let OscPacket::Message(msg) = decode_udp(&buf[..n])? {
        assert_eq!(msg.addr(), "/synth/note");

        let (note, velocity, gate, patch): (i32, f32, bool, &str) = msg.decode()?;
        assert_eq!((note, velocity, gate, patch), (60, 0.85, true, "lead"));
    }

    Ok(())
}
```

## Type Support

Supports all OSC 1.0 / 1.1 type tags.

| Type Tag | Description | Tuple API (`EncodeArgs` / `DecodeArgs`) | Decoding (`OscArg`) | Dynamic Encoding (`OscValue`) | Notes |
| --- | --- | --- | --- | --- | --- |
| `i` | 32-bit signed integer | `i32` | `OscArg::Int(i32)` | `OscValue::Int(i32)` | OSC 1.0 |
| `f` | 32-bit floating-point number | `f32` | `OscArg::Float(f32)` | `OscValue::Float(f32)` | OSC 1.0 |
| `s` | String (UTF-8) | `&str` (`String`*) | `OscArg::String(&str)` | `OscValue::String(&str)` | `&str` also accepts `S` when decoding |
| `b` | Binary blob | `&[u8]` | `OscArg::Blob(&[u8])` | `OscValue::Blob(&[u8])` | OSC 1.0 |
| `h` | 64-bit signed integer | `i64` | `OscArg::Long(i64)` | `OscValue::Long(i64)` | OSC 1.0 extension |
| `t` | NTP timetag | `OscTime` | `OscArg::Time(OscTime)` | `OscValue::Time(OscTime)` | Convertible with `SystemTime` when `std` is enabled |
| `d` | 64-bit floating-point number | `f64` | `OscArg::Double(f64)` | `OscValue::Double(f64)` | OSC 1.0 extension |
| `S` | Symbol | `Symbol<'a>` | `OscArg::Symbol(&str)` | `OscValue::Symbol(&str)` | OSC 1.0 extension |
| `c` | Character | `char` | `OscArg::Char(char)` | `OscValue::Char(char)` | 32-bit Unicode scalar value |
| `r` | 32-bit RGBA color | `OscColor` | `OscArg::Color(OscColor)` | `OscValue::Color(OscColor)` | OSC 1.1 |
| `m` | 4-byte MIDI message | `OscMidi` | `OscArg::Midi(OscMidi)` | `OscValue::Midi(OscMidi)` | OSC 1.1 |
| `T` / `F` | Boolean (`true` / `false`) | `bool` | `OscArg::Bool(bool)` | `OscValue::Bool(bool)` | 0-byte payload (OSC 1.1) |
| `N` | Nil | `Nil` | `OscArg::Nil` | `OscValue::Nil` | 0-byte payload (OSC 1.1) |
| `I` | Impulse / Infinitum | `Inf` | `OscArg::Inf` | `OscValue::Inf` | 0-byte payload (OSC 1.1) |
| `[` ... `]` | Array (nestable) | — | `OscArg::Array(OscArray<'a>)` | `OscValue::Array(&[OscValue])` | OSC 1.1 |

## `simd` Feature Flag

Enabling the `simd` feature flag switches to a faster implementation using `std::simd`. This requires the nightly toolchain.

## Benchmarks

> Benchmarks were run on a MacBook Pro M2 with Criterion 0.5.

The following crates were compared:

* [rosc](https://github.com/klingtnet/rosc) 0.11
* [osc-codec10](https://github.com/Nagitch/rust-osc-types) 0.1
* [oscr](https://codeberg.org/oscr-rs/oscr) 0.1
* [tinyosc](https://github.com/wrl/tinyosc) 0.0.3

### Decoding

| Benchmark | `fastosc` | `fastosc` (`simd`) | `rosc` | `osc-codec10` | `oscr` | `tinyosc` | vs `rosc` |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `small_message_1f` | **4.5 ns** | 5.7 ns | 135.8 ns | 39.7 ns | 39.6 ns | 40.1 ns | **30.0x** |
| `lemur_bundle_4f` | 38.2 ns | **17.1 ns** | 219.8 ns | 75.0 ns | — | — | **12.8x** |
| `large_mixed_300args` | 1.05 µs | **995.5 ns** | 5.82 µs | 2.60 µs | 3.86 µs | 3.32 µs | **5.8x** |
| `long_string_1kb` | 75.5 ns | **31.9 ns** | 565.5 ns | 430.9 ns | 366.5 ns | 387.8 ns | **17.7x** |
| `bulk_1024_floats` (`decode_f32_slice`) | 144.9 ns | **112.0 ns** | 4.47 µs | 3.27 µs | 4.81 µs | — | **39.9x** |
| `bundle_64_msgs` | 1.37 µs | **671.0 ns** | 10.35 µs | — | — | — | **15.4x** |

### Encoding

| Benchmark | `fastosc` | `fastosc` (`simd`) | `rosc` (`reused_vec`) | `osc-codec10` | `oscr` | `tinyosc` | vs `rosc` |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `small_message_1f` (tuple → slice) | **5.8 ns** | 5.8 ns | 15.1 ns* | 106.1 ns | 14.8 ns | 110.8 ns | **2.6x** |
| `1000_ints` (`&[i32]` → slice) | **85.7 ns** | 87.3 ns | 4.04 µs | 2.23 µs | 1.17 µs | 6.28 µs | **47.1x** |
| `1000_strings` (`OscPacketRef` → slice) | **2.17 µs** | 2.75 µs | 7.78 µs | 5.62 µs | 6.27 µs | — | **3.6x** |
| `bundle_64_msgs` (`Writer` → slice) | **99.0 ns** | 108.3 ns | 1.93 µs | — | 1.40 µs | — | **19.5x** |

### Address Pattern Matching

| Benchmark | `fastosc` | `fastosc` (`simd`) | `rosc` | vs `rosc` |
| --- | --- | --- | --- | --- |
| `matcher_new` | 38.1 ns | **33.7 ns** | 1.07 µs | **31.6x** |
| `match_hit` | **24.9 ns** | 25.1 ns | 30.1 ns | **1.2x** |
| `match_miss` | 22.4 ns | **22.1 ns** | 27.9 ns | **1.3x** |

## License

`fastosc` is dual-licensed under the [MIT License](https://www.google.com/search?q=LICENSE-MIT) and the [Apache 2.0 License](https://www.google.com/search?q=LICENSE-APACHE); you may use it under either license at your option.