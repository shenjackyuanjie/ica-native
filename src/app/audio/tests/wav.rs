use super::*;

#[test]
fn stereo_device_rate_is_resampled_to_bridge_pcm_contract() {
    // 48 kHz 立体声设备下混后的单声道输入：输出仍是 24 kHz 单声道 16 位 PCM。
    let silent = encode(&vec![0.0; 48_000], 48_000).unwrap();
    assert_eq!(silent.len(), 44 + 24_000 * 2);
    assert_eq!(&silent[22..24], &1_u16.to_le_bytes());
    assert_eq!(&silent[24..28], &24_000_u32.to_le_bytes());
    assert_eq!(&silent[44..48], &[0, 0, 0, 0]);
    // 持续超幅值输入钳到满量程，不产生溢出回绕。
    let quiet = encode(&vec![-2.0; 48_000], 48_000).unwrap();
    let samples = quiet[44..].as_chunks::<2>().0;
    assert!(
        samples
            .iter()
            .all(|bytes| i16::from_le_bytes(*bytes) == i16::MIN)
    );
    let loud = encode(&vec![2.0; 48_000], 48_000).unwrap();
    let samples = loud[44..].as_chunks::<2>().0;
    assert!(
        samples
            .iter()
            .all(|bytes| i16::from_le_bytes(*bytes) == i16::MAX)
    );
    // 非有限采样按 0 编码，不会污染整段输出。
    let broken = encode(&vec![f32::NAN; 48_000], 48_000).unwrap();
    assert!(broken[44..].iter().all(|&byte| byte == 0));
}

#[test]
fn empty_too_short_too_long_and_invalid_rate_are_rejected_before_encoding() {
    assert!(encode(&[], 24_000).is_err());
    assert!(encode(&vec![0.0; 4799], 24_000).is_err());
    assert!(encode(&vec![0.0; 4800], 24_000).is_ok());
    assert!(encode(&vec![0.0; 24_000 * 60 + 1], 24_000).is_err());
    assert!(encode(&[0.0; 4800], 0).is_err());
}
