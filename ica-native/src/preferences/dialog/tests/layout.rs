use cpui::{Rect, Shortcut, Window};
use cpui_test::{Harness, Role, Setup};

use super::{app_with_config, cleanup, isolated_dir};
use crate::preferences::Language;

fn rows(rects: &[Rect]) -> usize {
    let mut ys: Vec<i32> = rects.iter().map(|rect| rect.y.round() as i32).collect();
    ys.sort_unstable();
    ys.dedup();
    ys.len()
}

#[test]
fn preferences_modal_is_wider_but_stays_centered_and_fits_narrow_windows() {
    let mut h = Harness::with(Setup::new().size(1310, 960), crate::App::default());
    h.shortcut(Shortcut::command(','));
    h.settle();
    let left = h.get(Role::Button, "恢复默认").rect();
    let right = h.get(Role::Button, "完成").rect();
    let right_edge = right.x + right.w;
    assert!(
        right_edge - left.x > 560.0,
        "常规窗口内底栏不会缩在旧的窄框中"
    );
    assert!((left.x - (1310.0 - right_edge)).abs() < 2.0, "面板仍居中");
    h.click_at((left.x - 10.0, left.y));
    h.settle();
    h.get(Role::Button, "完成");

    h.resize(420, 560);
    h.settle();
    let rect = h.get(Role::Button, "完成").rect();
    assert!(
        rect.x + rect.w < 410.0 && rect.y + rect.h < 555.0,
        "窄窗口内按钮不被裁切"
    );
    h.click_at((5.0, 260.0));
    h.settle();
    assert!(
        h.find(Role::Button, "完成").is_none(),
        "单击遮罩仍返回主窗口"
    );
}

#[test]
fn independent_window_size_fits_the_work_area_without_shrinking_on_normal_screens() {
    let regular = super::super::window_sizing(None);
    assert_eq!(
        regular.default_size,
        (super::super::DEFAULT_WIDTH, super::super::DEFAULT_HEIGHT)
    );
    assert_eq!(
        regular.min_size,
        (super::super::MIN_WIDTH, super::super::MIN_HEIGHT)
    );
    assert!(
        regular.default_size.0 > 520.0,
        "默认宽度应比旧版 520 适当加宽"
    );

    let full_hd = super::super::window_sizing(Some((1920.0, 1040.0)));
    assert_eq!(full_hd, regular, "大屏沿用默认尺寸和最小尺寸");

    let laptop = super::super::window_sizing(Some((1366.0, 728.0)));
    assert_eq!(laptop.default_size.0, regular.default_size.0);
    assert!(
        laptop.default_size.1 < regular.default_size.1
            && laptop.default_size.1 <= 728.0 - super::super::FRAME_HEIGHT,
        "矮工作区只收矮高度，为标题栏和边框留出空间"
    );
    assert_eq!(laptop.min_size, regular.min_size);

    let narrow = super::super::window_sizing(Some((560.0, 500.0)));
    assert!(
        narrow.default_size.0 < regular.default_size.0
            && narrow.default_size.0 <= 560.0 - super::super::FRAME_WIDTH,
        "窄工作区收窄默认宽度，不能让偏好窗越出可用视口"
    );
    assert!(narrow.default_size.1 <= 500.0 - super::super::FRAME_HEIGHT);
    assert!(
        narrow.min_size.0 <= narrow.default_size.0 && narrow.min_size.1 <= narrow.default_size.1
    );

    let tiny = super::super::window_sizing(Some((360.0, 420.0)));
    assert!(
        tiny.min_size.0 < regular.min_size.0 && tiny.min_size.1 < regular.min_size.1,
        "工作区小于原定最小尺寸时下限随可用空间同步收缩"
    );
    assert!(tiny.default_size.0 <= 360.0 - super::super::FRAME_WIDTH);
    assert!(tiny.default_size.1 <= 420.0 - super::super::FRAME_HEIGHT);
    assert_eq!(
        tiny.default_size, tiny.min_size,
        "极小视口下默认尺寸不低于收缩后的下限"
    );
}

#[test]
fn categories_fit_and_wrap_at_wide_and_narrow_sizes_in_every_locale() {
    // 五种语言各检查八个分类标签及独立窗口入口。
    let locales: [(Language, [&str; 9]); 5] = [
        (
            Language::Simplified,
            [
                "常用",
                "外观",
                "字体渲染",
                "消息",
                "通知",
                "媒体",
                "存储",
                "关于",
                "在独立窗口中打开",
            ],
        ),
        (
            Language::Traditional,
            [
                "常用",
                "外觀",
                "字型渲染",
                "訊息",
                "通知",
                "媒體",
                "儲存",
                "關於",
                "在獨立視窗中開啟",
            ],
        ),
        (
            Language::English,
            [
                "General",
                "Appearance",
                "Fonts",
                "Messages",
                "Notifications",
                "Media",
                "Storage",
                "About",
                "Open in a separate window",
            ],
        ),
        (
            Language::Japanese,
            [
                "一般",
                "外観",
                "文字描画",
                "メッセージ",
                "通知",
                "メディア",
                "ストレージ",
                "情報",
                "別ウィンドウで開く",
            ],
        ),
        (
            Language::Korean,
            [
                "일반",
                "모양",
                "글꼴 렌더링",
                "메시지",
                "알림",
                "미디어",
                "저장소",
                "정보",
                "별도 창에서 열기",
            ],
        ),
    ];
    let width = super::super::DEFAULT_WIDTH;
    let height = super::super::DEFAULT_HEIGHT;
    for (language, labels) in locales {
        let (popout, categories) = labels.split_last().unwrap();
        let dir = isolated_dir(&format!("layout-{language:?}"));
        let mut app = app_with_config(&dir);
        app.chat.preferences.lang = language;
        app.chat.preferences.apply_language = true;
        let mut h = Harness::with(Setup::new().size(width as u32, height as u32), app);
        h.shortcut(Shortcut::command(','));
        h.settle();
        let modal: Vec<_> = categories
            .iter()
            .map(|label| h.get(Role::RadioButton, label).rect())
            .collect();
        let popup = h.get(Role::Button, popout).rect();
        let navigation_right = modal.iter().map(|r| r.x + r.w).fold(0.0, f32::max);
        assert!(navigation_right <= popup.x && popup.w < 40.0);
        assert!(
            popup.x - navigation_right < 12.0,
            "导航铺满弹出按钮左边的剩余空间"
        );
        if language == Language::Simplified {
            assert_eq!(rows(&modal), 1, "简体中文在默认宽度应排满一行");
        }
        for (label, rect) in categories.iter().zip(&modal) {
            assert!(
                rect.w > 0.0 && rect.h > 0.0 && rect.x >= 0.0 && rect.x + rect.w <= width,
                "{language:?}: 模态中的「{label}」应在窗口内可见，实际 {rect:?}"
            );
        }
        let frame = h.click(Role::Button, popout);
        let [(pop, options)] = frame.open_windows.as_slice() else {
            panic!("{language:?}: 应请求打开独立偏好窗");
        };
        assert_eq!(
            options.size,
            (width, height),
            "{language:?}: 无显示器信息时独立窗使用新的默认宽度"
        );
        let both = [Window::MAIN, *pop];
        h.ctx.set_windows(Window::MAIN, &both);
        h.settle();
        h.ctx.set_windows(*pop, &both);
        h.settle();
        let wide: Vec<_> = categories
            .iter()
            .map(|label| h.get(Role::RadioButton, label).rect())
            .collect();
        for (label, rect) in categories.iter().zip(&wide) {
            assert!(
                rect.w > 0.0 && rect.h > 0.0 && rect.x >= 0.0 && rect.x + rect.w <= width,
                "{language:?}: 宽窗分类「{label}」应在窗口内可见，实际 {rect:?}"
            );
        }
        assert!(
            h.find(Role::Button, popout).is_none(),
            "独立窗不重复显示弹出按钮"
        );

        h.resize(380, 620);
        h.settle();
        let narrow: Vec<_> = categories
            .iter()
            .map(|label| h.get(Role::RadioButton, label).rect())
            .collect();
        for (label, rect) in categories.iter().zip(&narrow) {
            assert!(
                rect.w > 0.0 && rect.h > 0.0 && rect.x >= 0.0 && rect.x + rect.w <= 380.0,
                "{language:?}: 窄窗分类「{label}」应留在窗口内，实际 {rect:?}"
            );
        }
        // 极窄视口（小于默认最小宽度，例如小屏扣除边框后）必须折成多行而不是越界或截断。
        h.resize(300, 560);
        h.settle();
        let wrapped: Vec<_> = categories
            .iter()
            .map(|label| h.get(Role::RadioButton, label).rect())
            .collect();
        assert!(rows(&wrapped) >= 2, "{language:?}: 极窄视口分类应折成多行");
        for (label, rect) in categories.iter().zip(&wrapped) {
            assert!(
                rect.w > 0.0 && rect.h > 0.0 && rect.x >= 0.0 && rect.x + rect.w <= 300.0,
                "{language:?}: 极窄视口分类「{label}」应在窗口内折行，实际 {rect:?}"
            );
        }
        // 回到最小设计宽度逐页检查：说明换行后，标签、按钮与选择器都不越过右边界。
        h.resize(380, 620);
        h.settle();
        for label in categories {
            h.click(Role::RadioButton, label);
            h.settle();
            let checked: Vec<_> = categories
                .iter()
                .filter(|name| h.get(Role::RadioButton, name).node.toggled() == Some(true.into()))
                .collect();
            assert_eq!(checked, [label], "切页后仅当前页保持选中");
            for role in [
                Role::Label,
                Role::Button,
                Role::RadioButton,
                Role::Switch,
                Role::SpinButton,
                Role::ComboBox,
                Role::TextInput,
            ] {
                for element in h.all(role) {
                    let Some(name) = element.name() else {
                        continue;
                    };
                    let rect = element.rect();
                    if rect.w <= 0.0 || rect.h <= 0.0 {
                        continue;
                    }
                    assert!(
                        rect.x >= -0.5 && rect.x + rect.w <= 380.5,
                        "{language:?}「{label}」页 {role:?}「{name}」在 380 像素窄窗横向越界：{rect:?}"
                    );
                }
            }
        }
        cleanup(&dir);
    }
}
