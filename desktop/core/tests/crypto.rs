//! Envelope format and failure modes. These exercise real Windows DPAPI.

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;

use biscotti_core::crypto;
use biscotti_core::{Error, ENVELOPE_PREFIX, LEGACY_PREFIX};

#[test]
fn text_round_trips_through_a_versioned_envelope() {
    let envelope = crypto::protect_text("Quarterly planning notes").unwrap();
    assert!(envelope.starts_with(ENVELOPE_PREFIX));
    assert!(envelope.is_ascii());
    assert_eq!(
        crypto::unprotect_text(envelope.as_bytes()).unwrap(),
        "Quarterly planning notes"
    );
}

#[test]
fn binary_round_trips_including_nul_bytes() {
    let mut payload = Vec::new();
    for value in 0u8..=255 {
        payload.push(value);
    }
    payload.extend_from_slice(b"\0\0tail");

    let envelope = crypto::protect(&payload).unwrap();
    assert_eq!(crypto::unprotect(&envelope).unwrap(), payload);
}

#[test]
fn each_protect_call_uses_fresh_randomness() {
    let first = crypto::protect(b"same input").unwrap();
    let second = crypto::protect(b"same input").unwrap();
    assert_ne!(first, second);
}

#[test]
fn a_tampered_ciphertext_is_rejected() {
    let envelope = crypto::protect(b"private meeting text").unwrap();
    let encoded = std::str::from_utf8(&envelope)
        .unwrap()
        .strip_prefix(ENVELOPE_PREFIX)
        .unwrap();
    let mut blob = BASE64.decode(encoded).unwrap();
    let middle = blob.len() / 2;
    blob[middle] ^= 0x40;
    let tampered = format!("{ENVELOPE_PREFIX}{}", BASE64.encode(&blob));

    match crypto::unprotect(tampered.as_bytes()) {
        Err(Error::Decrypt) => {}
        other => panic!("tampering must fail with Error::Decrypt, got {other:?}"),
    }
}

#[test]
fn envelopes_from_the_dotnet_app_are_read() {
    let envelope = crypto::protect(b"written before the port").unwrap();
    let encoded = std::str::from_utf8(&envelope)
        .unwrap()
        .strip_prefix(ENVELOPE_PREFIX)
        .unwrap();
    let blob = BASE64.decode(encoded).unwrap();

    let mut legacy = LEGACY_PREFIX.to_vec();
    legacy.extend_from_slice(&blob);
    assert_eq!(
        crypto::unprotect(&legacy).unwrap(),
        b"written before the port"
    );
}

#[test]
fn corrupt_and_unknown_envelopes_fail_clearly() {
    assert!(matches!(
        crypto::unprotect(b"v1:not base64 !!"),
        Err(Error::BadEnvelope)
    ));
    assert!(matches!(
        crypto::unprotect(b"plain text"),
        Err(Error::BadEnvelope)
    ));
    assert!(matches!(crypto::unprotect(b""), Err(Error::BadEnvelope)));
    assert!(matches!(
        crypto::unprotect(b"BISCOTTI-DPAPI:2\nrest"),
        Err(Error::UnsupportedEnvelope(version)) if version == "BISCOTTI-DPAPI:2"
    ));
    assert!(matches!(
        crypto::unprotect(b"v2:AAAA"),
        Err(Error::UnsupportedEnvelope(version)) if version == "v2"
    ));
}

#[test]
fn unprotect_text_rejects_non_utf8_payloads() {
    let envelope = crypto::protect(&[0xff, 0xfe, 0xfd]).unwrap();
    assert!(matches!(
        crypto::unprotect_text(&envelope),
        Err(Error::NotText)
    ));
}

#[test]
fn the_wrong_user_message_names_the_cause() {
    let error = crypto::unprotect(b"v1:AAAA").unwrap_err();
    let message = error.to_string();
    assert!(message.contains("different Windows user"), "{message}");
    assert!(message.contains("modified"), "{message}");
}
