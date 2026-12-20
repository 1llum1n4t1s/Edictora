# ビルドとテスト

```powershell
cargo fmt --all --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
cargo build --release --locked   # target\release\edictora.exe と edictora-updater.exe
cd page-scripts; bun install --frozen-lockfile; bun run typecheck; bun run check; bun test   # src を変えたら check の前に bun run build
& tests/R2Transfer/Run.ps1 -WorkRoot <未使用の絶対パス>   # scripts/ の R2 転送部品を変えたとき（pwsh 7.2 以上）。作った WorkRoot は後で消す
& tests/ReleasePolicy/Run.ps1   # scripts/ReleasePolicy.Common.ps1（旧版清掃の対象選定・墓石・公開済みフィードとの版の新旧）を変えたとき（pwsh 7.2 以上。ネットワーク不要）
```

- CI（`.github/workflows/ci.yml`）は、上の fmt・clippy・test・page-scripts の typecheck・check・test と R2 転送の検証（`Run.ps1`）・リリース判定の検証（`tests/ReleasePolicy/Run.ps1`）を同じ引数で行う。release ビルドは CI では行わない。

- 実ダッシュボードに接続するテストは書かない。**テスト・動作確認で Chrome を起動しない**（実画面の確認は手動で行う）。
- **`api` のテストは実際の CWS API に接続しない。** 127.0.0.1 の偽サーバー（`CwsEndpoints::loopback`）と偽の `CwsEnv` を注入し、実環境の `CWS_*` に依存しない。テストで本物の refresh token を使わない。
- **`amo` のテストも実際の AMO には接続しない。** 127.0.0.1 の偽サーバー（`AmoEndpoints::loopback`）と偽の `AmoEnv` を注入し、実環境の `AMO_JWT_*` に依存しない（結合テストは `tests/cli_amo_flow.rs`。偽サーバーはアドオンの状態を持ち、書き込みを反映して読み直しの照合まで通す）。
- **テストで Velopack の Setup / Update.exe を実行せず、実際の HKCU の Run・PATH を書き換えない**（結合確認は packId を変えた検証用パッケージで手動で行う）。レジストリのテストは RegLoadAppKeyW の専用ハイブを使う。
