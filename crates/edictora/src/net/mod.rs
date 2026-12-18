//! 外部との通信（HTTP/TLS crate は使わず、Windows の WinHTTP を FFI で直接使う）。
//!
//! - [`winhttp`] — 自動更新・掲載画像の原本の取得・CWS API・AMO API が使う、最小限の HTTP クライアント
//!   （GET・POST・PATCH・DELETE。本文はメモリ上のものを 1 回で送る）。
//!   リダイレクト無効・操作ごとのタイムアウトと全体の期限・Ctrl+C で抜ける・
//!   平文は 127.0.0.1（テストの偽サーバー）だけ、という性質をここで一括して守る。

pub mod winhttp;
