import { expect, test } from "vite-plus/test";
import type { OscArgument, OscPacket } from "fastosc";
import {
  IMMEDIATE,
  decodeTcp,
  decodeUdp,
  encodePacket,
  encodeTcp,
  matchAddressPattern,
  verifyAddress,
  verifyAddressPattern,
} from "fastosc";

test("round trips all tags and nested bundles", () => {
  const packet: OscPacket = [
    "bundle",
    IMMEDIATE,
    [
      [
        "message",
        "/test",
        [
          ["i", -2147483648],
          ["f", 0.25],
          ["d", NaN],
          ["s", "日本語"],
          ["S", "symbol"],
          ["c", "🎵"],
          ["b", Uint8Array.of(1, 2, 3)],
          ["h", -9223372036854775808n],
          ["t", [4294967295, 1]],
          ["r", [1, 2, 3, 255]],
          ["m", [0, 144, 60, 127]],
          ["T"],
          ["F"],
          ["N"],
          ["I"],
          ["[", [["[", [["i", 1]]]]],
        ],
      ],
      ["bundle", [123, 456], []],
    ],
  ];
  expect(decodeUdp(encodePacket(packet))).toEqual(packet);
  expect(encodePacket(["message", "/a", [["i", 42]]])).toEqual(
    Uint8Array.of(47, 97, 0, 0, 44, 105, 0, 0, 0, 0, 0, 42),
  );
  const frame = encodeTcp(packet);
  const partial = frame.subarray(0, -1);
  expect(decodeTcp(partial)).toEqual({ packet: null, remainder: partial });
  const stream = Uint8Array.from([...frame, ...frame]);
  expect(decodeTcp(stream)).toEqual({ packet, remainder: frame });
});

test("validates input and address patterns", () => {
  expect(verifyAddress("/ch/1/gain")).toEqual(true);
  expect(verifyAddress("/ch/*/gain")).toEqual(false);
  expect(verifyAddressPattern("/ch/[1-9]/gain")).toEqual(true);
  expect(matchAddressPattern("/ch/[1-9]/gain", "/ch/1/gain")).toEqual(true);
  expect(() => decodeUdp(Uint8Array.of(1))).toThrow();
  expect(() => encodePacket(["message", "invalid", []])).toThrow();
  expect(() => encodePacket(["message", "/a", [["i", 2 ** 31]]])).toThrow();
  expect(() => encodePacket(["message", "/a", [["h", 2n ** 63n]]])).toThrow();
  expect(() => encodePacket(["message", "/a", [["s", "a\0b"]]])).toThrow();
  let arg: OscArgument = ["T"];
  for (let i = 0; i < 65; i++) arg = ["[", [arg]];
  expect(() => encodePacket(["message", "/a", [arg]])).toThrow(/array nesting/);
});
