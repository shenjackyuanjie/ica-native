use super::*;
use std::sync::{Arc, Mutex};

fn payload(value: JsonValue) -> Payload {
    Payload::Text(vec![value])
}

#[tokio::test]
async fn resume_skips_uploaded_chunks_and_complete_upload_sends_none() {
    let data = vec![7_u8; CHUNK_SIZE * 2 + 1];
    let calls = Arc::new(Mutex::new(Vec::new()));
    let hash = upload_file_with("fixture.bin", &data, {
        let calls = calls.clone();
        move |event, args, _| {
            let calls = calls.clone();
            let event = event.to_string();
            let offset = args
                .get(1)
                .and_then(JsonValue::as_u64)
                .map(|value| value as usize);
            calls.lock().unwrap().push((event.clone(), offset));
            std::future::ready(if event == "requestUpload" {
                Ok(payload(json!({"allSuccess": false, "uploaded": [0]})))
            } else {
                Ok(payload(json!(true)))
            })
        }
    })
    .await
    .unwrap();
    assert_eq!(hash, sha256(&data));
    assert_eq!(
        *calls.lock().unwrap(),
        vec![
            ("requestUpload".into(), None),
            ("uploadFile".into(), Some(CHUNK_SIZE)),
            ("uploadFile".into(), Some(CHUNK_SIZE * 2)),
        ]
    );

    // Bridge 报告全部就绪时不再重传任何分片。
    let complete_calls = Arc::new(Mutex::new(Vec::new()));
    upload_file_with("fixture.bin", b"already uploaded", {
        let complete_calls = complete_calls.clone();
        move |event, _, _| {
            complete_calls.lock().unwrap().push(event.to_string());
            std::future::ready(Ok(payload(json!({"allSuccess": true, "uploaded": []}))))
        }
    })
    .await
    .unwrap();
    assert_eq!(*complete_calls.lock().unwrap(), ["requestUpload"]);
}

#[tokio::test]
async fn chunk_failures_retry_three_times_and_never_report_success() {
    // Bridge 明确拒绝分片：重试 3 次后失败，错误里带上失败的偏移量。
    let calls = Arc::new(Mutex::new(Vec::new()));
    let error = upload_file_with("fixture.bin", b"new file", {
        let calls = calls.clone();
        move |event, _, _| {
            calls.lock().unwrap().push(event.to_string());
            std::future::ready(if event == "requestUpload" {
                Ok(payload(json!({"allSuccess": false, "uploaded": []})))
            } else {
                Ok(payload(json!(false)))
            })
        }
    })
    .await
    .unwrap_err();
    assert!(error.contains("offset=0"));
    assert_eq!(
        calls
            .lock()
            .unwrap()
            .iter()
            .filter(|event| event.as_str() == "uploadFile")
            .count(),
        3
    );

    // 传输层超时同样重试 3 次，最终返回超时错误而不是伪造成功。
    let attempts = Arc::new(Mutex::new(0));
    let error = upload_file_with("fixture.bin", b"new file", {
        let attempts = attempts.clone();
        move |event, _, _| {
            let attempts = attempts.clone();
            let event = event.to_string();
            std::future::ready(if event == "requestUpload" {
                Ok(payload(json!({"allSuccess": false, "uploaded": []})))
            } else {
                *attempts.lock().unwrap() += 1;
                Err(AckError {
                    event,
                    failure: crate::ack::AckFailure::Timeout,
                })
            })
        }
    })
    .await
    .unwrap_err();
    assert!(error.contains("ACK 等待超时"));
    assert_eq!(*attempts.lock().unwrap(), 3);
}

#[test]
fn malformed_resume_state_is_rejected_instead_of_reuploading_from_a_guess() {
    for value in [
        json!({}),
        json!({"allSuccess": "no", "uploaded": []}),
        json!({"allSuccess": false, "uploaded": "0"}),
        json!({"allSuccess": false, "uploaded": [-1]}),
    ] {
        assert!(matches!(
            parse_upload_status(&payload(value)).unwrap_err().failure,
            crate::ack::AckFailure::InvalidResponse(_)
        ));
    }
}
