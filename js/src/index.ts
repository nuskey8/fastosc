import initWasm, * as wasm from "../generated/fastosc.js";

const wasmUrl = new URL("./fastosc_bg.wasm", import.meta.url);
if (wasmUrl.protocol === "file:") {
  const fsModule = "node:fs/promises";
  const { readFile } = await import(/* @vite-ignore */ fsModule);
  await initWasm({ module_or_path: await readFile(wasmUrl) });
} else {
  await initWasm({ module_or_path: wasmUrl });
}

export type OscTime = readonly [seconds: number, fractional: number];
export type OscBytes4 = readonly [number, number, number, number];

/** The first item is the OSC type tag. */
export type OscArgument =
  | readonly ["i" | "f" | "d", number]
  | readonly ["s" | "S" | "c", string]
  | readonly ["b", Uint8Array]
  | readonly ["h", bigint]
  | readonly ["t", OscTime]
  | readonly ["r" | "m", OscBytes4]
  | readonly ["T" | "F" | "N" | "I"]
  | readonly ["[", readonly OscArgument[]];

export type OscPacket =
  | readonly ["message", address: string, args: readonly OscArgument[]]
  | readonly ["bundle", timetag: OscTime, packets: readonly OscPacket[]];

export const IMMEDIATE = [0, 1] as const;

export function encodePacket(packet: OscPacket): Uint8Array {
  return wasm.encodePacket(packet);
}

export function decodeUdp(bytes: Uint8Array): OscPacket {
  return wasm.decodeUdp(bytes);
}

export function decodeTcp(bytes: Uint8Array): { packet: OscPacket | null; remainder: Uint8Array } {
  const [packet, consumed] = wasm.decodeTcp(bytes);
  return { packet, remainder: bytes.subarray(consumed) };
}

export function encodeTcp(packet: OscPacket): Uint8Array {
  const payload = encodePacket(packet);
  if (payload.length > 0x7fffffff) throw new RangeError("OSC TCP payload exceeds int32 length");
  const frame = new Uint8Array(4 + payload.length);
  new DataView(frame.buffer).setUint32(0, payload.length);
  frame.set(payload, 4);
  return frame;
}

export const { verifyAddress, verifyAddressPattern, matchAddressPattern } = wasm;
