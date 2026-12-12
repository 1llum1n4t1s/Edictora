# コーディング規約

- コメント・コミットメッセージは **日本語**。コメントは目的・設計意図・制約を多めに書く。
- バージョンは `Cargo.toml` の `[workspace.package] version` に一元化。**更新は /vava 指示時のみ**。
- 依存は最小限（`serde` / `serde_json` / `regex` / `tungstenite`（同期・TLS なし・`handshake` のみ）、テスト専用に `sha2`）。HTTP/TLS crate は使わない（DevTools の確認は localhost への素の HTTP/1.1）。
- **外部への HTTPS（自動更新、画像の原本、CWS API、AMO API）は、crate を足さず WinHTTP を FFI で直接使い、`net/winhttp.rs` に集める**（リダイレクト無効・タイムアウトと全体の期限・Ctrl+C で抜ける・応答の上限・平文は 127.0.0.1 のテストだけ）。要求は GET・DELETE（本文なし）と、メモリ上の本文を 1 回で送る POST・PATCH だけ（ストリーミング・PUT は持たない。GET・DELETE に本文は付けられない）。multipart/form-data は `build_multipart` でメモリ上に組み立てて POST（AMO ではアイコンの PATCH も）の本文にする（境界は呼び出し側が乱数から決め、欄名・ファイル名に引用符・改行を入れさせない）。**ヘッダーと要求の本文は秘密を含みうる**（`Authorization`、OAuth の client secret・refresh token、AMO の JWT）ので、エラー文・ログ・Debug に出さず、`HttpRequest` は Debug を導出しない。秘密を持つ型（`CwsEnv`・`SecretRedactor` など）も Debug を手書きして値を出さない。POST・PATCH・DELETE の通信失敗・時間切れ・中断はサーバーが処理した後かもしれないので、呼び出し側が「結果不明」として扱う。Ctrl+C・レジストリ・ハッシュ（CNG）などは Windows API を直接宣言して使う。
- `AppPaths` は値として注入する。テストは `target/tmp` 配下を根にし、実プロファイル・実設定を解決しない。CLI のテストはブラウザを開く関数に「呼ばれたら panic」を渡す。
- Bun 側のパッケージ管理は Bun（`packageManager: bun@1.4.5`、`bunfig.toml` の `minimumReleaseAge`）。依存は `typescript` だけ。

## 表示言語（9 言語）

- 人が読む文言（CLI の進捗・結果・エラー、差分、ヘルプ）は 9 言語（ja・en・zh-CN・zh-TW・ko・es・fr・de・pt-BR）で、`crates/edictora/src/locales/<タグ>.json` の辞書に持ち、`tr!("キー", 名前 = 値)` / `trs!("キー")`（`i18n.rs`）で参照する。プレースホルダーは `{name}` で全言語同じ集合、辞書に無いキーは英語。
- 表示言語は `EDICTORA_LANGUAGE` → `EDICTORA_LANG`（旧名） → `LC_ALL` → `LC_MESSAGES` → `LANG` → OS の表示言語 → 英語。`cargo test` は `.cargo/config.toml` で `EDICTORA_LANGUAGE=ja` に固定される。
- **人が読む文言を足したら、9 言語の辞書を同時に更新し、整合テスト（`tests/localization.rs`）を通す**。
- AI が読む文言（MCP のツール名・説明・スキーマ・応答とエラー）は英語に統一し辞書を通さない。利用者のデータ・識別子・コマンド・設定キー・外部のエラー原文は訳さない。ログの定型文は日本語のまま。
- **README は英語の `README.md` を正本とし、`README.<タグ>.md`（ja・zh-CN・zh-TW・ko・es・fr・de・pt-BR）を置く。README を変えたら全言語版を同時に直す**。リリースのパッケージに同梱するのは英語の `README.md` だけ。
