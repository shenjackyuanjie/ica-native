//! 在编译时检查每条文案都有五种译文。直接跟随当前窗口的 Locale，
//! 不再维护另一份全局语言状态。

use cpui::{Locale, Ui};

macro_rules! translations {
    ($($key:ident: [$cn:literal, $tw:literal, $en:literal, $ja:literal, $ko:literal $(,)?]),* $(,)?) => {
        #[allow(dead_code)]
        pub struct Text {
            $(pub $key: &'static str,)*
        }

        static SIMPLIFIED: Text = Text { $($key: $cn,)* };
        static TRADITIONAL: Text = Text { $($key: $tw,)* };
        static ENGLISH: Text = Text { $($key: $en,)* };
        static JAPANESE: Text = Text { $($key: $ja,)* };
        static KOREAN: Text = Text { $($key: $ko,)* };
    };
}

include!("catalog.rs");

impl Text {
    pub fn message_count(&self, count: usize) -> String {
        let suffix = if count == 1 {
            self.new_message
        } else {
            self.new_messages
        };
        format!("{count} {suffix}")
    }

    pub fn member_count(&self, count: usize) -> String {
        format!("{count} {}", self.room_members)
    }
}

pub fn text(ui: &Ui<'_>) -> &'static Text {
    let locale = ui.locale();
    if locale == Locale::en() {
        &ENGLISH
    } else if locale == Locale::zh_tw() {
        &TRADITIONAL
    } else if locale == Locale::ja() {
        &JAPANESE
    } else if locale == Locale::ko() {
        &KOREAN
    } else {
        &SIMPLIFIED
    }
}
