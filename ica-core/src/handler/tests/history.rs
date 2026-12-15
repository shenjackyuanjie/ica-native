use super::{latest_history_message_id, normalize_ack_list};
use crate::handler::history_commands::search_args;
use crate::{SearchCursor, SearchRequest};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::json;

#[test]
fn ack_list_accepts_flat_and_nested_socket_payloads() {
    assert_eq!(
        normalize_ack_list(vec![json!({"id": 1})]),
        json!([{"id": 1}])
    );
    assert_eq!(
        normalize_ack_list(vec![json!([{"id": 1}, {"id": 2}])]),
        json!([{"id": 1}, {"id": 2}])
    );
}

#[test]
fn global_search_keeps_filter_positions_when_falling_back_to_offset() {
    let mut request = SearchRequest {
        request_id: 9,
        room_id: 0,
        keyword: String::new(),
        offset: 20,
        cursor: Some(SearchCursor {
            room_id: -2,
            id: json!(7),
            time: 150,
        }),
        sender_id: Some(3),
        start_time: None,
        end_time: Some(200),
    };
    assert_eq!(
        search_args(&request),
        vec![
            json!(0),
            json!(""),
            json!({"time":150, "id":7, "roomId":-2, "offset":20}),
            json!(3),
            json!(null),
            json!(200)
        ]
    );
    request.cursor = None;
    assert_eq!(
        search_args(&request),
        vec![
            json!(0),
            json!(""),
            json!(20),
            json!(3),
            json!(null),
            json!(200)
        ]
    );
}

#[test]
fn latest_history_id_uses_legacy_private_and_group_shapes() {
    let private = STANDARD
        .decode(latest_history_message_id(0x0102_0304).unwrap())
        .unwrap();
    let group = STANDARD
        .decode(latest_history_message_id(-0x0102_0304).unwrap())
        .unwrap();

    assert_eq!(private.len(), 17);
    assert_eq!(group.len(), 21);
    assert_eq!(&private[..4], &[1, 2, 3, 4]);
    assert_eq!(&group[..4], &[1, 2, 3, 4]);
    assert!(private[4..].iter().all(|byte| *byte == 0));
    assert!(group[4..].iter().all(|byte| *byte == 0));
}
