//! The icon browser: every built-in icon, grouped by category and searchable. Clicking an icon copies its
//! `IconName` path. Shared by the `icons` example and the site's icons page.

use cpui::{App, CursorIcon, IconCategory, IconName, Ui};

/// Icon sizes to preview, in logical pixels.
const SIZES: [f32; 4] = [16.0, 20.0, 24.0, 32.0];
/// How long a cell shows that its name was copied, in seconds.
const COPIED_FOR: f32 = 1.2;

/// Chinese words to find each icon by; the English ones come with the icon set.
const CHINESE: &[(IconName, &str)] = &[
    (IconName::ArrowUp, "箭头 上"),
    (IconName::ArrowDown, "箭头 下"),
    (IconName::ArrowLeft, "箭头 左 返回"),
    (IconName::ArrowRight, "箭头 右 前进"),
    (IconName::Bell, "铃铛 通知 提醒"),
    (IconName::Calendar, "日历 日期"),
    (IconName::Check, "对勾 完成 确认"),
    (IconName::ChevronUp, "折角 上 收起"),
    (IconName::ChevronDown, "折角 下 展开"),
    (IconName::ChevronLeft, "折角 左 上一个"),
    (IconName::ChevronRight, "折角 右 下一个"),
    (IconName::Clock, "时钟 时间"),
    (IconName::Close, "关闭 叉"),
    (IconName::Copy, "复制"),
    (IconName::Download, "下载"),
    (IconName::Edit, "编辑 铅笔"),
    (IconName::Error, "错误 失败"),
    (IconName::ExternalLink, "外部链接 打开"),
    (IconName::Eye, "眼睛 显示 查看"),
    (IconName::EyeOff, "隐藏"),
    (IconName::File, "文件 文档"),
    (IconName::Filter, "筛选 漏斗"),
    (IconName::Folder, "文件夹 目录"),
    (IconName::Heart, "心 收藏 喜欢"),
    (IconName::Help, "帮助 问号"),
    (IconName::Home, "首页 主页"),
    (IconName::Image, "图片 照片 风景"),
    (IconName::Info, "信息 说明 关于"),
    (IconName::List, "列表"),
    (IconName::Lock, "锁 锁定"),
    (IconName::Mail, "邮件 信封"),
    (IconName::Menu, "菜单"),
    (IconName::Minus, "减号 减少"),
    (IconName::Moon, "月亮 深色 夜间"),
    (IconName::More, "更多 省略"),
    (IconName::Pause, "暂停"),
    (IconName::Play, "播放 开始"),
    (IconName::Plus, "加号 添加 新建"),
    (IconName::Redo, "重做"),
    (IconName::Refresh, "刷新 重新加载"),
    (IconName::Search, "搜索 查找"),
    (IconName::Settings, "设置 偏好 滑块 选项 调节"),
    (IconName::Sort, "排序"),
    (IconName::Star, "星 收藏 评分"),
    (IconName::Success, "成功 完成"),
    (IconName::Sun, "太阳 浅色 白天"),
    (IconName::Trash, "删除 垃圾桶"),
    (IconName::Undo, "撤销"),
    (IconName::Unlock, "解锁"),
    (IconName::Upload, "上传"),
    (IconName::User, "用户 个人 账户"),
    (IconName::Warning, "警告 注意"),
    (IconName::Alert, "警示 感叹号 出错"),
    (IconName::AngleBrackets, "尖括号 代码 源码 标记"),
    (IconName::ArrowDownLeft, "拉取 箭头 左下"),
    (IconName::ArrowUpRight, "右上箭头 外链 打开"),
    (IconName::Bold, "粗体 加粗 文本"),
    (IconName::Bookmark, "书签 标记"),
    (IconName::Braces, "花括号 模块 命名空间 对象"),
    (IconName::Brackets, "方括号 小节 数组 配置"),
    (IconName::Callout, "提示框 标注 注释"),
    (IconName::Card, "卡片 类型 类 结构体"),
    (IconName::ChevronUpDown, "上下箭头 选择 下拉"),
    (IconName::ChevronsLeft, "双箭头 向左 采用 后退"),
    (IconName::ChevronsRight, "双箭头 向右 采用 前进"),
    (IconName::ClearResults, "清除结果 清空 搜索结果"),
    (IconName::Cloud, "云 远程 在线"),
    (IconName::Code, "代码 源码 编辑器 括号"),
    (IconName::CollapseAll, "全部折叠 收起 卡片"),
    (IconName::CollapseDown, "向下收起 折叠 面板"),
    (IconName::CollapseLeft, "向左收起 折叠 侧栏"),
    (IconName::CollapseRight, "向右收起 折叠 侧栏"),
    (IconName::CollapseUp, "向上收起 折叠 面板"),
    (IconName::Commit, "提交 节点 版本"),
    (IconName::Compare, "比较 并排 差异"),
    (IconName::Containers, "容器 集装箱 部署"),
    (IconName::Contrast, "外观 主题 对比 深色"),
    (IconName::Cube, "立方体 函数 方法"),
    (IconName::Details, "折叠 详情 展开"),
    (IconName::Diagram, "图表 流程图 示意图"),
    (IconName::Divider, "分隔线 分割线 横线"),
    (IconName::DownloadLine, "下载 拉取 保存"),
    (IconName::Expand, "全屏 放大 最大化"),
    (IconName::ExpandAll, "全部展开 展开 打开"),
    (IconName::FileArchive, "压缩包 压缩文件 归档 文件"),
    (IconName::FileAudio, "音频文件 音乐 声音 文件"),
    (IconName::FileBinary, "二进制文件 可执行 库 文件"),
    (IconName::FileCode, "代码文件 源代码 文件 程序"),
    (IconName::FileConfig, "配置文件 设置 齿轮 文件"),
    (IconName::FileData, "数据文件 键值 数据 文件"),
    (IconName::FileDocker, "Docker文件 容器 编排 文件"),
    (IconName::FileFont, "字体文件 字体 文件"),
    (IconName::FileGit, "Git文件 分支 版本控制 文件"),
    (IconName::FileImage, "图片文件 图片 照片 文件"),
    (IconName::FileInfo, "说明文件 自述 信息 文件"),
    (IconName::FileJson, "JSON文件 花括号 数据 文件"),
    (IconName::FileKey, "密钥文件 环境变量 钥匙 文件"),
    (IconName::FileLicense, "许可证 授权 徽章 文件"),
    (IconName::FileLock, "锁文件 证书 密钥 文件"),
    (IconName::FileMarkdown, "Markdown文件 井号 标题 文件"),
    (IconName::FileOpen, "打开文件 文件 外部"),
    (IconName::FilePackage, "包清单 依赖 包 文件"),
    (IconName::FilePlus, "新建文件 文件 添加 创建"),
    (IconName::FileShell, "脚本文件 终端 命令行 文件"),
    (IconName::FileText, "文本文件 文档 日志 文件"),
    (IconName::FileVideo, "视频文件 视频 影片 文件"),
    (IconName::Files, "文件 文档 资源管理器"),
    (IconName::FloatingWindow, "对话框 弹窗 浮动"),
    (IconName::FolderOpen, "文件夹 打开 目录 展开"),
    (IconName::FolderPlus, "新建目录 文件夹 添加"),
    (IconName::Folders, "文件夹 多个 项目 工作区"),
    (IconName::Font, "字体 字母 字形"),
    (IconName::Format, "格式化 缩进 排版 代码"),
    (IconName::Gear, "齿轮 设置 偏好"),
    (IconName::GitBranch, "分支 合并 版本"),
    (IconName::Globe, "地球 网页 浏览器 网络"),
    (IconName::Heading1, "一级标题 标题"),
    (IconName::Heading2, "二级标题 标题"),
    (IconName::Heading3, "三级标题 标题"),
    (IconName::Highlight, "高亮 标记 文本"),
    (IconName::History, "历史 记录 提交记录"),
    (IconName::IgnoredFiles, "忽略的文件 排除 隐藏"),
    (IconName::InfoLetter, "信息 说明 自述 字母"),
    (IconName::InlineMath, "行内公式 数学 变量"),
    (IconName::Italic, "斜体 强调 文本"),
    (IconName::KeyValue, "键值 数据 属性"),
    (IconName::Keyboard, "键盘 快捷键 按键"),
    (IconName::Link, "链接 超链接 网址"),
    (IconName::ListOrdered, "有序列表 编号 列表"),
    (IconName::ListTree, "树形 层级 目录树"),
    (IconName::Locate, "定位 准星 当前文件"),
    (IconName::LockKeyhole, "锁 锁孔 锁定 安全"),
    (IconName::Markdown, "标记 文档 文本"),
    (IconName::Modules, "模块 网格 方块 扩展"),
    (IconName::MusicNote, "音符 音乐 音频 声音"),
    (IconName::PanelBottom, "底部面板 面板 布局"),
    (IconName::PanelBottomToEditor, "移到编辑器 面板 上移"),
    (IconName::PanelRight, "右侧面板 面板 布局"),
    (IconName::PanelRightToEditor, "移到编辑器 面板 左移"),
    (IconName::Pin, "图钉 固定 钉住"),
    (IconName::PlaySquare, "播放 视频 影片 媒体"),
    (IconName::Prompt, "提示符 脚本 命令行"),
    (IconName::Quote, "引用 引文 块引用"),
    (IconName::Regex, "正则 正则表达式 模式"),
    (IconName::Replace, "替换 替代 文本"),
    (IconName::ReplaceAll, "全部替换 替换 批量"),
    (IconName::ReturnKey, "回车 换行 确认"),
    (IconName::Rollback, "回滚 撤回 还原"),
    (IconName::Server, "服务器 主机 远程"),
    (IconName::Shrink, "退出全屏 缩小 还原"),
    (IconName::Sidebar, "侧栏 显示 布局"),
    (IconName::SidebarCollapsed, "侧栏 收起 隐藏"),
    (IconName::Sigma, "公式 数学 求和"),
    (IconName::SingleColumn, "单栏 上下 差异"),
    (IconName::Sparkle, "生成 闪光 智能"),
    (IconName::SplitView, "分栏 预览 布局"),
    (IconName::SquareCheck, "任务 待办 复选框"),
    (IconName::Stop, "停止 方块 媒体"),
    (IconName::Strikethrough, "删除线 划线 文本"),
    (IconName::SymbolField, "字段 变量 常量 属性"),
    (IconName::Symlink, "符号链接 链接 快捷方式"),
    (IconName::Sync, "同步 交换 远程"),
    (IconName::Table, "表格 电子表格 单元格"),
    (IconName::TableOfContents, "目录 大纲 索引"),
    (IconName::Tag, "标签 版本"),
    (IconName::Terminal, "终端 控制台 命令行 提示符"),
    (IconName::Text, "文本 段落 标题 文字"),
    (IconName::UploadLine, "上传 发布 推送"),
    (IconName::WholeWord, "全字匹配 整词 单词 搜索"),
    (IconName::WindowMaximize, "最大化 窗口 全屏"),
    (IconName::WindowRestore, "还原 窗口 取消最大化"),
    (IconName::Worktree, "工作树 签出 仓库 分支"),
    (IconName::Zipper, "拉链 压缩包 归档"),
    (IconName::AlarmClock, "闹钟 提醒 叫醒"),
    (IconName::AlignCenter, "居中 对齐 段落"),
    (IconName::AlignJustify, "两端对齐 对齐 段落"),
    (IconName::AlignLeft, "左对齐 对齐 段落"),
    (IconName::AlignRight, "右对齐 对齐 段落"),
    (IconName::Archive, "归档 存档 箱子"),
    (IconName::ArrowLeftRight, "左右 交换 箭头"),
    (IconName::Asterisk, "星号 必填 通配符"),
    (IconName::AtSign, "艾特 提及 邮箱"),
    (IconName::Award, "奖章 奖励 成就 徽章 许可证 证书"),
    (IconName::Ban, "禁止 禁用 屏蔽"),
    (IconName::Battery, "电池 电量 电源"),
    (IconName::BatteryLow, "低电量 电池 电量"),
    (IconName::BellOff, "免打扰 通知关闭 静音"),
    (IconName::Bluetooth, "蓝牙 无线 配对"),
    (IconName::Brush, "画笔 刷子 绘画 样式"),
    (IconName::Bug, "缺陷 调试 问题 虫子"),
    (IconName::Building, "建筑 办公楼 公司 组织"),
    (IconName::CalendarCheck, "日历 已安排 完成 日程"),
    (IconName::Camera, "相机 拍照 照片"),
    (IconName::Circle, "圆形 形状"),
    (IconName::Clipboard, "剪贴板 粘贴"),
    (IconName::ClipboardCheck, "已复制 完成 剪贴板"),
    (IconName::CloudRain, "下雨 天气 雨云"),
    (IconName::Coffee, "咖啡 杯子 茶 热饮 休息"),
    (IconName::Compass, "指南针 探索 方向"),
    (IconName::Cpu, "处理器 芯片 硬件"),
    (IconName::CreditCard, "信用卡 支付 银行卡"),
    (IconName::Crop, "裁剪 剪切 图片"),
    (IconName::Database, "数据库 圆柱 存储 数据"),
    (IconName::DollarSign, "美元 金钱 价格 货币"),
    (IconName::Droplet, "水滴 液体 湿度"),
    (IconName::Eraser, "橡皮擦 擦除 清除"),
    (IconName::FastForward, "快进 前进"),
    (IconName::Film, "胶片 电影 影片"),
    (IconName::Flag, "旗帜 标记 举报 里程碑"),
    (IconName::Flame, "火焰 热门 火 燃烧"),
    (IconName::Gift, "礼物 礼品 奖励"),
    (IconName::GripHorizontal, "拖动 手柄 排序"),
    (IconName::GripVertical, "拖动 手柄 排序"),
    (IconName::HardDrive, "硬盘 磁盘 存储"),
    (IconName::Hash, "井号 编号 话题"),
    (IconName::Headphones, "耳机 收听 音频"),
    (IconName::Hourglass, "沙漏 等待 加载"),
    (IconName::Inbox, "收件箱 收件"),
    (IconName::Indent, "缩进 增加缩进"),
    (IconName::Infinity, "无限 无穷"),
    (IconName::Key, "钥匙 密钥 密码 访问 凭据 环境变量"),
    (IconName::Laptop, "笔记本 电脑 计算机"),
    (IconName::Layers, "图层 堆叠 层级"),
    (IconName::Leaf, "叶子 自然 环保 植物"),
    (IconName::Lightbulb, "灯泡 想法 提示 创意"),
    (IconName::Loader, "加载 加载中 进度"),
    (IconName::LogIn, "登录 进入"),
    (IconName::LogOut, "退出 登出 注销"),
    (IconName::Map, "地图 路线 导航"),
    (IconName::MapPin, "定位 地点 标记 地址"),
    (IconName::MessageCircle, "消息 聊天 评论"),
    (IconName::MessageSquare, "消息 聊天 反馈"),
    (IconName::Mic, "麦克风 话筒 语音"),
    (IconName::MicOff, "静音 麦克风 关闭"),
    (IconName::MinusCircle, "移除 减号 删除"),
    (IconName::Monitor, "显示器 屏幕 桌面"),
    (IconName::Mouse, "鼠标 指针 设备"),
    (IconName::Move, "移动 拖动 平移"),
    (IconName::Music, "音乐 音符 歌曲"),
    (IconName::Navigation, "导航 方向 定位"),
    (IconName::Outdent, "减少缩进 取消缩进"),
    (IconName::Package, "包 软件包 依赖 包裹"),
    (IconName::Palette, "调色板 颜色 主题 绘画"),
    (IconName::Paperclip, "附件 回形针 附加"),
    (IconName::PenTool, "钢笔 矢量 绘制 贝塞尔"),
    (IconName::Percent, "百分号 百分比 折扣"),
    (IconName::Phone, "电话 通话 拨号"),
    (IconName::Pipette, "吸管 取色 颜色选择"),
    (IconName::PlusCircle, "添加 新建 加号"),
    (IconName::Power, "电源 开关 关机"),
    (IconName::Printer, "打印 打印机"),
    (IconName::Receipt, "收据 账单 发票 订单"),
    (IconName::Repeat, "重复 循环"),
    (IconName::Rewind, "快退 倒带"),
    (IconName::Rocket, "火箭 发布 部署 启动"),
    (IconName::RotateCcw, "逆时针 旋转 重置"),
    (IconName::Rss, "订阅 源 资讯"),
    (IconName::Save, "保存 存储 软盘"),
    (IconName::Scissors, "剪切 剪刀"),
    (IconName::Send, "发送 提交 纸飞机"),
    (IconName::Share, "分享 共享"),
    (IconName::Shield, "盾牌 安全 防护"),
    (IconName::ShieldCheck, "安全 已保护 验证"),
    (IconName::ShoppingBag, "购物袋 购物 商店"),
    (IconName::ShoppingCart, "购物车 购买 结账"),
    (IconName::Shuffle, "随机 打乱 随机播放"),
    (IconName::SkipBack, "上一首 上一个 后退"),
    (IconName::SkipForward, "下一首 下一个 跳过"),
    (IconName::Smartphone, "手机 移动 设备"),
    (IconName::Smile, "笑脸 开心 表情 反馈"),
    (IconName::Snowflake, "雪花 寒冷 冬天 冻结"),
    (IconName::Tablet, "平板 设备 屏幕"),
    (IconName::ThumbsDown, "点踩 不喜欢 差评"),
    (IconName::ThumbsUp, "点赞 赞同 好评"),
    (IconName::Timer, "计时器 秒表 倒计时"),
    (IconName::Triangle, "三角形 形状"),
    (IconName::Truck, "卡车 配送 物流 运输"),
    (IconName::Type, "字体 文字 排版"),
    (IconName::Umbrella, "雨伞 防雨 保护 保险"),
    (IconName::Underline, "下划线 文本 格式"),
    (IconName::Unlink, "取消链接 断开"),
    (IconName::Usb, "接口 插头 连接"),
    (IconName::UserCheck, "已验证用户 认证 好友"),
    (IconName::UserMinus, "移除用户 删除用户"),
    (IconName::UserPlus, "添加用户 邀请 新用户"),
    (IconName::Users, "用户组 多人 团队 成员"),
    (IconName::Video, "视频 摄像机 录像"),
    (IconName::Volume, "音量 扬声器 声音"),
    (IconName::VolumeHigh, "音量 大声 扬声器"),
    (IconName::VolumeOff, "静音 音量 关闭"),
    (IconName::Wallet, "钱包 余额 资金"),
    (IconName::Wifi, "无线 网络 信号"),
    (IconName::WifiOff, "断网 离线 无网络"),
    (IconName::Wrench, "扳手 工具 维修 维护"),
    (IconName::Zap, "闪电 电力 快速 能量"),
    (IconName::ZoomIn, "放大 缩放"),
    (IconName::ZoomOut, "缩小 缩放"),
];

/// Category names in Chinese; the English ones come with the icon set.
fn category_zh(category: IconCategory) -> &'static str {
    match category {
        IconCategory::Arrows => "箭头",
        IconCategory::Actions => "操作",
        IconCategory::Status => "状态",
        IconCategory::Files => "文件与文件夹",
        IconCategory::Text => "文字与排版",
        IconCategory::Layout => "布局",
        IconCategory::Media => "媒体",
        IconCategory::Communication => "通讯",
        IconCategory::Devices => "设备",
        IconCategory::Development => "开发",
        IconCategory::Account => "账户与安全",
        IconCategory::Places => "地点",
        IconCategory::Commerce => "商务",
        IconCategory::Time => "时间",
        IconCategory::Nature => "天气与自然",
        IconCategory::Design => "设计",
        IconCategory::Symbols => "形状与符号",
        _ => "其他",
    }
}

pub struct Icons {
    /// Inside a web page: no outer padding beyond room for focus rings.
    pub in_page: bool,
    /// Interface text in Chinese.
    pub chinese: bool,
    query: String,
    size: Option<usize>,
    /// The category shown, or every category.
    category: Option<IconCategory>,
    /// The only category to show, without navigation: a page per category.
    pub only: Option<IconCategory>,
    /// With `only`, the height of the content, for a page that sizes its canvas to it.
    pub height: f32,
    /// The icon whose name was last copied, and when.
    copied: Option<(IconName, f32)>,
}

impl Icons {
    pub fn new() -> Icons {
        Icons {
            in_page: false,
            chinese: false,
            query: String::new(),
            size: Some(2),
            category: None,
            only: None,
            height: 0.0,
            copied: None,
        }
    }

    /// Whether `icon` matches the search query.
    fn matches(&self, icon: IconName) -> bool {
        let query = self.query.trim().to_lowercase();
        if query.is_empty() {
            return true;
        }
        let name = icon.name().to_lowercase();
        let chinese = CHINESE.iter().find(|(i, _)| *i == icon).map_or("", |(_, words)| words);
        let category = icon.category();
        let group = category.name().to_lowercase();
        query.split_whitespace().all(|term| {
            name.contains(term)
                || icon.keywords().iter().any(|word| word.contains(term))
                || chinese.contains(term)
                || group.contains(term)
                || category_zh(category).contains(term)
        })
    }

    fn cell(&mut self, ui: &mut Ui<'_>, icon: IconName, size: f32) {
        let t = ui.theme();
        let name = icon.name();
        let now = ui.elapsed().as_secs_f32();
        let copied = matches!(self.copied, Some((i, at)) if i == icon && now - at < COPIED_FOR);
        let cell = ui
            .column()
            .w_fill()
            .items_center()
            .gap(10)
            .px(8)
            .py(16)
            .rounded_md()
            .hover(|s| s.bg(t.muted));
        let (_, response) = cell.children_with_response(|ui| {
            ui.row().h(32).items_center().children(|ui| {
                if copied {
                    ui.icon(IconName::Check).size(size).text_color(t.success);
                } else {
                    ui.icon(icon).size(size);
                }
            });
            let label = if copied {
                if self.chinese { "已复制" } else { "Copied" }.to_string()
            } else {
                name.to_string()
            };
            ui.text(label).text_sm().muted().truncate();
        });
        if response.hovered() {
            ui.set_cursor(CursorIcon::Pointer);
        }
        if response.clicked() {
            ui.copy_text(format_args!("IconName::{name}"));
            self.copied = Some((icon, now));
        }
        if copied {
            ui.request_repaint();
        }
    }
}

impl App for Icons {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let size = SIZES[self.size.unwrap_or(2).min(SIZES.len() - 1)];
        if let Some(category) = self.only {
            // One category on its own page: no navigation, and as tall as its icons.
            self.category = Some(category);
            let shown = self.shown();
            let page = ui.column().w_fill().p(6).gap(16);
            let (_, page) = page.children_with_response(|ui| {
                self.toolbar(ui, false, false);
                self.results(ui, &shown, size);
            });
            self.height = page.rect().h;
            return;
        }
        // The desktop example has its own category navigation; on the site, the page has it.
        let nav = !self.in_page;
        let wide = ui.window_size().0 >= 720.0;
        let pad = if self.in_page { 6.0 } else { 24.0 };
        ui.row().fill().p(pad).gap(24).children(|ui| {
            if nav && wide {
                self.categories(ui);
            }
            ui.column().w_fill().h_fill().gap(16).children(|ui| {
                self.toolbar(ui, nav, wide);
                let shown = self.shown();
                ui.scroll().fill().children(|ui| self.results(ui, &shown, size));
            });
        });
    }
}

impl Icons {
    /// The icons that match the search, in the chosen category.
    fn shown(&self) -> Vec<IconName> {
        IconName::ALL
            .iter()
            .copied()
            .filter(|&icon| self.matches(icon))
            .filter(|icon| self.category.is_none_or(|c| icon.category() == c))
            .collect()
    }

    /// Every category with the number of icons that match the search.
    fn categories(&mut self, ui: &mut Ui<'_>) {
        let matching: Vec<IconName> =
            IconName::ALL.iter().copied().filter(|&icon| self.matches(icon)).collect();
        let all = if self.chinese { "全部" } else { "All" };
        ui.scroll().w(200).h_fill().children(|ui| {
            ui.column().w_fill().gap(2).children(|ui| {
                ui.sidebar_item(&mut self.category, None, all).badge(matching.len());
                for &category in IconCategory::ALL {
                    let count = matching.iter().filter(|i| i.category() == category).count();
                    let name = self.category_name(category);
                    ui.sidebar_item(&mut self.category, Some(category), name).badge(count);
                }
            });
        });
    }

    /// Search and sizes; on a narrow window with navigation, a category select as well.
    fn toolbar(&mut self, ui: &mut Ui<'_>, nav: bool, wide: bool) {
        let placeholder = if self.chinese {
            "搜索图标"
        } else {
            "Search icons"
        };
        if nav && !wide {
            let all = if self.chinese { "全部" } else { "All" };
            let mut options = vec![(None, all.to_string())];
            options.extend(
                IconCategory::ALL.iter().map(|&c| (Some(c), self.category_name(c).to_string())),
            );
            self.search(ui, placeholder);
            ui.row().w_fill().gap(12).items_center().children(|ui| {
                ui.select(&mut self.category, &options);
                ui.spacer();
                self.sizes(ui);
            });
            return;
        }
        ui.row().w_fill().gap(12).items_center().children(|ui| {
            self.search(ui, placeholder);
            self.sizes(ui);
        });
    }

    /// The icons, grouped by category unless one category is chosen.
    fn results(&mut self, ui: &mut Ui<'_>, shown: &[IconName], size: f32) {
        if shown.is_empty() {
            let title = if self.chinese {
                "没有匹配的图标"
            } else {
                "No matching icons"
            };
            ui.column().w_fill().h(240).children(|ui| {
                ui.empty(title).icon(IconName::Search);
            });
            return;
        }
        ui.column().w_fill().gap(28).pb(8).children(|ui| match self.category {
            Some(category) => ui.key(category, |ui| self.grid(ui, shown, size)),
            None => {
                for &category in IconCategory::ALL {
                    let icons: Vec<IconName> =
                        shown.iter().copied().filter(|icon| icon.category() == category).collect();
                    if !icons.is_empty() {
                        ui.key(category, |ui| self.section(ui, category, &icons, size));
                    }
                }
            }
        });
    }
}

impl Icons {
    fn search(&mut self, ui: &mut Ui<'_>, placeholder: &str) {
        ui.text_input(&mut self.query)
            .placeholder(placeholder)
            .icon(IconName::Search)
            .clearable()
            .w_fill();
    }

    fn sizes(&mut self, ui: &mut Ui<'_>) {
        ui.toggle_group(&mut self.size).children(|group| {
            for (i, size) in SIZES.iter().enumerate() {
                group.item(i, format_args!("{size}"));
            }
        });
    }

    fn category_name(&self, category: IconCategory) -> &'static str {
        if self.chinese {
            category_zh(category)
        } else {
            category.name()
        }
    }

    /// A category's heading above its icons.
    fn section(&mut self, ui: &mut Ui<'_>, category: IconCategory, icons: &[IconName], size: f32) {
        ui.column().w_fill().gap(8).children(|ui| {
            ui.text(self.category_name(category)).text_sm().font_medium().muted();
            self.grid(ui, icons, size);
        });
    }

    fn grid(&mut self, ui: &mut Ui<'_>, icons: &[IconName], size: f32) {
        ui.grid(112).w_fill().gap(4).children(|ui| {
            for &icon in icons {
                ui.key(icon, |ui| self.cell(ui, icon, size));
            }
        });
    }
}
