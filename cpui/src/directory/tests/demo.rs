use super::super::{self as directory, Key, demo, essence, files};
use crate::{App, model::Chat};
use cpui_test::{Harness, Role, Setup};

#[test]
fn offline_directory_selects_existing_chat_and_opens_a_contact_without_history() {
    let mut app = App::default();
    let count = app.chat.rooms.len();
    let original_id = app
        .chat
        .rooms
        .iter()
        .find(|room| room.name == "林栀")
        .unwrap()
        .id;
    directory::open(&mut app.chat);
    let mut h = Harness::with(Setup::new().size(960, 760), app);
    h.click(Role::Button, "林栀 · 10002");
    assert_eq!(h.app.chat.room().id, original_id);
    assert_eq!(h.app.chat.rooms.len(), count);
    directory::open(&mut h.app.chat);
    h.frame();
    h.click(Role::Button, "小雨 · 10004");
    let room = h.app.chat.room();
    assert_eq!(room.name, "小雨");
    assert!(room.messages.is_empty());
    assert_eq!(h.app.chat.rooms.len(), count + 1);
}

#[test]
fn offline_directory_refresh_keeps_essence_and_browses_distinct_folders() {
    let mut chat = Chat::default();
    let key = Key::of(chat.room());
    let index = chat.selected;
    files::fetch_files(&mut chat, key);
    let st = chat.directory.extras.files.get_mut(&key).unwrap();
    assert!(st.entries.iter().any(|file| file.name == "群规说明.pdf"));
    assert!(st.enter("demo-folder", "共享资料"));
    files::fetch_files(&mut chat, key);
    let st = chat.directory.extras.files.get_mut(&key).unwrap();
    assert_eq!(
        st.entries
            .iter()
            .map(|file| file.name.as_str())
            .collect::<Vec<_>>(),
        ["路线备忘.txt"]
    );
    assert!(st.up());
    files::fetch_files(&mut chat, key);
    assert!(
        chat.directory.extras.files[&key]
            .entries
            .iter()
            .any(|file| file.name == "群规说明.pdf")
    );

    assert!(essence::set_essence(&mut chat, index, "demo-ess-1", false));
    essence::fetch_essence(&mut chat, key, 0);
    assert!(chat.directory.extras.essence[&key].items.is_empty());
}

#[test]
fn offline_directory_exports_only_the_chosen_png_from_the_builtin_atlas() {
    let dir = std::env::temp_dir().join(format!("ica-offline-avatar-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let wrong = dir.join("avatar.jpg");
    assert!(demo::save_avatar(&wrong, 3, false).is_err());
    assert!(!wrong.exists());
    let dest = dir.join("avatar.PNG");
    demo::save_avatar(&dest, 3, false).unwrap();
    let bytes = std::fs::read(dest).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    let decoded = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
        .unwrap()
        .into_rgba8();
    let expected = crate::app::demo::avatar(10002, false).unwrap();
    assert_eq!(decoded.dimensions(), expected.size());
    assert_eq!(decoded.as_raw().as_slice(), expected.rgba());
}
