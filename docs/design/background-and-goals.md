# 背景と目的

- CWS API v2 には掲載情報（説明・URL など）の読み書きがない（旧 v1.1 の metadata API は 2026-10-15 で廃止済み）。
- 拡張機能（Claude in Chrome など）からの操作は、Chrome が「The extensions gallery cannot be scripted.」で拒否する。CDP での直接操作はこの制限を受けない（2026-11-13 の実画面検証で確認）。
- そのため専用プロファイルの Chrome を CDP で操作し、デベロッパー ダッシュボードの画面を人と同じ入力イベントで書き換える。内部 RPC は呼ばない。
- 分担: Edictora が、掲載情報（画面操作）と API（アップロード・公開・状況・統計）の両方を担う。API 側は旧 cws-mcp（運用終了）の機能を移したもの。→ [Chrome Web Store API](cws-api.md)
