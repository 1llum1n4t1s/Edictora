# AMO の `description`・`privacy_policy` の平文変換（`amo/plain_body.rs`）

設計の全体は [AMO API](../design/amo-api.md)。

AMO はこの 2 欄を Markdown として解釈し、読み出しでは URL を `<a href="https://prod.outgoing.prod.webservices.mozgcp.net/v1/<64 桁の 16 進>/https%3A//…" rel="nofollow">URL</a>` にして返す。正本は平文なので `amo/plain_body.rs` で変換する。ほかの欄には使わない。

移植元は `vava` の `update-amo-listing.mjs` の `encodePlainBody` と `amo-verification.mjs` の `readAmoPlainBody`（vava からは削除済みで、skills リポジトリの `b054b03` に残る）。判定を変えるときはこれと照合する。

- 送信: 改行を `\n` に寄せて trim し、Markdown の記号に `\` を付け、`&` `<` `>` を実体参照にする。backtick で囲んだ URL だけは明示リンク `[URL](URL)` にする（自動リンクが直後の文字まで URL に取り込むのを防ぐ）。
- 比較: 読み出し値の文字参照を 1 回だけ復号し、許す HTML は `<a>`（属性は `href` と `rel="nofollow"` だけ。行き先は表示の文字列そのものか、AMO の中継経由で同じもの）だけにして平文へ戻してから正本と比べる。戻せないものは一致にせず差分にする（差分の現在値は、戻せれば平文、戻せなければ返ったまま）。
- `pull` の表示は AMO が返したまま。
- JS の `new URL()` は crate なしで WHATWG の規則を書き写しているが、IDNA の検査（`xn--` の中身など）はしない。影響するのは backtick 内の URL を明示リンクにするかと、リンクの行き先を URL として認めるかだけ。
