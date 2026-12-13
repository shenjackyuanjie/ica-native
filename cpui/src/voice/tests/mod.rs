use super::sound::decode;
use super::wav;
use std::sync::Arc;

#[test]
fn wav_encode_and_rodio_decode_roundtrip_respect_bounds() {
    assert!(wav::encode(&[0.0; 100], 24_000).is_err());
    assert!(wav::encode(&[0.0; 24_000], 1000).is_err());

    let samples: Vec<f32> = (0..24_000)
        .map(|i| ((i as f32) * 0.05).sin() * 0.3)
        .collect();
    let encoded = wav::encode(&samples, 24_000).unwrap();
    assert_eq!(&encoded[0..4], b"RIFF");
    assert_eq!(&encoded[8..12], b"WAVE");

    let decoded = decode(Arc::from(encoded)).unwrap();
    assert!(rodio::Source::total_duration(&decoded).is_some());
}
