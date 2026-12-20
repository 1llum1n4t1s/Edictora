# 公開手順（Velopack + Cloudflare R2）

EdictoraのWindows配布物は、Rust版CLI `edictora.exe` と自動更新用の `edictora-updater.exe`（コンソールを出さない別bin）を、`LICENSE`・`README.md`・`PRIVACY_POLICY.md` と一緒に [Velopack](https://velopack.io/) でパッケージにしたものです。GitHub Actions（`.github/workflows/release.yml`）上で `cargo build --release --locked` でビルドし、`vpk pack` の中でSigilune（Certum SimplySignのクラウド鍵）が1ファイルずつ署名して、Cloudflare R2から配信します。自動更新はRust側（`edictora-updater.exe`）がこの配信先のフィード `releases.win.json` を読んで行います。

## 配信構成

| 用途 | 値 |
|---|---|
| R2 bucket | `edictora-updates`（`release-local.ps1` の `$Bucket`） |
| 公開URL | `https://edictora.kagayoi.com`（`release-local.ps1` の `$BaseUrl`。zone は `kagayoi.com`） |
| 対象 | `win-x64`（`x86_64-pc-windows-msvc`） |
| Velopack | vpk はNuGetの最新安定版を解決（SDKの版 `1.2.161`〔`$VelopackSdkVersion`〕と一致しなければ停止）、packId `Edictora`、channel `win`、mainExe `edictora.exe`、packAuthors `Kagayoi`、ショートカットなし（`--shortcuts None`） |
| 自動更新の本体 | `Edictora-<VERSION>-full.nupkg`（不変。`immutable` で配信） |
| インストーラー | `Edictora-win-Setup.exe`（固定名。毎回キャッシュをpurge）、`Edictora-<VERSION>-win-Setup.exe`（版付き、不変） |
| Portable | `Edictora-win-Portable.zip`（固定名。毎回キャッシュをpurge）、`Edictora-<VERSION>-win-Portable.zip`（版付き、不変） |
| フィード | `releases.win.json`（クライアントが読む）、`assets.win.json`、`RELEASES`（旧形式）。すべて固定名で毎回purge |
| パッケージの中身 | `edictora.exe`・`edictora-updater.exe`（署名済み）、`LICENSE`、`README.md`（英語の正本。各言語版 `README.*.md` は同梱しない）、`PRIVACY_POLICY.md`。Velopackが `Update.exe`（nupkgでは `Squirrel.exe`）と実行スタブを加える |

インストール先は `%LOCALAPPDATA%\Edictora`（packIdで決まる。一度配布したらpackIdは変えない）で、アプリのデータは `%LOCALAPPDATA%\Edictora.Data` に分けて置きます。

版は `Cargo.toml` の `[workspace.package] version` を `cargo metadata` で読みます。版の更新は `/vava` でのみ行います。

## 外部側の準備

作成済み:

1. R2 bucket `edictora-updates` と、そのCustom Domain `edictora.kagayoi.com`（作成時点でSSL証明書は初期化中。初回配信の前に `https://edictora.kagayoi.com/` へ接続できることを確かめる）。

初回配信の前に確認するもの:

2. リリース用の `cloudflare.api_token`（ローカル）と Environment `release` の `CLOUDFLARE_API_TOKEN`（CI）が、`edictora-updates` のR2編集、zone `kagayoi.com` の参照とキャッシュパージに必要な最小権限を持つこと。
3. Environment `release` に署名用の `SIGILUNE_EMAIL` / `SIGILUNE_TOTP_URI` があること（tag ポリシー `v[0-9]*.[0-9]*.[0-9]*` だけを付け、承認者は付けない。`/vava` を離席中も最後まで進めるため）。

## アプリのリリース

通常のリリースは、`/vava` が版を上げた main へ軽量タグ `v<version>` を付けて push すると、そのタグの push で GitHub Actions の Release ワークフローが自動で起動し、承認待ちなしで `scripts/release-local.ps1` が実行されます（Secrets は Environment `release` から渡します。vpk は `scripts/release-local.ps1` が NuGet の最新安定版を解決して導入します）。手動起動（`workflow_dispatch`）は、同じタグを指定した再実行にだけ使います。ブランチを指定した実行は、`guard` ジョブと Environment `release` の tag ポリシーが拒否します。`guard` ジョブは Secrets なしで、タグであること・軽量タグで同じ commit を指すこと・main の祖先であること・`Cargo.toml` の版とタグの一致を確かめます。GitHub Release は作りません。

```powershell
gh workflow run release.yml --repo 1llum1n4t1s/Edictora --ref v<version>
# 公開せずに確認: -f skip_upload=true / 古い版を R2 に残す: -f keep_old_versions=true
# 公開済みより古い版を意図して配信する（ロールバック）: -f allow_older=true（既定は拒否。下記「旧版の再配信の防止」）
```

ローカルでも同じスクリプトを実行できます。前提は、Sigiluneを `sigilune setup` で登録済みであることと、`rust-toolchain.toml` の toolchain と MSVC リンカー（Visual Studio C++ Build Tools）、`dotnet`（vpk を dotnet tool として使うため）が使えることです。スクリプトは vpk の最新安定版（プレリリースを除く）を NuGet から解決し、ローカルの版が違えば uninstall してから入れ替えます（CI も同じで、workflow では導入しません）。解決した版が Velopack SDK の約束の版（`$VelopackSdkVersion`、1.2.161）と違う場合は、SDK と `docs/design/velopack-sdk-contract.md` を最新安定版に合わせて確かめ直すまで停止します。公開せず、ビルド・パッケージ作成・署名だけを確認する場合:

```powershell
$sigilune = if ($env:SIGILUNE_EXE) { $env:SIGILUNE_EXE } else { Join-Path $env:USERPROFILE '.local\Sigilune\bin\sigilune.exe' }
& $sigilune login
if ($LASTEXITCODE -eq 0) { pwsh -NoProfile -File scripts/release-local.ps1 -SkipUpload } else { throw 'Sigilune でクラウドにログインできませんでした。sigilune status で登録を確認してください' }
```

ログインに失敗しても自動で再試行しません。`sigilune status` で登録を確認してください。

スクリプトは次の順序を守ります。

1. 配布先の設定を確認（空に戻した場合、配信を伴う実行は何も作らず・何も送らずに止まる）
2. `cargo metadata` で版と、bin `edictora` / `edictora-updater` を持つcrateを確認（どちらかが無ければ止まる）。`rustc` の host が `x86_64-pc-windows-msvc` であること、同梱文書の有無、vpk の最新安定版の解決と SDK の版との一致、導入を確認
3. Sigilune のクラウドログイン、R2 bucket の取得、zone の検索、配信ドメインの DNS 解決をプリフライト確認（API トークンで bucket と zone の取得が通ることまでで、アップロードやキャッシュ purge の権限そのものは確かめない）
4. `local-release/` を作り直し、`cargo build --release --locked` で両方のexeをビルドして `local-release/payload-win-x64/` に文書と一緒に集める
5. `vpk pack` でパッケージを作る。署名は `--signTemplate`（`sigilune sign --replace {{file}}`）で1ファイルずつ行い、vpk の一時物は `local-release/temp/` に閉じる（`--signParallel 1` も付けるが、単一ファイル用テンプレートでは vpk が無視し、もともと1ファイルずつ呼ぶ）
6. 固定名の Setup.exe と Portable.zip の版付きコピーを作り、`releases.win.json` が今回の版の full nupkg を指すことを確認
7. Setup.exe（固定名・版付き）と、nupkg・Portable.zip の中の全exe（`edictora.exe`・`edictora-updater.exe`・`Update.exe`／`Squirrel.exe`・実行スタブ）のAuthenticode署名を、署名者CNとタイムスタンプまで検証（成果物は `local-release/artifacts/`）
8. 公開済みの `releases.win.json`（Cloudflare の R2 REST API で読む）の最大の Full の版が今回の版より新しければ、何も置かずに止まる（`-AllowOlder` で許可。`-SkipUpload` では行わない。下記「旧版の再配信の防止」）。署名の前（手順3の後、`cargo metadata` の版で）にも先行して同じ判定を行い、旧版のタグを署名より前に落とす
9. R2へupload: nupkg → 版付き Setup / Portable → 固定名 Setup / Portable → `assets.win.json` → `RELEASES` → `releases.win.json`（フィードを最後に置き換え、未uploadのnupkgをクライアントが取りに行く時間を作らない）
10. 固定名ファイルとフィードのCloudflareキャッシュをpurge
11. 古い版付きファイルをR2から削除し、旧版のnupkgは墓石に置き換える（既定。下記）

版付きファイルとnupkgは `immutable` でuploadするため、R2にある同名のobjectは上書きしません。同じ版を作り直すと署名のタイムスタンプで中身が変わり、upload後の照合で止まります。途中で失敗した版を出し直すときは、版を上げてください（フィードは最後にuploadするので、途中で止まっても利用者には前の版が見えたままです）。旧版のnupkgや墓石（下記）は、意図したロールバックの手順（下記）以外では手動で消してはいけません。消すと旧版の再配信を止める防御が外れます。

R2上の古い版付きファイルは、R2の無料枠（10 GB）に収めるため、配信が全て成功した後に既定で整理します（`-SkipUpload` では実行しません）。直近2版（今回の版を含む）と固定名ファイル、今回の `releases.win.json` が参照するファイルを残し、それより古い版付きファイルのうち、Setup・Portable は削除し、nupkg は削除せず0バイトの**墓石**（同じキー、`Cache-Control: no-store`）に置き換えます（条件付きの上書きで、キーが無い瞬間を作りません。墓石は選び直さないので、何度実行しても同じ結果になります）。対象は `Edictora-<版>-full.nupkg`・`Edictora-<版>-win-Setup.exe`・`Edictora-<版>-win-Portable.zip` の3形式だけで、それ以外のキーは触りません。アップロードが失敗した場合は清掃まで進みません。一覧取得・置き換え・削除の失敗、フィードの形式不正、今回の版が保持対象に入らない場合は、警告を出して何も触らず（途中で失敗したときはそれ以上触らず）、配信は成功のままです。残したいときだけ次を使います。

```powershell
pwsh scripts/release-local.ps1 -KeepOldVersions
```

### 旧版の再配信の防止

旧版の成果物を消すと、旧版のタグを再実行（古い run の Re-run を含む）したときに、nupkg のuploadが新規作成として通り、固定名の Setup / Portable と `assets.win.json`・`RELEASES`・`releases.win.json` が旧版で上書きされてしまいます（クライアントは `AllowVersionDowngrade=false` なので、公開済みのフィードが古くなると更新が止まるだけで、直せません）。次の二重の防御で止めます。

- **版の新旧の判定（今後のタグ）**: 最初のuploadより前に、公開済みの `releases.win.json` の最大の Full の版を数値で今回の版と比べ、公開済みのほうが新しければ何も置かずに失敗します。公開済みのフィードが無い（404。初回配信）か、解釈できないときは警告つきで続行します。取得に失敗した（404 と 200 以外の応答や通信失敗）ときは、版を確かめられないので何も置かずに止まります。意図したロールバックだけ、手動起動の `allow_older`（ローカルは `-AllowOlder`）で許可します。
- **墓石（既存のタグ）**: 旧タグの再実行で動くのは「そのタグ時点の」スクリプトなので、main の判定は既存のタグには効きません。そこで、旧版の nupkg のキーを0バイトの墓石にします。旧タグのスクリプトは nupkg を最初に、`immutable` でuploadするため、墓石があると照合（サイズ・SHA の不一致）で、固定名とフィードへ進む前に失敗します。墓石は `releases.win.json` が参照しません。

`allow_older` でロールバックしても、次の理由で upload の照合（既存と内容が違えば失敗）で止まります（設計どおり）。

- 清掃済みの旧版（墓石）: その版の nupkg は0バイトの墓石です。
- 保持範囲内の旧版（実体あり。例: 直前の版）: 署名のたびに nupkg の中身が変わるため、nupkg と版付き Setup / Portable の照合で止まります。

ロールバックが本当に必要なときは、対象の版付きキー（`Edictora-<版>-full.nupkg`・`-win-Setup.exe`・`-win-Portable.zip`。墓石の版は nupkg だけ）が実際にその版のものであることを確かめたうえで手動で消してから実行してください（消した版の実体は再配信するもので、他の版・固定名・フィードは消しません）。ロールバック配信でも清掃は動きますが、今回の版が保持対象の直近2版に入らないため throw して中止し、何も触りません（CI では `::warning::`）。墓石の再設置は、その版が再び旧版になった後の清掃で行われます。

## page-scripts の生成物

ダッシュボードのページ内で評価するJavaScriptは `page-scripts/`（Bun + TypeScript）で作り、生成物 `page-scripts/dist/*.js` をコミットして Rust が `include_str!` で埋め込みます。リリースのビルドにBunは要りません。生成物が `src/` と一致しているかはCI（`bun run check`）で確かめるため、リリース前にCIが通っていることを確認してください。

## 自動更新

インストール版（Setup.exe）とPortable版は、Velopackの `Update.exe` を同梱します。更新の確認先は `https://edictora.kagayoi.com/releases.win.json` です。いつ確認し、どう適用するか（ログオン時の `edictora-updater.exe` の動作など）はRust側の実装で決まるため、ここでは配信側の約束だけを書きます。フィードは配信のたびにキャッシュをpurgeし、`no-cache` で配るため、upload直後から新しい版が見えます。
