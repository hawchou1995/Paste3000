//! A length-prefixed byte protocol keeps Java modified UTF-8 out of the snapshot format.
mod delta;
use jni::{
    objects::{JByteArray, JClass},
    sys::{jboolean, jbyteArray},
    JNIEnv,
};
use paste3000_core::snapshot;
use zeroize::Zeroizing;

fn transform(seal: bool, bytes: &[u8], key: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let password = std::str::from_utf8(key).ok()?;
    if seal {
        let mut src = bytes;
        let mut items = Zeroizing::new(Vec::new());
        while !src.is_empty() {
            if items.len() >= snapshot::MAX_ITEMS {
                return None;
            }
            let n = u16::from_be_bytes(src.get(..2)?.try_into().ok()?) as usize;
            items.push(std::str::from_utf8(src.get(2..2 + n)?).ok()?.to_owned());
            src = &src[2 + n..];
        }
        Some(Zeroizing::new(
            snapshot::seal(std::mem::take(&mut *items), password).ok()?,
        ))
    } else {
        let items = Zeroizing::new(snapshot::open(bytes, password).ok()?);
        let mut out = Zeroizing::new(Vec::new());
        for item in items.iter() {
            out.extend_from_slice(&(item.len() as u16).to_be_bytes());
            out.extend_from_slice(item.as_bytes());
        }
        Some(out)
    }
}

#[no_mangle]
pub extern "system" fn Java_app_paste3000_companion_Snapshot_transform(
    env: JNIEnv,
    _class: JClass,
    seal: jboolean,
    input: JByteArray,
    key: JByteArray,
) -> jbyteArray {
    let run = || -> Option<jbyteArray> {
        if env.get_array_length(&input).ok()? as usize > snapshot::MAX_ENVELOPE_BYTES
            || env.get_array_length(&key).ok()? > 128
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
