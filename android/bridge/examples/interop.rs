//! Offline reference peer. Uses the desktop Core API directly, without JNI.
use paste3000_core::{
    sync_cipher::{open_delta, seal_delta},
    sync_journal::Delta,
};

fn main() {
    let delta = Delta {
        device: "ec6d9196-8cf6-486c-ad23-70e243dcb090".into(),
        seq: 7,
        items: vec!["来自电脑的便签 🌱".into(), "Paste a line\nnext line".into()],
    };
    let key = "synthetic only passphrase";
    if let Some(hex) = std::env::args().nth(1) {
        assert!(hex.is_ascii() && hex.len() % 2 == 0 && hex.len() <= 131072);
        let bytes: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect();
        assert_eq!(open_delta(&bytes, key, &delta.device, 7).unwrap(), delta);
        println!("PASS desktop opened Android batch with exact text and order");
    } else {
        let bytes = seal_delta(&delta, key).unwrap();
        for byte in bytes {
            print!("{byte:02x}");
        }
        println!();
    }
}
