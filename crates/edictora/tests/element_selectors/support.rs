//! 要素の選び方のテストの共通補助（`tests/element_selectors/` の中だけで使う）

use edictora::Error;
use edictora::dashboard::selectors::ElementInfo;

/// タグだけを決めた要素（残りは既定値）
pub fn el(index: i32) -> ElementInfo {
    ElementInfo {
        index,
        tag: "div".to_string(),
        ..ElementInfo::default()
    }
}

/// 要素の一部を差し替える（テストの入力を 1 行で読めるようにする）
pub trait With {
    fn text(self, t: &str) -> Self;
    fn label(self, l: &str) -> Self;
    fn tag(self, t: &str) -> Self;
    fn ty(self, t: &str) -> Self;
    fn disabled(self) -> Self;
    fn read_only(self) -> Self;
}

impl With for ElementInfo {
    fn text(mut self, t: &str) -> Self {
        self.text = t.to_string();
        self
    }
    fn label(mut self, l: &str) -> Self {
        self.label = l.to_string();
        self
    }
    fn tag(mut self, t: &str) -> Self {
        self.tag = t.to_string();
        self
    }
    fn ty(mut self, t: &str) -> Self {
        self.r#type = t.to_string();
        self
    }
    fn disabled(mut self) -> Self {
        self.disabled = true;
        self
    }
    fn read_only(mut self) -> Self {
        self.read_only = true;
        self
    }
}

/// 利用者に見える文言をそのまま比べるための `Dashboard` エラー
pub fn dashboard(message: &str) -> Error {
    Error::Dashboard(message.to_string())
}

/// 書き込みを止めたときの `WriteBlocked` エラー
pub fn write_blocked(message: &str) -> Error {
    Error::WriteBlocked(message.to_string())
}
