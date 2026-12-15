use super::poke_target;

#[test]
fn poke_target_maps_group_and_private_targets_and_rejects_invalid_ids() {
    // 群聊取群号绝对值作为 group_id，被戳成员保持原值。
    assert_eq!(poke_target(-123, 456), Some((123, 456)));
    // 私聊两个参数都用对方 QQ 号。
    assert_eq!(poke_target(123, 123), Some((123, 123)));
    assert_eq!(poke_target(123, 456), Some((123, 123)));
    // 无效目标或最小负数取绝对值溢出都必须拒绝。
    for (room_id, target_id) in [(0, 123), (i64::MIN, 123), (-123, 0), (-123, -1)] {
        assert_eq!(poke_target(room_id, target_id), None);
    }
}
