//! 群成员 @ 搜索：与 Electron SearchInput / pinyin-match 保持相同的匹配语义。
//!
//! 名称按小写去重音文本直接匹配，同时支持完整拼音、首字母缩写、最后一个音节的任意前缀、
//! 多音字以及 u/v 写法；QQ 号按包含匹配。拼音字符表和音节表取自 pinyin-match 简体词典。
//!
//! 拼音切分使用有界动态规划，不再枚举全部音节组合，长查询只退回首字母匹配。

use std::collections::HashMap;
use std::sync::OnceLock;
use unicode_normalization::UnicodeNormalization;

const MAX_SYLLABLE_QUERY_BYTES: usize = 64;

const SYLLABLES: &[&str] = &[
    "a", "e", "ai", "ei", "xi", "yi", "an", "han", "ang", "ao", "wa", "yu", "yv", "niu", "o", "ba",
    "pa", "pi", "bi", "bai", "bo", "bei", "ban", "pan", "bin", "bang", "pang", "beng", "bao", "bu",
    "pu", "mian", "po", "fan", "fu", "ben", "feng", "bian", "pian", "zhen", "biao", "piao", "huo",
    "bie", "min", "fen", "bing", "geng", "fang", "xian", "fou", "ca", "cha", "cai", "can", "shen",
    "cen", "san", "cang", "zang", "chen", "cao", "ce", "ze", "zhai", "dao", "ceng", "zha", "chai",
    "ci", "zi", "cuo", "chan", "shan", "zhan", "xin", "lian", "chang", "zhang", "chao", "zhao",
    "zhou", "che", "ju", "jv", "cheng", "rong", "sheng", "deng", "zhi", "zheng", "tang", "chi",
    "shi", "qi", "chuai", "tuo", "duo", "xue", "xve", "chong", "chou", "qiu", "xiu", "chu", "tuan",
    "zhui", "chuan", "zhuan", "yuan", "yvan", "cuan", "chuang", "zhuang", "chui", "chun", "zhun",
    "cu", "dun", "qu", "qv", "xu", "xv", "chuo", "zu", "ji", "cong", "zong", "cou", "cui", "wei",
    "cun", "zuo", "zuan", "da", "dai", "tai", "ta", "dan", "lu", "tan", "ren", "jie", "yan",
    "dang", "tao", "tiao", "te", "de", "dei", "di", "ti", "tui", "you", "dian", "tian", "zhu",
    "nian", "diao", "yao", "die", "she", "ye", "xie", "zhe", "ding", "diu", "ting", "dong", "tong",
    "zhong", "dou", "du", "duan", "dui", "rui", "yue", "yve", "tun", "hui", "wu", "ya", "he", "wo",
    "en", "n", "er", "fa", "quan", "fei", "pei", "ping", "fo", "hu", "ga", "ge", "ha", "xia",
    "gai", "hai", "gan", "gang", "jiang", "hang", "gong", "hong", "guang", "qiong", "gao", "hao",
    "li", "jia", "luo", "ke", "qia", "gei", "gen", "hen", "gou", "kou", "gu", "pai", "gua", "tou",
    "guai", "kuai", "guan", "wan", "ne", "gui", "jun", "jvn", "jiong", "jue", "jve", "gun", "hun",
    "guo", "hei", "kan", "heng", "mo", "peng", "hou", "hua", "huai", "huan", "xun", "huang", "nai",
    "luan", "qie", "jian", "nan", "qian", "qiang", "xiang", "jiao", "zhuo", "qiao", "xiao", "si",
    "kai", "jin", "qin", "jing", "ying", "jiu", "zui", "juan", "jvan", "suan", "yun", "yvn", "qun",
    "qvn", "ka", "kang", "keng", "kao", "ken", "yin", "kong", "ku", "kua", "kui", "kuan", "kuang",
    "que", "qve", "kun", "kuo", "la", "lai", "lan", "lin", "lang", "liang", "lao", "mu", "le",
    "lei", "sui", "lie", "leng", "ling", "lia", "liao", "liu", "lun", "lv", "lü", "lou", "mao",
    "long", "nong", "shuang", "shu", "shuai", "lve", "lue", "lüe", "ma", "me", "mai", "man", "mi",
    "men", "mang", "meng", "miao", "mou", "miu", "mei", "wen", "mie", "ming", "na", "nei", "nuo",
    "ruo", "nang", "nao", "ni", "nen", "neng", "nin", "niao", "nie", "niang", "ning", "nu", "nv",
    "nü", "ru", "nuan", "nve", "nue", "nüe", "re", "ou", "pao", "pou", "pen", "pie", "pin", "se",
    "qing", "zan", "shao", "sao", "sha", "xuan", "xvan", "ran", "rang", "rao", "reng", "ri", "rou",
    "ruan", "run", "sa", "suo", "sai", "shui", "sang", "sen", "seng", "shai", "shang", "xing",
    "shou", "shuo", "su", "shua", "shuan", "shun", "song", "sou", "sun", "teng", "tie", "tu",
    "wai", "wang", "weng", "zhua", "yang", "xiong", "yo", "yong", "za", "zai", "zao", "zei", "zen",
    "zeng", "zhei", "zou", "zhuai", "zun", "dia", "nou",
];

const DICT_TEXT: &str = include_str!("pinyin_match_dict.txt");

fn dict() -> &'static HashMap<char, &'static str> {
    static MAP: OnceLock<HashMap<char, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| {
        DICT_TEXT
            .lines()
            .filter(|line| !line.starts_with('#') && !line.is_empty())
            .filter_map(|line| {
                let (code, readings) = line.split_once('\t')?;
                let ch = char::from_u32(u32::from_str_radix(code, 16).ok()?)?;
                Some((ch, readings))
            })
            .collect()
    })
}

fn readings(ch: char) -> Option<&'static str> {
    dict().get(&ch).copied()
}

fn strip_combining(input: &str) -> String {
    input
        .nfd()
        .filter(|c| !('\u{0300}'..='\u{036f}').contains(c))
        .collect()
}

fn normalize_target(input: &str) -> String {
    strip_combining(&input.to_lowercase())
}

fn normalized_key(input: &str) -> String {
    let lowered: String = input
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    let replaced = if ["lü", "lüe", "nü", "nüe"]
        .iter()
        .any(|v| lowered.contains(v))
    {
        lowered.replacen('ü', "v", 1)
    } else {
        lowered
    };
    strip_combining(&replaced)
}

/// 单次查询的归一化结果与预先算好的合法音节前缀跳转。
#[derive(Debug, Default)]
pub struct MentionQuery {
    raw: String,
    key: String,
    key_chars: Vec<char>,
    syllable_steps: Vec<Vec<(usize, &'static str)>>,
    last_syllable_prefix: Vec<bool>,
}

impl MentionQuery {
    pub fn new(input: &str) -> Self {
        let raw = input.to_owned();
        let key = normalized_key(input);
        let key_chars: Vec<char> = key.chars().collect();
        let mut syllable_steps = Vec::new();
        let mut last_syllable_prefix = Vec::new();
        if key.is_ascii() && key.len() <= MAX_SYLLABLE_QUERY_BYTES {
            let bytes = key.as_bytes();
            syllable_steps = (0..bytes.len())
                .map(|pos| {
                    let mut steps = Vec::new();
                    for &syllable in SYLLABLES {
                        let length = syllable.len();
                        if pos + length < bytes.len()
                            && bytes[pos..].starts_with(syllable.as_bytes())
                        {
                            steps.push((pos + length, syllable));
                        }
                    }
                    steps
                })
                .collect();
            last_syllable_prefix = (0..bytes.len())
                .map(|pos| {
                    let piece = &key[pos..];
                    SYLLABLES.iter().any(|syllable| syllable.starts_with(piece))
                })
                .collect();
        }
        Self {
            raw,
            key,
            key_chars,
            syllable_steps,
            last_syllable_prefix,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.raw.is_empty()
    }

    /// 与 Electron 的 `name.includes(q) || id.includes(q) || PinyinMatch.match(name, q)` 对齐。
    pub fn matches(&self, name: &str, id: &str) -> bool {
        if self.is_empty() {
            return true;
        }
        if name.contains(&self.raw) || id.contains(&self.raw) {
            return true;
        }
        let input = normalize_target(name);
        if !self.key.is_empty() && input.contains(&self.key) {
            return true;
        }
        let target: Vec<char> = input.chars().filter(|&c| c != ' ').collect();
        if self.literal_match(&target) {
            return true;
        }
        self.pinyin_match(&target)
    }

    /// 原文匹配时跳过目标中的空白字符（pinyin-match 的 noPyIndex 路径）。
    fn literal_match(&self, target: &[char]) -> bool {
        if self.key_chars.is_empty() {
            return true;
        }
        if self.key_chars.len() > target.len() {
            return false;
        }
        target
            .windows(self.key_chars.len())
            .any(|window| window == self.key_chars.as_slice())
    }

    fn pinyin_match(&self, target: &[char]) -> bool {
        if self.key.is_empty() {
            return false;
        }
        let key = self.key.as_bytes();
        let mut states = [0_u128; MAX_SYLLABLE_QUERY_BYTES + 1];
        for start in 0..target.len() {
            let slice = &target[start..];
            // 首字母缩写/逐字符前缀：允许每个目标字匹配查询的一个字符（含表情等原文字符）。
            if self.key_chars.len() <= slice.len()
                && self.key_chars.iter().enumerate().all(|(i, &query)| {
                    let mut buf = [0_u8; 4];
                    char_prefix_matches(slice[i], query.encode_utf8(&mut buf))
                })
            {
                return true;
            }
            if self.key.is_ascii()
                && !self.syllable_steps.is_empty()
                && self.segmentation_matches(slice, key, &mut states)
            {
                return true;
            }
        }
        false
    }

    /// 中间音节必须完整出现在音节表中，最后一个音节允许是任意前缀。
    fn segmentation_matches(
        &self,
        target: &[char],
        key: &[u8],
        states: &mut [u128; MAX_SYLLABLE_QUERY_BYTES + 1],
    ) -> bool {
        let len = key.len();
        // states[pos] 的 bit offset 表示：消耗 key[..pos] 且占用 offset 个目标字可达。
        states[..=len].fill(0);
        states[0] = 1;
        for pos in 0..len {
            let mut bits = states[pos];
            while bits != 0 {
                let offset = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let Some(&ch) = target.get(offset) else {
                    continue;
                };
                if self.last_syllable_prefix[pos] {
                    let token = std::str::from_utf8(&key[pos..]).expect("ASCII query");
                    if char_prefix_matches(ch, token) {
                        return true;
                    }
                }
                for &(next, syllable) in &self.syllable_steps[pos] {
                    if char_exact_matches(ch, syllable) {
                        states[next] |= 1_u128 << (offset + 1);
                    }
                }
            }
        }
        false
    }
}

fn char_prefix_matches(ch: char, token: &str) -> bool {
    if let Some(readings) = readings(ch) {
        readings
            .split_ascii_whitespace()
            .any(|reading| reading.starts_with(token))
    } else {
        let mut buf = [0_u8; 4];
        ch.encode_utf8(&mut buf).starts_with(token)
    }
}

fn char_exact_matches(ch: char, syllable: &str) -> bool {
    if let Some(readings) = readings(ch) {
        readings
            .split_ascii_whitespace()
            .any(|reading| reading == syllable)
    } else {
        let mut buf = [0_u8; 4];
        ch.encode_utf8(&mut buf) == syllable
    }
}
