# fastosc

Ultra-fast, zero-copy, zero-allocation Open Sound Control (OSC 1.0/1.1) library for Rust / WebAssembly

[![Crates.io version](https://img.shields.io/crates/v/fastosc.svg?style=flat-square)](https://crates.io/crates/fastosc)
[![docs.rs docs](https://img.shields.io/badge/docs-latest-blue.svg?style=flat-square)](https://docs.rs/fastosc)

![benchmarks](assets/bench.svg)

[English](README.md) | 日本語

## 概要

fastoscはRust向けの高速なOpen Sound Control (OSC 1.0/1.1)実装です。依存ゼロかつno_stdに対応し、[rosc](https://github.com/klingtnet/rosc)などの競合crateと比較してx2.0-30.0倍ほどの圧倒的な速度で動作します。また、`simd` feature-flagを有効化することにより、`std::simd`を用いたより高速な実装に切り替えることが可能です。

## インストール

```sh
cargo add fastosc
```

## クイックスタート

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

## TypeScript API (WebAssembly)

![NPM Version](https://img.shields.io/npm/v/fastosc)

fastoscはWebAssemblyを利用するTypeScript APIも提供しています。

```sh
npm install fastosc
```

```ts
import { decodeUdp, encodePacket } from "fastosc";

const bytes = encodePacket(["message", "/synth/gain", [["f", 0.5]]]);
const packet = decodeUdp(bytes);
```

## 型の対応

OSC 1.0 / 1.1 の全タイプタグに対応しています。

| タイプタグ  | 説明                      | タプル API (`EncodeArgs` / `DecodeArgs`) | デコード (`OscArg`)           | 動的エンコード (`OscValue`)    | 備考                                     |
| ----------- | ------------------------- | ---------------------------------------- | ----------------------------- | ------------------------------ | ---------------------------------------- |
| `i`         | 32-bit 符号付き整数       | `i32`                                    | `OscArg::Int(i32)`            | `OscValue::Int(i32)`           | OSC 1.0                                  |
| `f`         | 32-bit 浮動小数点数       | `f32`                                    | `OscArg::Float(f32)`          | `OscValue::Float(f32)`         | OSC 1.0                                  |
| `s`         | 文字列 (UTF-8)            | `&str` (`String`*)                       | `OscArg::String(&str)`        | `OscValue::String(&str)`       | デコード時 `&str` は `S` も受理          |
| `b`         | バイナリブロブ            | `&[u8]`                                  | `OscArg::Blob(&[u8])`         | `OscValue::Blob(&[u8])`        | OSC 1.0                                  |
| `h`         | 64-bit 符号付き整数       | `i64`                                    | `OscArg::Long(i64)`           | `OscValue::Long(i64)`          | OSC 1.0 拡張                             |
| `t`         | NTP タイムタグ            | `OscTime`                                | `OscArg::Time(OscTime)`       | `OscValue::Time(OscTime)`      | `std` 有効時は `SystemTime` と相互変換可 |
| `d`         | 64-bit 浮動小数点数       | `f64`                                    | `OscArg::Double(f64)`         | `OscValue::Double(f64)`        | OSC 1.0 拡張                             |
| `S`         | シンボル                  | `Symbol<'a>`                             | `OscArg::Symbol(&str)`        | `OscValue::Symbol(&str)`       | OSC 1.0 拡張                             |
| `c`         | 文字                      | `char`                                   | `OscArg::Char(char)`          | `OscValue::Char(char)`         | 32-bit Unicode スカラー値                |
| `r`         | 32-bit RGBA カラー        | `OscColor`                               | `OscArg::Color(OscColor)`     | `OscValue::Color(OscColor)`    | OSC 1.1                                  |
| `m`         | 4 バイト MIDI メッセージ  | `OscMidi`                                | `OscArg::Midi(OscMidi)`       | `OscValue::Midi(OscMidi)`      | OSC 1.1                                  |
| `T` / `F`   | 真偽値 (`true` / `false`) | `bool`                                   | `OscArg::Bool(bool)`          | `OscValue::Bool(bool)`         | ペイロード 0 バイト (OSC 1.1)            |
| `N`         | Nil                       | `Nil`                                    | `OscArg::Nil`                 | `OscValue::Nil`                | ペイロード 0 バイト (OSC 1.1)            |
| `I`         | Impulse / Infinitum       | `Inf`                                    | `OscArg::Inf`                 | `OscValue::Inf`                | ペイロード 0 バイト (OSC 1.1)            |
| `[` ... `]` | 配列（ネスト可）          | —                                        | `OscArg::Array(OscArray<'a>)` | `OscValue::Array(&[OscValue])` | OSC 1.1                                  |

## `simd` feature-flag

`simd` feature-flagを有効化することにより、`std::simd`を用いたより高速な実装に切り替えることが可能です。これにはnightlyツールチェーンが必要です。

## ベンチマーク

> ベンチマークはMacBook Pro M2、Criterion 0.5で実行されました。

![Benchmarks](assets/bench.svg)

比較対象のcrateは以下の通りです。

- [rosc](https://github.com/klingtnet/rosc) 0.11
- [osc-codec10](https://github.com/Nagitch/rust-osc-types) 0.1
- [oscr](https://codeberg.org/oscr-rs/oscr) 0.1
- [tinyosc](https://github.com/wrl/tinyosc) 0.0.3

### Decoding

| Benchmark                               |    `fastosc` | `fastosc` (`simd`) |   `rosc` | `osc-codec10` |   `oscr` | `tinyosc` | vs `rosc` |
| --------------------------------------- | -----------: | -----------------: | -------: | ------------: | -------: | --------: | --------: |
| `small_message_1f`                      |       4.5 ns |         **4.2 ns** | 135.8 ns |       39.7 ns |  39.6 ns |   40.1 ns | **32.7x** |
| `lemur_bundle_4f`                       |      14.3 ns |        **13.2 ns** | 219.8 ns |       75.0 ns |        — |         — | **16.6x** |
| `large_mixed_300args`                   | **972.7 ns** |            1.01 µs |  5.82 µs |       2.60 µs |  3.86 µs |   3.32 µs |  **6.0x** |
| `long_string_1kb`                       |      73.2 ns |        **20.5 ns** | 565.5 ns |      430.9 ns | 366.5 ns |  387.8 ns | **27.6x** |
| `bulk_1024_floats` (`decode_f32_slice`) |     143.9 ns |        **99.8 ns** |  4.47 µs |       3.27 µs |  4.81 µs |         — | **44.8x** |
| `bundle_64_msgs`                        |      1.37 µs |       **636.7 ns** | 10.35 µs |             — |        — |         — | **16.3x** |

### Encoding

| Benchmark                               |   `fastosc` | `fastosc` (`simd`) | `rosc` (`reused_vec`) | `osc-codec10` |  `oscr` | `tinyosc` | vs `rosc` |
| --------------------------------------- | ----------: | -----------------: | --------------------: | ------------: | ------: | --------: | --------: |
| `small_message_1f` (tuple → slice)      |      5.8 ns |         **1.8 ns** |               15.1 ns |      106.1 ns | 14.8 ns |  110.8 ns |  **8.4x** |
| `1000_ints` (`&[i32]` → slice)          | **83.3 ns** |            86.1 ns |               4.04 µs |       2.23 µs | 1.17 µs |   6.28 µs | **48.5x** |
| `1000_strings` (`OscPacketRef` → slice) |     2.13 µs |        **2.00 µs** |               7.78 µs |       5.62 µs | 6.27 µs |         — |  **3.9x** |
| `bundle_64_msgs` (`Writer` → slice)     | **95.7 ns** |            95.9 ns |               1.93 µs |             — | 1.40 µs |         — | **20.1x** |

### Address Pattern Matching

| Benchmark     | `fastosc` | `fastosc` (`simd`) |  `rosc` | vs `rosc` |
| ------------- | --------: | -----------------: | ------: | --------: |
| `matcher_new` |   36.8 ns |        **30.5 ns** | 1.07 µs | **35.0x** |
| `match_hit`   |   24.5 ns |        **24.4 ns** | 30.1 ns |  **1.2x** |
| `match_miss`  |   22.4 ns |        **22.4 ns** | 27.9 ns |  **1.2x** |

## ライセンス

fastoscは[MIT License](LICENSE-MIT)及び[Apache 2.0 License](LICENSE-APACHE)でデュアルライセンスされており、いずれかの好きなライセンスで利用できます。
