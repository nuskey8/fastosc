use crate::{OscArg, OscColor, OscMidi, OscPacket, OscPacketRef, OscTime, OscValue};
use bumpalo::Bump;
use js_sys::{Array, Error, Uint8Array};
use wasm_bindgen::{JsCast, prelude::*};

const MAX_ARRAY_DEPTH: usize = 64;

type Result<T> = std::result::Result<T, JsValue>;

fn error(message: impl ToString) -> JsValue {
    Error::new(&message.to_string()).into()
}

fn array(value: JsValue, length: Option<u32>) -> Result<Array> {
    let array = value
        .dyn_into::<Array>()
        .map_err(|_| error("Expected an array"))?;
    if length.is_some_and(|length| array.length() != length) {
        return Err(error("Invalid OSC tuple length"));
    }
    Ok(array)
}

fn string(value: JsValue) -> Result<String> {
    value
        .as_string()
        .filter(|s| !s.contains('\0'))
        .ok_or_else(|| error("Expected an OSC string without NUL"))
}

fn number(value: JsValue) -> Result<f64> {
    value.as_f64().ok_or_else(|| error("Expected a number"))
}

fn integer(value: JsValue, min: f64, max: f64) -> Result<f64> {
    let value = number(value)?;
    if value.fract() == 0.0 && (min..=max).contains(&value) {
        return Ok(value);
    }
    Err(error("OSC integer out of range"))
}

fn time(value: JsValue) -> Result<OscTime> {
    let tuple = array(value, Some(2))?;
    Ok(OscTime::new(
        integer(tuple.get(0), 0.0, u32::MAX as f64)? as u32,
        integer(tuple.get(1), 0.0, u32::MAX as f64)? as u32,
    ))
}

fn parse_arg<'a>(arena: &'a Bump, value: JsValue, depth: usize) -> Result<OscValue<'a>> {
    let tuple = array(value, None)?;
    let tag = string(tuple.get(0))?;
    let unit = matches!(tag.as_str(), "T" | "F" | "N" | "I");
    if tuple.length() != if unit { 1 } else { 2 } {
        return Err(error("Invalid OSC argument tuple length"));
    }
    let value = tuple.get(1);
    Ok(match tag.as_str() {
        "i" => OscValue::Int(integer(value, i32::MIN as f64, i32::MAX as f64)? as i32),
        "f" => OscValue::Float(number(value)? as f32),
        "d" => OscValue::Double(number(value)?),
        "s" => OscValue::String(arena.alloc_str(&string(value)?)),
        "S" => OscValue::Symbol(arena.alloc_str(&string(value)?)),
        "b" => {
            let bytes = value
                .dyn_into::<Uint8Array>()
                .map_err(|_| error("Expected a Uint8Array"))?;
            OscValue::Blob(arena.alloc_slice_copy(&bytes.to_vec()))
        }
        "h" => OscValue::Long(
            i64::try_from(value).map_err(|_| error("Expected a signed 64-bit bigint"))?,
        ),
        "t" => OscValue::Time(time(value)?),
        "c" => {
            let value = value
                .as_string()
                .ok_or_else(|| error("Expected a character string"))?;
            let mut chars = value.chars();
            let ch = chars
                .next()
                .filter(|_| chars.next().is_none())
                .ok_or_else(|| error("Expected one Unicode scalar"))?;
            OscValue::Char(ch)
        }
        "r" | "m" => {
            let tuple = array(value, Some(4))?;
            let mut bytes = [0; 4];
            for (index, byte) in bytes.iter_mut().enumerate() {
                *byte = integer(tuple.get(index as u32), 0.0, 255.0)? as u8;
            }
            if tag == "r" {
                OscValue::Color(OscColor::from_bytes(bytes))
            } else {
                OscValue::Midi(OscMidi::from_bytes(bytes))
            }
        }
        "T" | "F" => OscValue::Bool(tag == "T"),
        "N" => OscValue::Nil,
        "I" => OscValue::Inf,
        "[" if depth >= MAX_ARRAY_DEPTH => {
            return Err(error("OSC array nesting exceeds 64 levels"));
        }
        "[" => OscValue::Array(parse_list(arena, value, |value| {
            parse_arg(arena, value, depth + 1)
        })?),
        _ => return Err(error("Unknown OSC type tag")),
    })
}

fn parse_list<T: Copy>(
    arena: &Bump,
    value: JsValue,
    parse: impl FnMut(JsValue) -> Result<T>,
) -> Result<&[T]> {
    let items = array(value, None)?
        .iter()
        .map(parse)
        .collect::<Result<Vec<_>>>()?;
    Ok(arena.alloc_slice_copy(&items))
}

fn parse_packet<'a>(arena: &'a Bump, value: JsValue, depth: usize) -> Result<OscPacketRef<'a>> {
    let tuple = array(value, Some(3))?;
    Ok(match tuple.get(0).as_string().as_deref() {
        Some("message") => {
            let addr = string(tuple.get(1))?;
            crate::verify_address_pattern(&addr).map_err(error)?;
            OscPacketRef::Message {
                addr: arena.alloc_str(&addr),
                args: parse_list(arena, tuple.get(2), |value| parse_arg(arena, value, 0))?,
            }
        }
        Some("bundle") if depth < 64 => OscPacketRef::Bundle {
            timetag: time(tuple.get(1))?,
            packets: parse_list(arena, tuple.get(2), |value| {
                parse_packet(arena, value, depth + 1)
            })?,
        },
        Some("bundle") => return Err(error("OSC bundle nesting exceeds 64 levels")),
        _ => return Err(error("Unknown OSC packet kind")),
    })
}

fn tuple<const N: usize>(items: [JsValue; N]) -> Array {
    items.into_iter().collect()
}

fn output_time(time: OscTime) -> JsValue {
    tuple([time.seconds.into(), time.fractional.into()]).into()
}

fn output_arg(arg: OscArg<'_>) -> JsValue {
    let (tag, value) = match arg {
        OscArg::Int(v) => ("i", v.into()),
        OscArg::Float(v) => ("f", v.into()),
        OscArg::Double(v) => ("d", v.into()),
        OscArg::Long(v) => ("h", v.into()),
        OscArg::String(v) => ("s", v.into()),
        OscArg::Symbol(v) => ("S", v.into()),
        OscArg::Char(v) => ("c", v.to_string().into()),
        OscArg::Blob(v) => ("b", Uint8Array::from(v).into()),
        OscArg::Time(v) => ("t", output_time(v)),
        OscArg::Color(v) => ("r", tuple(v.to_bytes().map(JsValue::from)).into()),
        OscArg::Midi(v) => ("m", tuple(v.to_bytes().map(JsValue::from)).into()),
        OscArg::Bool(v) => return tuple([if v { "T" } else { "F" }.into()]).into(),
        OscArg::Nil => return tuple(["N".into()]).into(),
        OscArg::Inf => return tuple(["I".into()]).into(),
        OscArg::Array(v) => ("[", v.iter().map(output_arg).collect::<Array>().into()),
    };
    tuple([tag.into(), value]).into()
}

fn output_packet(packet: OscPacket<'_>) -> Result<JsValue> {
    Ok(match packet {
        OscPacket::Message(msg) => {
            let mut depth = 0;
            for tag in msg.type_tags() {
                match tag {
                    b'[' => {
                        depth += 1;
                        if depth > MAX_ARRAY_DEPTH {
                            return Err(error("OSC array nesting exceeds 64 levels"));
                        }
                    }
                    b']' => depth -= 1,
                    _ => {}
                }
            }
            tuple([
                "message".into(),
                msg.addr().into(),
                msg.args().map(output_arg).collect::<Array>().into(),
            ])
        }
        OscPacket::Bundle(bundle) => {
            let packets = Array::new();
            for packet in bundle.packets() {
                packets.push(&output_packet(packet)?);
            }
            tuple([
                "bundle".into(),
                output_time(bundle.timetag()),
                packets.into(),
            ])
        }
    }
    .into())
}

#[wasm_bindgen(js_name = encodePacket)]
pub fn encode_packet(packet: JsValue) -> Result<Vec<u8>> {
    let arena = Bump::new();
    let packet = parse_packet(&arena, packet, 0)?;
    Ok(crate::encode_packet_to_vec(&packet))
}

#[wasm_bindgen(js_name = decodeUdp)]
pub fn decode_udp(bytes: &[u8]) -> Result<JsValue> {
    output_packet(crate::decode_udp(bytes).map_err(error)?)
}

#[wasm_bindgen(js_name = decodeTcp)]
pub fn decode_tcp(bytes: &[u8]) -> Result<Array> {
    let (remainder, packet) = crate::decode_tcp(bytes).map_err(error)?;
    Ok(tuple([
        packet
            .map(output_packet)
            .transpose()?
            .unwrap_or(JsValue::NULL),
        ((bytes.len() - remainder.len()) as u32).into(),
    ]))
}

#[wasm_bindgen(js_name = verifyAddress)]
pub fn verify_address(address: &str) -> bool {
    crate::verify_address(address).is_ok()
}

#[wasm_bindgen(js_name = verifyAddressPattern)]
pub fn verify_address_pattern(pattern: &str) -> bool {
    crate::verify_address_pattern(pattern).is_ok()
}

#[wasm_bindgen(js_name = matchAddressPattern)]
pub fn match_address_pattern(pattern: &str, address: &str) -> bool {
    crate::match_address_pattern(pattern, address)
}
