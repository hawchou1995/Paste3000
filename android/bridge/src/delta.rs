//! Length-prefixed standard UTF-8 JNI framing for authenticated delta streams.
//! Frame: lowercase UUIDv4 device (36) + big-endian seq (8) + length-prefixed items or wire.
use jni::{
    objects::{JByteArray, JClass, JString},
    sys::{jboolean, jbyteArray, jlong, jstring},
    JNIEnv,
};
use paste3000_core::{
    sync_cipher::{delta_name, open_delta, seal_delta},
    sync_journal::Delta,
};
use zeroize::{Zeroize, Zeroizing};

const HEADER: usize = 36 + 8;
const MAX_ITEMS: usize = 8;
const MAX_ITEM_BYTES: usize = 512;
const MAX_FRAME: usize = MAX_ITEMS * (2 + MAX_ITEM_BYTES);
const MAX_WIRE: usize = 65536;
const MAX_INPUT: usize = HEADER + MAX_WIRE;
const MAX_KEY: usize = 128;

fn transform(seal: bool, bytes: &[u8], key: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let password = std::str::from_utf8(key).ok()?;
    if bytes.len() < HEADER || bytes.len() > HEADER + MAX_WIRE {
        return None;
    }
    let device = std::str::from_utf8(&bytes[..36]).ok()?;
    let seq = u64::from_be_bytes(bytes[36..HEADER].try_into().ok()?);
    let payload = &bytes[HEADER..];
    if seal {
        if payload.is_empty() || payload.len() > MAX_FRAME {
            return None;
        }
        let mut items = Vec::new();
        let mut src = payload;
        while !src.is_empty() {
            if items.len() >= MAX_ITEMS {
                return None;
            }
            let n = u16::from_be_bytes(src.get(..2)?.try_into().ok()?) as usize;
            if n == 0 || n > MAX_ITEM_BYTES {
                return None;
            }
            items.push(std::str::from_utf8(src.get(2..2 + n)?).ok()?.to_owned());
            src = &src[2 + n..];
        }
        let delta = Delta {
            device: device.to_owned(),
            seq,
            items,
        };
        Some(Zeroizing::new(seal_delta(&delta, password).ok()?))
    } else {
        let mut delta = open_delta(payload, password, device, seq).ok()?;
        let mut out = Zeroizing::new(Vec::new());
        for item in &mut delta.items {
            out.extend_from_slice(&(item.len() as u16).to_be_bytes());
            out.extend_from_slice(item.as_bytes());
            item.zeroize();
        }
        Some(out)
    }
}

#[no_mangle]
pub extern "system" fn Java_app_paste3000_companion_DeltaCodec_transform(
    env: JNIEnv,
    _class: JClass,
    seal: jboolean,
    input: JByteArray,
    key: JByteArray,
) -> jbyteArray {
    let run = || -> Option<jbyteArray> {
        if env.get_array_length(&input).ok()? as usize > MAX_INPUT
            || env.get_array_length(&key).ok()? as usize > MAX_KEY
        {
            return None;
        }
        let data = Zeroizing::new(env.convert_byte_array(input).ok()?);
        let pass = Zeroizing::new(env.convert_byte_array(key).ok()?);
        let result = transform(seal != 0, &data, &pass)?;
        Some(env.byte_array_from_slice(&result).ok()?.into_raw())
    };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(run))
        .ok()
        .flatten()
        .unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub extern "system" fn Java_app_paste3000_companion_DeltaCodec_deltaName(
    mut env: JNIEnv,
    _class: JClass,
    device: JString,
    seq: jlong,
) -> jstring {
    let run = || -> Option<jstring> {
        if seq <= 0 {
            return None;
        }
        let text = env.get_string(&device).ok()?;
        let name = delta_name(text.to_str().ok()?, seq as u64);
        Some(env.new_string(name).ok()?.into_raw())
    };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(run))
        .ok()
        .flatten()
        .unwrap_or(std::ptr::null_mut())
}
