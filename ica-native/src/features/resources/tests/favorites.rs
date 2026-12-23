use super::*;
use crate::features::resources::browse::favorites::{Coverage, GroupFilter};

fn open_panel() -> (Harness<App>, Vec<UnboundedReceiver<IcaCommand>>) {
    let (mut chat, mut commands) = fixture();
    chat.select(
        chat.rooms
            .iter()
            .position(|room| room.account == 1)
            .unwrap(),
    );
    let mut h = Harness::with(
        Setup::new().size(1000, 680),
        App {
            chat,
            ..Default::default()
        },
    );
    open_tool(&mut h, "QQ 收藏");
    favorite_first_page(&mut commands[0]).send(Ok(json!({
        "collection_list": [
            {"cid":"old", "type":2, "custom_group_id":7, "collect_time":"50", "summary": {"link_summary":{"title":"清单", "brief":"帐篷"}}},
            {"cid":"gone", "status":2},
            {"cid":"file", "type":6, "custom_group_id":7, "summary":{"file_summary":{"file_info":{"name":"帐篷"}}}}
        ], "total_count": 5
    }))).unwrap();
    let window = Tool::Favorites.window();
    h.ctx.set_windows(window, &[Window::MAIN, window]);
    h.settle();
    (h, commands)
}

fn command(
    channel: &mut UnboundedReceiver<IcaCommand>,
    expected: Value,
) -> oneshot::Sender<Result<Value, String>> {
    let mut commands = resource_commands(channel);
    assert_eq!(commands.len(), 1, "只派发当前请求");
    let IcaCommand::QueryResource {
        event,
        request,
        result_tx,
    } = commands.pop().unwrap()
    else {
        panic!("应通过资源合同派发");
    };
    assert_eq!(event, "favoritesRequest");
    assert_eq!(request, expected);
    result_tx
}

fn select(h: &mut Harness<App>, selector: &str, text: &str) {
    h.click(Role::ComboBox, selector);
    h.settle();
    h.click(Role::ListBoxOption, text);
    h.settle();
}

fn group_reply(channel: &mut UnboundedReceiver<IcaCommand>, name: &str) {
    command(channel, json!({"action":"groups"}))
        .send(Ok(json!({
            "customgroupinfo_list":[{"custom_group_id":7,"name":name}]
        })))
        .unwrap();
}

#[test]
fn cross_page_search_discloses_failure_and_sorts_filtered_results_after_retry() {
    let (mut h, mut commands) = open_panel();
    h.click(Role::Button, "分组管理");
    group_reply(&mut commands[0], "出行");
    h.settle();
    h.click(Role::Button, "返回收藏");
    h.click(Role::TextInput, "搜索收藏");
    h.type_text("帐篷");
    select(&mut h, "收藏筛选类型", "链接");
    select(&mut h, "收藏分组筛选", "出行");
    assert!(
        resource_commands(&mut commands[0]).is_empty(),
        "修改词和筛选不能发服务器搜索"
    );
    h.get(Role::Button, "[链接] 清单");
    assert!(h.find(Role::Button, "[文件] 帐篷").is_none());

    h.click(Role::Button, "跨页检索");
    command(&mut commands[0], json!({"action":"list","options":{"page_size":30,"start_pos":3}}))
        .send(Ok(json!({"collection_list":[
            {"cid":"new", "type":8, "custom_group_id":7, "create_time":100000000001u64, "summary":{"rich_media_summary":{"title":"帐篷推荐","original_uri":"https://example.org/tent"}}}
        ],"total_count":5}))).unwrap();
    h.settle();
    command(
        &mut commands[0],
        json!({"action":"list","options":{"page_size":30,"start_pos":4}}),
    )
    .send(Err("ACK 等待超时".into()))
    .unwrap();
    h.settle();
    h.get(Role::Button, "[链接] 帐篷推荐");
    let browser = &h.app.chat.resources.favorites;
    assert!(matches!(browser.catalog.coverage, Coverage::Interrupted(_)));
    assert!(browser.error.as_deref().unwrap().contains("旧版 Bridge"));
    assert!(
        resource_commands(&mut commands[0]).is_empty(),
        "失败不自动重发"
    );

    h.click(Role::Button, "加载更多");
    command(&mut commands[0], json!({"action":"list","options":{"page_size":30,"start_pos":4}}))
        .send(Ok(json!({"collection_list":[
            {"cid":"other", "type":2, "custom_group_id":9, "collect_time":200, "summary":{"link_summary":{"title":"另一组帐篷"}}}
        ],"total_count":5}))).unwrap();
    h.settle();
    let browser = &h.app.chat.resources.favorites;
    assert!(browser.catalog.coverage == Coverage::Complete);
    assert_eq!(
        browser
            .visible()
            .iter()
            .map(|item| item.cid.as_str())
            .collect::<Vec<_>>(),
        ["new", "old"]
    );
    select(&mut h, "收藏时间排序", "最早在前");
    let browser = &h.app.chat.resources.favorites;
    assert_eq!(
        browser
            .visible()
            .iter()
            .map(|item| item.cid.as_str())
            .collect::<Vec<_>>(),
        ["old", "new"]
    );
    assert!(resource_commands(&mut commands[1]).is_empty());
}

#[test]
fn group_and_star_actions_use_the_bound_account_and_confirmed_results() {
    let (mut h, mut commands) = open_panel();
    // 主窗口选了另一账号，但已打开的收藏仍绑定原账号。
    let other = h
        .app
        .chat
        .rooms
        .iter()
        .position(|room| room.account == 2)
        .unwrap();
    h.app.chat.select(other);
    h.click(Role::Button, "分组管理");
    group_reply(&mut commands[0], "出行");
    h.settle();
    h.app.chat.resources.favorites.catalog.group_name = "周末".into();
    h.settle();
    h.click(Role::Button, "创建分组");
    command(&mut commands[0], json!({"action":"addGroup","name":"周末"}))
        .send(Ok(json!({"custom_group_id":8})))
        .unwrap();
    h.settle();
    group_reply(&mut commands[0], "出行");
    h.settle();
    h.click(Role::Button, "重命名分组：出行");
    h.app.chat.resources.favorites.catalog.group_name = "露营".into();
    h.settle();
    h.click(Role::Button, "保存名称");
    command(
        &mut commands[0],
        json!({"action":"editGroup","groupId":7,"name":"露营"}),
    )
    .send(Ok(Value::Null))
    .unwrap();
    h.settle();
    group_reply(&mut commands[0], "露营");
    h.settle();
    h.click(Role::Button, "返回收藏");
    h.click(Role::Button, "[链接] 清单");
    command(&mut commands[0], json!({"action":"get","cid":"old"}))
        .send(Ok(
            json!({"collection":{"cid":"old","type":2,"custom_group_id":7}}),
        ))
        .unwrap();
    h.settle();
    h.click(Role::Button, "添加星标");
    command(
        &mut commands[0],
        json!({"action":"edit","cid":"old","changes":{"star_mark":true}}),
    )
    .send(Ok(Value::Null))
    .unwrap();
    h.settle();
    h.get(Role::Button, "取消星标");
    h.get(Role::Button, "★ [链接] 清单");

    h.click(Role::Button, "新建收藏");
    select(&mut h, "新建收藏分组", "露营");
    h.app.chat.resources.favorites.draft.text = "新事项".into();
    h.settle();
    h.click(Role::Button, "创建收藏");
    command(
        &mut commands[0],
        json!({"action":"add","favorite":{"type":"text","text":"新事项","custom_group_id":7}}),
    )
    .send(Ok(json!({"cid":"note"})))
    .unwrap();
    h.settle();
    favorite_first_page(&mut commands[0]).send(Ok(json!({"collection_list":[
        {"cid":"old","type":2,"star_mark":true,"custom_group_id":7,"summary":{"link_summary":{"title":"清单"}}},
        {"cid":"file","type":6,"custom_group_id":7,"summary":{"file_summary":{"file_info":{"name":"帐篷"}}}}
    ]}))).unwrap();
    h.settle();

    h.click(Role::Button, "批量管理");
    h.click(Role::CheckBox, "选中收藏：清单");
    h.click(Role::CheckBox, "选中收藏：帐篷");
    select(&mut h, "批量移动目标分组", "未分组");
    h.click(Role::Button, "移动所选");
    command(
        &mut commands[0],
        json!({"action":"move","cid":["file","old"],"groupId":0}),
    )
    .send(Ok(json!({
        "success":false,"results":[{"id":"old","result":0},{"id":"file","result":-9}]
    })))
    .unwrap();
    h.settle();
    let browser = &h.app.chat.resources.favorites;
    assert_eq!(browser.favorites[0].custom_group_id, Some(0));
    assert_eq!(browser.favorites[1].custom_group_id, Some(7));
    assert_eq!(
        browser
            .catalog
            .marked
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["file"]
    );
    assert!(browser.error.as_deref().unwrap().contains("失败 1 项"));

    h.click(Role::Button, "分组管理");
    h.click(Role::Button, "删除分组：露营");
    h.click(Role::Button, "确认删除分组");
    command(
        &mut commands[0],
        json!({"action":"deleteGroup","groupId":7}),
    )
    .send(Ok(json!({"success":true,"results":[{"id":7,"result":0}]})))
    .unwrap();
    h.settle();
    let _refresh = favorite_first_page(&mut commands[0]);
    assert!(h.app.chat.resources.favorites.catalog.groups.is_empty());
    assert!(resource_commands(&mut commands[1]).is_empty());
}

#[test]
fn batch_delete_keeps_refused_and_unconfirmed_items_and_discards_stale_replies() {
    let (mut h, mut commands) = open_panel();
    h.click(Role::Button, "批量管理");
    h.click(Role::CheckBox, "选中收藏：清单");
    h.click(Role::CheckBox, "选中收藏：帐篷");
    h.click(Role::Button, "批量删除");
    assert!(
        resource_commands(&mut commands[0]).is_empty(),
        "删除必须二次确认"
    );
    h.click(Role::Button, "确认批量删除");
    let receipt = command(
        &mut commands[0],
        json!({"action":"delete","cid":["file","old"]}),
    );
    assert_eq!(
        h.app.chat.resources.favorites.favorites.len(),
        2,
        "未获回执不移动列表"
    );
    receipt
        .send(Ok(
            json!({"success":true,"results":[{"id":"old","result":0}]}),
        ))
        .unwrap();
    h.settle();
    let browser = &h.app.chat.resources.favorites;
    assert_eq!(
        browser
            .favorites
            .iter()
            .map(|item| item.cid.as_str())
            .collect::<Vec<_>>(),
        ["file"]
    );
    assert_eq!(
        browser
            .catalog
            .marked
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["file"]
    );
    assert!(browser.error.as_deref().unwrap().contains("未确认 1 项"));
    assert!(matches!(browser.catalog.coverage, Coverage::Interrupted(_)));
    assert!(!browser.has_more, "删除写入后不复用旧游标");

    h.click(Role::Button, "批量删除");
    h.click(Role::Button, "确认批量删除");
    let stale = command(&mut commands[0], json!({"action":"delete","cid":["file"]}));
    inject(&mut h.app.chat, 1, "socketDisconnected", Value::Null);
    h.settle();
    assert!(
        stale
            .send(Ok(json!({"results":[{"id":"file","result":0}]})))
            .is_err()
    );
    assert!(h.app.chat.resources.favorites.catalog.marked.is_empty());
    assert_eq!(
        h.app.chat.resources.favorites.catalog.group,
        GroupFilter::All
    );
    assert!(resource_commands(&mut commands[1]).is_empty());
}
