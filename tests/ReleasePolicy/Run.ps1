#requires -Version 7.2
# scripts/ReleasePolicy.Common.ps1 (旧版清掃の対象選定・墓石・公開済みフィードとの版の新旧) の単体検証。
# ネットワーク・R2・Cloudflare には触れない。失敗すると throw して非 0 で終わる。
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot '../../scripts/ReleasePolicy.Common.ps1')

$script:checks = 0
function Assert-That {
    param([bool]$Condition, [string]$Name)
    $script:checks++
    if (-not $Condition) { throw "FAIL: $Name" }
}
function Assert-Throws {
    param([scriptblock]$Action, [string]$Name, [string]$Pattern = '')
    $script:checks++
    $thrown = $null
    try { & $Action | Out-Null } catch { $thrown = $_.Exception.Message }
    if ($null -eq $thrown) { throw "FAIL (throw されない): $Name" }
    if ($Pattern -and $thrown -notmatch $Pattern) { throw "FAIL ($Name): 想定外のメッセージ: $thrown" }
}
function New-Obj([string]$Key, [object]$Size) { [pscustomobject]@{ Key = $Key; Size = $Size } }
function New-Feed([string[]]$Versions, [string]$Type = 'Full') {
    $assets = @($Versions | ForEach-Object { @{ PackageId = 'Edictora'; Version = $_; Type = $Type; FileName = "Edictora-$_-full.nupkg" } })
    return (@{ Assets = $assets } | ConvertTo-Json -Depth 4 -Compress)
}
function Get-Plan([object[]]$Objects, [hashtable]$Keep = @{}, [string]$Current = '1.0.26') {
    return Get-R2CleanupPlan -Objects $Objects -Keep $Keep -CurrentVersion $Current -PackId 'Edictora' -Channel 'win'
}
$WarningPreference = 'SilentlyContinue'

# --- Get-R2CleanupPlan ---
# 実際の R2 の状態 (清掃後): 1.0.25 / 1.0.26 と固定名・フィードだけ。何も選ばない。
$steady = @(
    (New-Obj 'Edictora-1.0.25-full.nupkg' 5761438), (New-Obj 'Edictora-1.0.25-win-Portable.zip' 5760490), (New-Obj 'Edictora-1.0.25-win-Setup.exe' 13285848),
    (New-Obj 'Edictora-1.0.26-full.nupkg' 5757373), (New-Obj 'Edictora-1.0.26-win-Portable.zip' 5756425), (New-Obj 'Edictora-1.0.26-win-Setup.exe' 13281784),
    (New-Obj 'Edictora-win-Portable.zip' 5756425), (New-Obj 'Edictora-win-Setup.exe' 13281784),
    (New-Obj 'RELEASES' 78), (New-Obj 'assets.win.json' 197), (New-Obj 'releases.win.json' 251)
)
$plan = Get-Plan $steady
Assert-That (@($plan.Delete).Count -eq 0 -and @($plan.Tombstone).Count -eq 0) '保持対象だけなら何も選ばない'
Assert-That (($plan.KeepVersions -join ',') -eq '1.0.25,1.0.26') '保持バージョンは直近 2 版'

# 旧版の nupkg は削除せず墓石の対象、Setup / Portable は削除の対象。保持対象・固定名・フィードは不変。
$old = $steady + @(
    (New-Obj 'Edictora-1.0.24-full.nupkg' 5700000), (New-Obj 'Edictora-1.0.24-win-Portable.zip' 5700001), (New-Obj 'Edictora-1.0.24-win-Setup.exe' 13200000),
    (New-Obj 'Edictora-1.0.9-full.nupkg' 5000000), (New-Obj 'Edictora-1.0.9-win-Setup.exe' 12000000)
)
$plan = Get-Plan $old
Assert-That ((@($plan.Tombstone) | Sort-Object) -join ',' -ceq 'Edictora-1.0.24-full.nupkg,Edictora-1.0.9-full.nupkg') '旧版の nupkg は墓石の対象'
Assert-That ((@($plan.Delete) | Sort-Object) -join ',' -ceq 'Edictora-1.0.24-win-Portable.zip,Edictora-1.0.24-win-Setup.exe,Edictora-1.0.9-win-Setup.exe') '旧版の Setup / Portable は削除の対象'
Assert-That (@($plan.Delete + $plan.Tombstone | Where-Object { $_ -match '1\.0\.2[56]|^Edictora-win|RELEASES|\.json$' }).Count -eq 0) '保持版・固定名・フィードは選ばない'
Assert-That ($plan.AllVersionCount -eq 4) '版の数 (1.0.9 / 1.0.24 / 1.0.25 / 1.0.26)'
Assert-That (@(@($plan.Delete) | Where-Object { $_ -like '*.nupkg' }).Count -eq 0) 'nupkg は削除の対象にしない'

# 墓石 (サイズ 0 の nupkg) は選び直さない。0 でない nupkg は従来どおり選ぶ。
$withTombstone = $steady + @((New-Obj 'Edictora-1.0.24-full.nupkg' 0), (New-Obj 'Edictora-1.0.23-full.nupkg' 0), (New-Obj 'Edictora-1.0.22-full.nupkg' 123))
$plan = Get-Plan $withTombstone
Assert-That ((@($plan.Tombstone) -join ',') -ceq 'Edictora-1.0.22-full.nupkg') '墓石は対象外、サイズ 0 でない nupkg だけ対象'
Assert-That (@($plan.Delete).Count -eq 0) '墓石だけの版に削除の対象はない'
# 冪等: 墓石に置き換えた後の一覧は、もう何も選ばない。
$afterRun = $steady + @((New-Obj 'Edictora-1.0.24-full.nupkg' 0), (New-Obj 'Edictora-1.0.9-full.nupkg' 0))
$plan = Get-Plan $afterRun
Assert-That (@($plan.Delete).Count -eq 0 -and @($plan.Tombstone).Count -eq 0) '墓石の置き直しは冪等 (2 回目は何も選ばない)'
# 墓石の版も版の一覧 ($allVersions) には入るが、墓石は旧版なので、直近 2 版の保持バージョンには影響しない。
Assert-That (($plan.KeepVersions -join ',') -ceq '1.0.25,1.0.26') '墓石は旧版なので保持バージョンに影響しない'
Assert-That ($plan.AllVersionCount -eq 4) '墓石の版も版の数には数える (1.0.9 / 1.0.24 / 1.0.25 / 1.0.26)'

# サイズが分からない nupkg は墓石とみなさない (置き直しは害がない)。
$plan = Get-Plan ($steady + @((New-Obj 'Edictora-1.0.24-full.nupkg' $null)))
Assert-That ((@($plan.Tombstone) -join ',') -ceq 'Edictora-1.0.24-full.nupkg') 'サイズ不明の nupkg は墓石とみなさない'

# $Keep は必ず残す (旧版でも、フィードが参照するものは墓石にも削除にもしない)。
$plan = Get-Plan $old @{ 'Edictora-1.0.24-full.nupkg' = $true; 'Edictora-1.0.24-win-Setup.exe' = $true }
Assert-That ((@($plan.Tombstone) -join ',') -ceq 'Edictora-1.0.9-full.nupkg') 'Keep の nupkg は墓石にしない'
Assert-That (-not (@($plan.Delete) -contains 'Edictora-1.0.24-win-Setup.exe')) 'Keep の Setup は削除しない'

# 既知の 3 形式以外のキーは対象外。
$other = $steady + @((New-Obj 'Edictora-1.0.24-full.nupkg.bak' 10), (New-Obj 'Edictora-1.0.24-linux-Setup.exe' 10), (New-Obj 'Other-1.0.24-full.nupkg' 10), (New-Obj 'notes/Edictora-1.0.24-full.nupkg' 10))
$plan = Get-Plan $other
Assert-That (@($plan.Delete).Count -eq 0 -and @($plan.Tombstone).Count -eq 0) '既知の 3 形式以外は選ばない'

# 今回の版が直近の版に入らないとき、または一覧が空のときは throw する。
Assert-Throws { Get-Plan $steady -Current '1.0.24' } '今回の版が保持対象外なら throw' '保持対象'
Assert-Throws { Get-Plan @() } '一覧が空なら throw (今回の版が保持対象に入らない)' '保持対象'
# 版の比較は数値 (1.0.9 < 1.0.10)。
$numeric = @((New-Obj 'Edictora-1.0.9-full.nupkg' 5), (New-Obj 'Edictora-1.0.10-full.nupkg' 5), (New-Obj 'Edictora-1.0.11-full.nupkg' 5))
$plan = Get-Plan $numeric -Current '1.0.11'
Assert-That (($plan.KeepVersions -join ',') -ceq '1.0.10,1.0.11') '版は数値で比べる'
Assert-That ((@($plan.Tombstone) -join ',') -ceq 'Edictora-1.0.9-full.nupkg') '数値で古い版が墓石の対象'

# --- Get-ManifestFullMaxVersion ---
Assert-That ((Get-ManifestFullMaxVersion -Json (New-Feed @('1.0.9', '1.0.10', '1.0.2'))) -eq [version]'1.0.10') '最大版は数値で求める'
Assert-That ((Get-ManifestFullMaxVersion -Json (New-Feed @('1.0.27-beta.1'))) -eq [version]'1.0.27') '前置きの x.y.z だけを見る'
$mixed = '{"Assets":[{"Version":"1.0.30","Type":"Delta","FileName":"d"},{"Version":"1.0.26","Type":"Full","FileName":"f"}]}'
Assert-That ((Get-ManifestFullMaxVersion -Json $mixed) -eq [version]'1.0.26') 'Full 以外は無視する'
foreach ($bad in @('', 'not json', 'null', '"x"', '{}', '{"Assets":[]}', '{"Assets":[{"Version":"1.0.1","Type":"Delta"}]}', '{"Assets":[{"Type":"Full"}]}', '{"Assets":[{"Version":"abc","Type":"Full"}]}')) {
    Assert-Throws { Get-ManifestFullMaxVersion -Json $bad } "解釈不能は throw: [$bad]"
}

# --- Assert-ReleaseNotOlder ---
$local = New-Feed @('1.0.27')
Assert-That ((Assert-ReleaseNotOlder -LocalManifestJson $local -PublishedManifestJson (New-Feed @('1.0.26'))).Decision -ceq 'Proceed') '公開済みが古ければ通す'
Assert-That ((Assert-ReleaseNotOlder -LocalManifestJson $local -PublishedManifestJson (New-Feed @('1.0.27'))).Decision -ceq 'Proceed') '同じ版は従来の nupkg の照合に任せる (通す)'
Assert-Throws { Assert-ReleaseNotOlder -LocalManifestJson (New-Feed @('1.0.14')) -PublishedManifestJson (New-Feed @('1.0.26')) } '公開済みが新しければ throw' '1\.0\.26.*1\.0\.14'
Assert-Throws { Assert-ReleaseNotOlder -LocalManifestJson (New-Feed @('1.0.9')) -PublishedManifestJson (New-Feed @('1.0.10')) } '版は数値で比べる (1.0.9 < 1.0.10)'
$allowed = Assert-ReleaseNotOlder -LocalManifestJson (New-Feed @('1.0.14')) -PublishedManifestJson (New-Feed @('1.0.26')) -AllowOlder
Assert-That ($allowed.Decision -ceq 'ProceedAllowOlder') '-AllowOlder なら古い版も通す'
Assert-That ((Assert-ReleaseNotOlder -LocalManifestJson $local -PublishedManifestJson $null).Decision -ceq 'ProceedFirstDelivery') '公開済みが無ければ (初回配信) 通す'
foreach ($bad in @('', 'not json', '{}', '{"Assets":[]}')) {
    Assert-That ((Assert-ReleaseNotOlder -LocalManifestJson $local -PublishedManifestJson $bad).Decision -ceq 'ProceedUnreadable') "公開済みが解釈不能なら通す: [$bad]"
}
foreach ($bad in @('', 'not json', '{}', '{"Assets":[]}')) {
    Assert-Throws { Assert-ReleaseNotOlder -LocalManifestJson $bad -PublishedManifestJson (New-Feed @('1.0.1')) } "今回のフィードが解釈不能なら throw: [$bad]"
    Assert-Throws { Assert-ReleaseNotOlder -LocalManifestJson $bad -PublishedManifestJson $null } "今回のフィードが解釈不能なら初回配信でも throw: [$bad]"
}

# --- release-local.ps1 の構文と、判定の呼び出し順 ---
$releaseScript = Join-Path $PSScriptRoot '../../scripts/release-local.ps1'
$tokens = $null; $errors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile((Resolve-Path -LiteralPath $releaseScript).Path, [ref]$tokens, [ref]$errors)
Assert-That ($errors.Count -eq 0) 'release-local.ps1 に構文エラーがない'
$paramNames = @($ast.ParamBlock.Parameters | ForEach-Object { $_.Name.VariablePath.UserPath })
Assert-That ($paramNames -contains 'AllowOlder') 'release-local.ps1 が -AllowOlder を持つ'
$text = $ast.Extent.Text
$skipReturn = $text.IndexOf('-SkipUpload 指定のため公開せず終了します')
$guard = $text.IndexOf('Test-ReleaseNotOlderThanPublished -LocalManifestJson (Get-Content')
$firstSend = $text.IndexOf('Send-R2Object -File $file')
Assert-That ($skipReturn -ge 0 -and $guard -gt $skipReturn -and $firstSend -gt $guard) '版の新旧の判定は -SkipUpload の終了の後・最初の upload の前'
$earlyGuard = $text.IndexOf('Test-ReleaseNotOlderThanPublished -LocalManifestJson (@{')
$build = $text.IndexOf('== cargo build: $Runtime ==')
Assert-That ($earlyGuard -ge 0 -and $build -gt $earlyGuard) '版の新旧の先行判定はビルド (と署名) の前'

"ReleasePolicy: PASS; total checks=$script:checks"
