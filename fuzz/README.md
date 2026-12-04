# Fuzzing

The `decode` target feeds arbitrary bytes to the Rust UDP and TCP decoders
and walks every decoded bundle, message argument, and nested array. The seed
corpus includes a UDP message, a UDP bundle, and a TCP-framed bundle.

Run from the repository root with [nightly Rust toolchain and cargo-fuzz](https://rust-fuzz.github.io/book/cargo-fuzz/setup.html).

```sh
cargo +nightly fuzz run decode -- -runs=10000
```

Omit `-- -runs=10000` for a continuous run.
