//! 接龙话题识别：按引用关系把回复聚合到根消息，供话题面板只读展示。

#[cfg(test)]
#[path = "tests/topic.rs"]
mod tests;
mod view;

pub use view::{entry, show};

use std::collections::{HashMap, HashSet};

use crate::model::Message;

/// 至少两条回复指向同一根消息，才算一个可浏览的话题。
pub const MIN_REPLIES: usize = 2;

/// 一条接龙话题：根消息加上所有最终指向它的回复。
pub struct Topic {
    /// 根消息的本地行键；链路断在未加载的消息上时为 `None`。
    pub root: Option<u64>,
    /// 根消息的协议 id；根未加载时用它标识被引用的消息。
    pub root_remote: String,
    /// 回复的本地行键，按会话中的时间顺序排列。
    pub replies: Vec<u64>,
    /// 根作者与回复者去重后的人数。
    pub participants: usize,
    /// 最后一条回复的时间戳（毫秒），用于排序。
    pub last_ms: i64,
}

/// 引用链的终点：已加载的根消息，或已不在本地的协议 id。
#[derive(Clone, PartialEq, Eq, Hash)]
enum Root {
    Local(usize),
    Missing(String),
}

/// 按引用链聚合话题：直接引用与间接引用都归到同一条链的根。
///
/// 引用目标不在已加载消息里时，以被引用的协议 id 作为未知根，
/// 这样断掉的接龙仍能在面板里看到。
#[must_use]
pub fn collect(messages: &[Message]) -> Vec<Topic> {
    let mut by_remote: HashMap<&str, usize> = HashMap::new();
    for (index, message) in messages.iter().enumerate() {
        if !message.remote_id.is_empty() {
            by_remote.insert(message.remote_id.as_str(), index);
        }
    }
    let mut roots: Vec<Option<Root>> = vec![None; messages.len()];
    for index in 0..messages.len() {
        resolve(index, messages, &by_remote, &mut roots);
    }
    let mut groups: HashMap<Root, Vec<usize>> = HashMap::new();
    for (index, message) in messages.iter().enumerate() {
        if message.quote_id.as_deref().is_none_or(str::is_empty) {
            continue;
        }
        let Some(root) = &roots[index] else {
            continue;
        };
        // 异常的自引用环把它自己当根，不把自己列成自己的回复。
        if *root == Root::Local(index) {
            continue;
        }
        groups.entry(root.clone()).or_default().push(index);
    }
    let mut topics: Vec<Topic> = groups
        .into_iter()
        .filter(|(_, replies)| replies.len() >= MIN_REPLIES)
        .map(|(root, mut replies)| topic(messages, root, &mut replies))
        .collect();
    topics.sort_by(|a, b| {
        b.last_ms
            .cmp(&a.last_ms)
            .then_with(|| a.root_remote.cmp(&b.root_remote))
    });
    topics
}

/// 回溯一条消息的引用链；查到过的结果写回 `roots`，整页只回溯一次。
fn resolve(
    index: usize,
    messages: &[Message],
    by_remote: &HashMap<&str, usize>,
    roots: &mut [Option<Root>],
) -> Root {
    if let Some(root) = &roots[index] {
        return root.clone();
    }
    // 先把自己记为根：自引用环会停在这里，不会无限回溯。
    roots[index] = Some(Root::Local(index));
    let Some(quoted) = messages[index]
        .quote_id
        .as_deref()
        .filter(|id| !id.is_empty())
    else {
        return Root::Local(index);
    };
    let root = match by_remote.get(quoted) {
        Some(&parent) if parent != index => resolve(parent, messages, by_remote, roots),
        _ => Root::Missing(quoted.to_owned()),
    };
    roots[index] = Some(root.clone());
    root
}

fn topic(messages: &[Message], root: Root, replies: &mut [usize]) -> Topic {
    replies.sort_by_key(|&index| (messages[index].timestamp_ms, messages[index].id));
    let (root_index, root_remote) = match root {
        Root::Local(index) => (Some(index), messages[index].remote_id.clone()),
        Root::Missing(id) => (None, id),
    };
    Topic {
        root: root_index.map(|index| messages[index].id),
        root_remote,
        replies: replies.iter().map(|&index| messages[index].id).collect(),
        participants: participants(messages, root_index, replies),
        last_ms: replies
            .last()
            .map_or(0, |&index| messages[index].timestamp_ms),
    }
}

/// 参与人数按发言人身份去重；协议 id 缺失时退回昵称，避免把同一人算两次。
fn participants(messages: &[Message], root: Option<usize>, replies: &[usize]) -> usize {
    #[derive(PartialEq, Eq, Hash)]
    enum Person {
        Id(i64),
        Name(String),
    }

    let mut people: HashSet<Person> = HashSet::new();
    for index in root.into_iter().chain(replies.iter().copied()) {
        let message = &messages[index];
        if message.system || message.hidden {
            continue;
        }
        if message.sender_id > 0 {
            people.insert(Person::Id(message.sender_id));
        } else if !message.author.is_empty() {
            people.insert(Person::Name(message.author.clone()));
        }
    }
    people.len()
}
