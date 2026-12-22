//! 只保留虚构的会话和随包插画。所有消息（包括文件分享）都不依赖外部资源。

use crate::app::demo::{ARCHIVE, DEVELOPMENT, LIN_ZHI, RESERVE, WALK};
use crate::model::{Message, Picture, Room};

type Person = (&'static str, u32);
const ME: Person = ("我", crate::model::ACCENT_SELF);
const ZHI: Person = ("林栀", 0xD47C54);
const SHAN: Person = ("远山", 0x318683);
const YU: Person = ("小雨", 0x9562B2);
const AN: Person = ("陈安", 0x4A79BE);
const YAO: Person = ("阿遥", 0xCC627C);
const FAN: Person = ("许帆", 0x467F8A);
const SONG: Person = ("松子", 0x559764);
const CITY: &[u8] = include_bytes!("city.png");
const SUMMIT: &[u8] = include_bytes!("summit.png");
pub const LAKE: &[u8] = include_bytes!("lake.png");
pub const COVER_ID: &str = "demo:postcard";

fn initials(name: &str) -> String {
    name.chars().take(1).collect()
}

fn say((name, color): Person, text: impl Into<String>) -> Message {
    Message {
        sender_id: 10001
            + [ME, ZHI, SHAN, YU, AN, YAO, FAN, SONG]
                .iter()
                .position(|p| p.0 == name)
                .unwrap_or(8) as i64,
        author: name.into(),
        avatar: initials(name),
        color,
        text: text.into(),
        mine: name == ME.0,
        ..Message::default()
    }
}

fn picture(who: Person, caption: &str, bytes: &[u8]) -> Message {
    Message {
        images: vec![Picture::local(bytes)],
        ..say(who, caption)
    }
}

fn quote(who: Person, source: &str, text: &str) -> Message {
    let author = source.split_once('：').map(|(author, _)| author);
    Message {
        // `quote` 保持合并格式供纯文本展示与复制；卡片只用 quote_author 拆出作者行。
        quote: Some(source.into()),
        quote_author: author.map(str::to_owned),
        ..say(who, text)
    }
}

fn share(who: Person, file: &str, text: &str) -> Message {
    Message {
        file: Some(file.into()),
        ..say(who, text)
    }
}

fn group(id: i64, name: &str, color: u32, subtitle: &str, messages: Vec<Message>) -> Room {
    Room {
        id,
        name: name.into(),
        avatar: initials(name),
        color,
        subtitle: subtitle.into(),
        group: true,
        messages,
        ..Room::default()
    }
}

fn direct(id: i64, (name, color): Person, messages: Vec<Message>) -> Room {
    Room {
        id,
        name: name.into(),
        avatar: initials(name),
        color,
        subtitle: "好友".into(),
        messages,
        ..Room::default()
    }
}

pub fn rooms() -> Vec<Room> {
    vec![
        Room {
            pinned: true,
            ..group(
                WALK,
                "周末散步社",
                0x337F84,
                "5 位成员 · 城市漫步与摄影",
                vec![
                    say(AN, "上周咱们拍的那组桥，洗出来了没？"),
                    picture(ZHI, "底片还在店里，我先照着手机那张画了一版。", CITY),
                    say(
                        ME,
                        "好喜欢桥头这盏灯！要不要把最近走过的几条路做成一套小卡片？",
                    ),
                    say(YU, "我想要！背面留一块空白，还能寄给朋友。"),
                    say(SHAN, "那我来画地图，正好手上有张旧城区的底图。"),
                    say(ZHI, "还差一张湖边的。周六再走一趟？"),
                    say(AN, "下午三点半怎么样？不用赶早，还能看日落。"),
                    say(ME, "可以！我带上次借的那支长焦。"),
                    say(
                        SHAN,
                        "我看了下路线，北门那段木栈道还在修。\n从南门进去，沿着湖一直走到白塔，再坐末班船回来，差不多四公里。",
                    ),
                    quote(
                        YU,
                        "远山：从南门进去，沿着湖一直走到白塔",
                        "那就在南门的咖啡车旁边碰头吧 ☕",
                    ),
                    Message {
                        remote_id: COVER_ID.into(),
                        ..say(ZHI, "湖边这张我也画完了，给你们看看。")
                    },
                    say(ME, "这张的颜色真好，连水里的碎光都画出来了。"),
                    Message {
                        images: [CITY, LAKE, SUMMIT].map(Picture::local).into(),
                        ..say(ZHI, "桥、湖和远山，三张排在一起，哪张做封面？")
                    },
                ],
            )
        },
        Room {
            pinned: true,
            unread: 2,
            ..group(
                DEVELOPMENT,
                "白描开发组",
                0x5864BF,
                "4 位成员 · 独立开发",
                vec![
                    say(
                        FAN,
                        "Windows 上切回中文输入法，打完拼音按回车，偶尔会把没选完的字发出去。",
                    ),
                    say(AN, "是选词的时候，还是候选框刚消失的时候？"),
                    say(
                        FAN,
                        "刚消失的时候。复现步骤写在下面了：\n1. 先打 baimiao，不选词\n2. 按 Enter 确认英文\n3. 再按一次 Enter 才应该发送",
                    ),
                    say(ME, "找到了，确认候选和发送在同一帧里都吃到了按键。"),
                    quote(
                        YAO,
                        "许帆：再按一次 Enter 才应该发送",
                        "我来补一个回归用例。Shift + Enter 换行也一起验一下。",
                    ),
                    share(
                        AN,
                        "键盘交互草案.md",
                        "刚更新了快捷键表，帮我看看有没有漏的。",
                    ),
                    say(
                        ME,
                        "可以。字体回退我再查一下，参考 https://www.unicode.org/reports/tr14/ 里的断行规则。",
                    ),
                    say(
                        YAO,
                        "混排这条也试试：白描 v0.8 · Rust + CPUI，输入法候选框不能挡住光标。",
                    ),
                    say(FAN, "刚在小屏笔记本上跑了一遍，中文输入和换行都正常了 👍"),
                    say(AN, "转发 Demo：点下面的卡片看图文排版、嵌套引用和不可用对照。打开「输入体验验收」的内层后，可回这里右键「来源撤回对照」。"),
                ]
                .into_iter()
                .chain(super::forward::messages())
                .collect(),
            )
        },
        Room {
            unread: 1,
            ..direct(
                LIN_ZHI,
                ZHI,
                vec![
                    say(ZHI, "上回你说要的那张竖图，我又改了一版。"),
                    picture(ZHI, "", SUMMIT),
                    say(ME, "这只小船之前有吗？"),
                    say(ZHI, "新加的。不然总觉得湖面少了点什么。"),
                    say(ZHI, "你觉得拿它做书签会不会太宽了？"),
                ],
            )
        },
        Room {
            muted: true,
            unread: 16,
            ..group(
                ARCHIVE,
                "街巷观察站",
                0x4975A6,
                "城市影像档案 · 万条历史",
                (RESERVE..RESERVE + 10_000).map(album).collect(),
            )
        },
        direct(
            5,
            AN,
            vec![
                say(AN, "楼下那家面馆又开了。"),
                say(ME, "还是原来的老板吗？好久没吃到他家的葱油拌面了。"),
                say(AN, "是的！他还问我们最近怎么都不去了。"),
                say(ME, "明天中午去吧，我下楼的时候喊你。"),
            ],
        ),
        Room {
            unread: 3,
            ..group(
                6,
                "山茶读书会",
                0xAB8048,
                "12 位成员 · 每月一本书",
                vec![
                    say(SONG, "这周读到哪儿来着？"),
                    say(ME, "第三章，写老街上那家照相馆的。"),
                    say(YAO, "最喜欢那句「后来，来照相的人也成了街景的一部分」。"),
                    say(SONG, "我家还留着一张在那种老布景前拍的全家福。"),
                    say(YAO, "下次聚会每个人带一张老照片来，好不好？"),
                ],
            )
        },
        direct(
            7,
            FAN,
            vec![
                say(FAN, "文档里提到的所有权那节在哪儿？"),
                say(
                    ME,
                    "看这里：https://doc.rust-lang.org/book/ch04-00-understanding-ownership.html",
                ),
                say(FAN, "看到了，原来 String 在这里已经 move 走了。"),
            ],
        ),
        Room {
            muted: true,
            unread: 5,
            ..group(
                8,
                "天台小菜园",
                0x47885A,
                "8 位成员 · 浇水轮值",
                vec![
                    say(ME, "薄荷好像又长出一盆来了。"),
                    say(YU, "别让它和罗勒住一起，很快就会霸占整个花盆。"),
                    say(SONG, "那我拿个大点的陶盆上来。"),
                    say(AN, "还有土吗？"),
                    say(YU, "有，架子下面那袋就是。"),
                    say(SONG, "明早我去浇水，顺手把薄荷分了。"),
                ],
            )
        },
        direct(
            9,
            YAO,
            vec![
                say(YAO, "周五那场电影还去吗？"),
                say(ME, "去！要不坐后面一点，我看字幕不累。"),
                say(YAO, "订好啦，七排靠走道。"),
            ],
        ),
        direct(
            10,
            SHAN,
            vec![
                say(SHAN, "你那本地图还在手边吗？"),
                say(ME, "在，周末带给你。"),
                say(SHAN, "太好了，我想对照一下旧码头的位置。"),
            ],
        ),
        super::chat::room(),
    ]
}

// 每八条是一段完整的外拍讨论。地点、光线和构图按不同周期组合，避免循环播放同一页。
pub fn album(index: u64) -> Message {
    let scene = (index / 8) as usize;
    let sites = [
        "北堤",
        "南门码头",
        "河西老街",
        "枫桥",
        "西山脚下",
        "旧车站",
        "湖心岛",
        "风铃巷",
        "石拱桥",
        "白塔",
        "滨江公园",
        "钟楼",
        "长堤",
    ];
    let subjects = [
        "路灯",
        "长椅",
        "小摊",
        "红砖墙",
        "屋檐",
        "木栅栏",
        "自行车",
        "指路牌",
        "报刊亭",
        "老树",
        "电话亭",
    ];
    let times = ["傍晚", "清晨", "雨后", "午后", "日落前", "起雾时", "天黑前"];
    let site = sites[scene % sites.len()];
    let subject = subjects[scene % subjects.len()];
    let time = times[scene % times.len()];
    match index % 8 {
        0 => say(
            SHAN,
            format!("有人拍过{time}的{site}吗？想找个不太一样的角度。"),
        ),
        1 if scene.is_multiple_of(17) => picture(
            ZHI,
            "我翻到了之前做的色稿，可以参考下配色。",
            [CITY, SUMMIT, LAKE][scene % 3],
        ),
        1 => say(
            ZHI,
            format!("上次经过{site}，印象最深的是拐角那边的{subject}。"),
        ),
        2 if scene.is_multiple_of(3) => say(
            YU,
            format!(
                "这地方我熟！从公交站往前走，第二个路口向左转，能看到{subject}。\n\n别急着过马路，站在对面等一等。等车流空下来，正好能看见巷子深处来来往往的人。"
            ),
        ),
        2 => say(AN, format!("我有一张{subject}的特写，要不要看看？")),
        3 if scene.is_multiple_of(5) => share(
            FAN,
            &format!("{site}取景笔记.pdf"),
            "机位和焦段都记在这里了。",
        ),
        3 => quote(
            ME,
            &format!("远山：有人拍过{time}的{site}吗？"),
            "我晚点翻翻相册。",
        ),
        4 => say(
            SHAN,
            [
                "太好了，谢谢！",
                "不急，慢慢找。",
                "先记下来，下次去试试。",
                "好呀 📷",
            ][scene % 4],
        ),
        5 if scene.is_multiple_of(4) => say(
            YAO,
            format!(
                "{site}这组我想做成黑白的，保留一点胶片颗粒。\n你们觉得 35 mm 还是 50 mm 更合适？"
            ),
        ),
        5 => say(YAO, format!("想把{subject}也框进来，拍张带环境的人像。")),
        6 => say(
            ME,
            [
                "试试 35 mm，退两步把街景带进去。",
                "我想看横构图的效果。",
                "下次借你我的定焦镜头吧。",
                "先别裁太紧，右边留点空。",
                "想法不错，等你的成片！",
            ][scene % 5],
        ),
        _ => say(YAO, format!("好，这周就去{site}试试。")),
    }
}

// 普通会话只前插一段更早的对话，不把群聊作者带进私聊。
pub fn conversation(room: &Room) -> Vec<Message> {
    let (person, question, answer, thanks) = match room.id {
        WALK => (
            SHAN,
            "上次散步的路线你还留着吗？",
            "留着呢，从白塔到老桥的那一段吧？",
            "对，我想重走一次。",
        ),
        DEVELOPMENT => (
            FAN,
            "有人方便看下键盘事件吗？",
            "我在，哪个平台？",
            "我去找台 Windows 机器试一下。",
        ),
        LIN_ZHI => (
            ZHI,
            "你喜欢横版还是竖版？",
            "竖版！我正好缺一张书签。",
            "那我把上下再留点空。",
        ),
        5 => (
            AN,
            "明天带饭吗？",
            "不带了，出去吃点热的吧。",
            "行，我看看附近有什么。",
        ),
        6 => (
            SONG,
            "借来的书可以多留一周吗？",
            "可以呀，读完带来就好。",
            "好，谢谢！",
        ),
        7 => (
            FAN,
            "你当时是怎么学 Rust 的？",
            "先跟着官方教程写了一遍。",
            "我也去找找看。",
        ),
        8 => (
            YU,
            "上周种的生菜发芽了吗？",
            "长了两片小叶子，挤在一起特别可爱。",
            "再长两天就可以分盆了。",
        ),
        9 => (
            YAO,
            "周五几点下班？",
            "六点，在车站碰头？",
            "好，到时候见。",
        ),
        _ => (
            SHAN,
            "最近在看一本讲老街的书。",
            "有插图吗？",
            "有几幅手绘地图，但看着和现在很不一样。",
        ),
    };
    vec![say(person, question), say(ME, answer), say(person, thanks)]
}

pub fn follow_up(room: &Room, id: u64) -> Message {
    let (person, lines) = match room.id {
        WALK => (
            YU,
            [
                "周六预报是晴天，应该能看见晚霞。",
                "咖啡车旁边有长椅，先到的可以坐着等。",
                "我带一壶热茶，大家记得拿杯子呀。",
                "白塔那边的银杏也黄啦！",
            ],
        ),
        DEVELOPMENT => (
            AN,
            [
                "窄窗口下换行正常。",
                "我再确认一下深色主题的对比度。",
                "刚测了粘贴图片，预览也没问题。",
                "可以麻烦你帮我看一眼快捷键说明吗？",
            ],
        ),
        LIN_ZHI => (
            ZHI,
            [
                "印刷店说可以先打一张样。",
                "要不要试试带一点纹理的纸？",
                "我把背面也排好了。",
                "我给你留一套吧！",
            ],
        ),
        ARCHIVE => (
            SHAN,
            [
                "老桥下面新开了一家冲印店。",
                "天快晴了，去河边看看？",
                "刚整理完上次外拍的底片。",
                "湖面有一层薄雾，特别漂亮。",
            ],
        ),
        5 => (
            AN,
            [
                "我们早点去吧，怕排队。",
                "他家现在也有小份的了。",
                "听说新加了牛肉面。",
                "我先去占个位子。",
            ],
        ),
        6 => (
            SONG,
            [
                "书店给我们留了靠窗的长桌。",
                "讨论提纲我又补了两条。",
                "我带了几张旧照片。",
                "下本书想读什么？",
            ],
        ),
        7 => (
            FAN,
            [
                "刚才那个例子跑通了！",
                "原来这里可以直接借用。",
                "我又看了一遍文档。",
                "等我整理好笔记发你。",
            ],
        ),
        8 => (
            YU,
            [
                "小番茄开花了！",
                "今天风大，花盆往里挪一点吧。",
                "有谁想要薄荷吗？",
                "浇水壶我放回原处了。",
            ],
        ),
        9 => (
            YAO,
            [
                "门口见吧。",
                "我想先去买杯喝的。",
                "散场还能赶上末班车。",
                "记得带件外套，影厅有点冷。",
            ],
        ),
        _ => (
            SHAN,
            [
                "地图上的地名还挺有意思。",
                "我找到了码头以前的照片。",
                "老街那家书店还在吗？",
                "周末想过去走一趟。",
            ],
        ),
    };
    say(person, lines[id as usize % lines.len()])
}
