# 自動更新の確認状況

単体テストは 127.0.0.1 の偽配信元・専用ハイブ・偽の Update.exe で行う。

## 確認済み（検証用 packId `EdictoraTest` の実機）

- Install フックで Run と PATH（REG_EXPAND_SZ）を登録。
- `edictora update` と `edictora-updater.exe` で更新。
- `Update.exe uninstall` の Uninstall フックが自分の分だけを消し、`Edictora.Data` は残る。

## 未確認

実署名での一連、R2 への実配信、本番の HTTPS、本番 packId `Edictora` での Setup、Portable 版、Setup 直後の初回起動、実行中ロックで適用を後に回す動作。
