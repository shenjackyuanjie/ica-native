use super::*;

fn path_is(actual: Option<&Path>, expected: &Path) {
    assert_eq!(actual, Some(expected));
}

#[test]
fn platform_defaults_resolve_under_ica_native_data_root() {
    let temp = PathBuf::from("C:\\Temp");
    let env = MapEnv::new(temp.clone())
        .with("LOCALAPPDATA", "C:\\Local")
        .with("APPDATA", "C:\\Roaming")
        .with("USERPROFILE", "C:\\Users\\me");
    let paths = resolve(&env, Platform::Windows);
    let root = PathBuf::from("C:\\Local").join("ica-native");
    assert_eq!(paths.root(), Some(root.as_path()));
    assert!(!paths.is_root_explicit());
    path_is(paths.groups_dir(), &root.join("groups"));
    path_is(paths.state_dir(), &root);
    path_is(paths.lock_dir(), &root);
    path_is(paths.drafts_dir(), &root.join("drafts"));
    path_is(paths.data_dir(), &root.join("data"));
    path_is(paths.stickers_dir(), &root.join("stickers"));
    path_is(
        paths.room_downloads_file(),
        &root.join("room_downloads.json"),
    );
    assert_eq!(
        paths.downloads_dir(),
        PathBuf::from("C:\\Users\\me")
            .join("Downloads")
            .join("ica-native")
    );
    assert_eq!(paths.images_temp_dir(), temp.join("ica-native-images"));
    path_is(
        paths.legacy_cpui_root(),
        &PathBuf::from("C:\\Local").join("ica-cpui"),
    );
    assert_eq!(
        paths.legacy_client_data_root(),
        PathBuf::from("C:\\Roaming").join("ica-native")
    );
    assert_eq!(
        paths.icalingua_stickers_dir(),
        PathBuf::from("C:\\Roaming")
            .join("icalingua")
            .join("stickers")
    );
    for component in [
        Component::Groups,
        Component::Shortcuts,
        Component::Assistant,
        Component::Lock,
        Component::RoomDownloads,
        Component::Drafts,
        Component::Databases,
        Component::Stickers,
    ] {
        assert!(!paths.is_explicit(component));
    }
}

#[test]
fn unix_roots_follow_xdg_home_with_platform_specific_legacy_candidates() {
    let temp = PathBuf::from("/tmp");
    let env = MapEnv::new(temp.clone())
        .with("HOME", "/home/me")
        .with("XDG_DATA_HOME", "/data");
    let linux = resolve(&env, Platform::Linux);
    assert_eq!(linux.root(), Some(Path::new("/data/ica-native")));
    assert_eq!(linux.legacy_cpui_root(), Some(Path::new("/data/ica-cpui")));
    assert_eq!(
        linux.downloads_dir(),
        Path::new("/tmp/ica-native-downloads")
    );
    assert_eq!(linux.images_temp_dir(), Path::new("/tmp/ica-native-images"));
    assert_eq!(
        linux.legacy_client_data_root(),
        Path::new("/data/ica-native")
    );
    assert_eq!(
        linux.icalingua_stickers_dir(),
        Path::new("/home/me/.config/icalingua/stickers")
    );

    let env = MapEnv::new(temp.clone()).with("HOME", "/home/me");
    let linux = resolve(&env, Platform::Linux);
    assert_eq!(
        linux.root(),
        Some(Path::new("/home/me/.local/share/ica-native"))
    );
    assert_eq!(
        linux.legacy_cpui_root(),
        Some(Path::new("/home/me/.local/share/ica-cpui"))
    );

    let mac = resolve(&env, Platform::MacOs);
    assert_eq!(
        mac.root(),
        Some(Path::new("/home/me/Library/Application Support/ica-native"))
    );
    assert_eq!(
        mac.legacy_client_data_root(),
        Path::new("/home/me/Library/Application Support/ica-native")
    );
    assert_eq!(
        mac.icalingua_stickers_dir(),
        Path::new("/home/me/Library/Application Support/icalingua/stickers")
    );
}

#[test]
fn explicit_data_root_wins_over_every_legacy_override_and_marks_them_explicit() {
    let env = MapEnv::new("C:\\Temp")
        .with(DATA_DIR_ENV, "D:\\Portable")
        .with(LEGACY_GROUPS_DIR_ENV, "D:\\OldGroups")
        .with(LEGACY_LOCK_DIR_ENV, "D:\\OldLock")
        .with(LEGACY_DRAFTS_DIR_ENV, "D:\\OldDrafts")
        .with(LEGACY_DATA_DIR_ENV, "D:\\OldData")
        .with(LEGACY_STICKERS_DIR_ENV, "D:\\OldStickers")
        .with(LEGACY_PREFERENCES_DIR_ENV, "D:\\OldPrefs")
        .with(DOWNLOADS_DIR_ENV, "D:\\NewDownloads")
        .with(LEGACY_DOWNLOADS_DIR_ENV, "D:\\OldDownloads");
    let paths = resolve(&env, Platform::Windows);
    let root = PathBuf::from("D:\\Portable");
    assert!(paths.is_root_explicit());
    assert_eq!(paths.root(), Some(root.as_path()));
    path_is(paths.groups_dir(), &root.join("groups"));
    path_is(paths.state_dir(), &root);
    path_is(paths.lock_dir(), &root);
    path_is(paths.drafts_dir(), &root.join("drafts"));
    path_is(paths.data_dir(), &root.join("data"));
    path_is(paths.stickers_dir(), &root.join("stickers"));
    path_is(
        paths.room_downloads_file(),
        &root.join("room_downloads.json"),
    );
    assert_eq!(paths.downloads_dir(), Path::new("D:\\NewDownloads"));
    for component in [
        Component::Groups,
        Component::Shortcuts,
        Component::Assistant,
        Component::Lock,
        Component::RoomDownloads,
        Component::Drafts,
        Component::Databases,
        Component::Stickers,
    ] {
        assert!(paths.is_explicit(component));
    }
}

#[test]
fn legacy_module_overrides_keep_their_old_locations_without_moving_other_modules() {
    let env = MapEnv::new("C:\\Temp")
        .with("LOCALAPPDATA", "C:\\Local")
        .with(LEGACY_GROUPS_DIR_ENV, "D:\\Custom\\groups")
        .with(LEGACY_LOCK_DIR_ENV, "D:\\Locks")
        .with(LEGACY_DRAFTS_DIR_ENV, "D:\\Drafts")
        .with(LEGACY_DATA_DIR_ENV, "D:\\DatabasesRoot")
        .with(LEGACY_STICKERS_DIR_ENV, "D:\\Stickers")
        .with(LEGACY_PREFERENCES_DIR_ENV, "D:\\Prefs")
        .with(LEGACY_DOWNLOADS_DIR_ENV, "D:\\Downloads");
    let paths = resolve(&env, Platform::Windows);
    let root = PathBuf::from("C:\\Local").join("ica-native");
    assert_eq!(paths.root(), Some(root.as_path()));
    assert!(!paths.is_root_explicit());
    path_is(paths.groups_dir(), Path::new("D:\\Custom\\groups"));
    path_is(paths.state_dir(), Path::new("D:\\Custom"));
    path_is(paths.lock_dir(), Path::new("D:\\Locks"));
    path_is(paths.drafts_dir(), Path::new("D:\\Drafts"));
    path_is(paths.data_dir(), Path::new("D:\\DatabasesRoot"));
    path_is(paths.stickers_dir(), Path::new("D:\\Stickers"));
    path_is(
        paths.room_downloads_file(),
        Path::new("D:\\Prefs\\room_downloads.json"),
    );
    assert_eq!(paths.downloads_dir(), Path::new("D:\\Downloads"));
    for component in [
        Component::Groups,
        Component::Shortcuts,
        Component::Assistant,
        Component::Lock,
        Component::RoomDownloads,
        Component::Drafts,
        Component::Databases,
        Component::Stickers,
    ] {
        assert!(paths.is_explicit(component));
    }

    let only_lock = MapEnv::new("C:\\Temp")
        .with("LOCALAPPDATA", "C:\\Local")
        .with(LEGACY_LOCK_DIR_ENV, "D:\\Locks");
    let paths = resolve(&only_lock, Platform::Windows);
    assert!(paths.is_explicit(Component::Lock));
    assert!(!paths.is_explicit(Component::Groups));
    assert!(!paths.is_explicit(Component::Databases));
    path_is(paths.lock_dir(), Path::new("D:\\Locks"));
    path_is(paths.groups_dir(), &root.join("groups"));
    path_is(paths.data_dir(), &root.join("data"));
}

#[test]
fn downloads_prefer_new_env_then_legacy_env_then_platform_default() {
    let new = resolve(
        &MapEnv::new("C:\\Temp")
            .with(DOWNLOADS_DIR_ENV, "D:\\New")
            .with(LEGACY_DOWNLOADS_DIR_ENV, "D:\\Old"),
        Platform::Windows,
    );
    assert_eq!(new.downloads_dir(), Path::new("D:\\New"));

    let old = resolve(
        &MapEnv::new("C:\\Temp").with(LEGACY_DOWNLOADS_DIR_ENV, "D:\\Old"),
        Platform::Windows,
    );
    assert_eq!(old.downloads_dir(), Path::new("D:\\Old"));

    let windows_default = resolve(
        &MapEnv::new("C:\\Temp").with("USERPROFILE", "C:\\Users\\me"),
        Platform::Windows,
    );
    assert_eq!(
        windows_default.downloads_dir(),
        Path::new("C:\\Users\\me\\Downloads\\ica-native")
    );

    let windows_fallback = resolve(&MapEnv::new("C:\\Temp"), Platform::Windows);
    assert_eq!(
        windows_fallback.downloads_dir(),
        Path::new("C:\\Temp\\ica-native-downloads")
    );

    let unix_default = resolve(
        &MapEnv::new("/tmp").with("HOME", "/home/me"),
        Platform::Linux,
    );
    assert_eq!(
        unix_default.downloads_dir(),
        Path::new("/tmp/ica-native-downloads")
    );
}
