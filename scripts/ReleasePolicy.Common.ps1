#requires -Version 7.2
# release-local.ps1 が使う、副作用のない判定 (R2 や Cloudflare へは触らない)。tests/ReleasePolicy/Run.ps1 が検証する。

# 古い版の清掃で、消す R2 キーと「墓石に置き換える」R2 キーを選ぶ。対象は版付きの既知 3 形式
# (Edictora-<x.y.z>-full.nupkg / -win-Setup.exe / -win-Portable.zip) だけで、固定名・フィード・その他のキーは対象外。
# $Keep (今回 upload したファイルとフィードが参照するファイル) は必ず残す。
# 今回の版が直近 N 版に入らないときは、何かがおかしいので throw して何も選ばない。
#
# 旧版の nupkg は消さずに、同じキーへ 0 バイトの墓石を置く。旧版のタグを再実行しても、nupkg の照合
# (immutable で置いた object が既にあれば PUT せず内容を照合し、違えば失敗) が固定名・フィードへ進む前に止まるようにするため。
# 墓石 (サイズ 0 の nupkg) は選び直さない (置き直しを冪等にする)。サイズが分からない nupkg は墓石ではないとみなす。
#   Delete    … 旧版の Setup / Portable。消す。
#   Tombstone … 旧版の nupkg でサイズが 0 でないもの。0 バイトの墓石に置き換える (消さない)。
function Get-R2CleanupPlan {
    param(
        # Key (string) と Size (long。不明なら $null) を持つ R2 の object。
        [Parameter(Mandatory)][AllowEmptyCollection()][object[]]$Objects,
        [Parameter(Mandatory)][hashtable]$Keep,
        [Parameter(Mandatory)][string]$CurrentVersion,
        [Parameter(Mandatory)][string]$PackId,
        [Parameter(Mandatory)][string]$Channel,
        [int]$KeepVersionCount = 2
    )
    $pattern = '^' + [regex]::Escape($PackId) + '-(\d+\.\d+\.\d+)-(full\.nupkg|' + [regex]::Escape($Channel) + '-Setup\.exe|' + [regex]::Escape($Channel) + '-Portable\.zip)$'
    $versioned = @($Objects | ForEach-Object {
        $m = [regex]::Match([string]$_.Key, $pattern)
        if ($m.Success) {
            [pscustomobject]@{
                Key = [string]$_.Key
                Version = $m.Groups[1].Value
                IsNupkg = $m.Groups[2].Value -ceq 'full.nupkg'
                IsTombstone = ($null -ne $_.Size) -and ([long]$_.Size -eq 0)
            }
        }
    })
    $allVersions = @($versioned | ForEach-Object { $_.Version } | Sort-Object -Property { [version]$_ } -Unique)
    $keepVersions = @($allVersions | Select-Object -Last $KeepVersionCount)
    if ($keepVersions -notcontains $CurrentVersion) {
        throw "今回の版 $CurrentVersion が保持対象 ($($keepVersions -join ', ')) に入りません"
    }
    $old = @($versioned | Where-Object { -not $Keep.ContainsKey($_.Key) -and $keepVersions -notcontains $_.Version })
    $delete = @($old | Where-Object { -not $_.IsNupkg } | ForEach-Object { $_.Key })
    $tombstone = @($old | Where-Object { $_.IsNupkg -and -not $_.IsTombstone } | ForEach-Object { $_.Key })
    return [pscustomobject]@{ KeepVersions = $keepVersions; AllVersionCount = $allVersions.Count; Delete = $delete; Tombstone = $tombstone }
}

# フィード (releases.<channel>.json) の Type が Full の項目のうち、最大の版を [version] で返す。
# 解釈できなければ throw する (JSON でない・Assets が無い・Full が無い・版が x.y.z で始まらない)。
function Get-ManifestFullMaxVersion {
    param([Parameter(Mandatory)][AllowEmptyString()][string]$Json)
    $manifest = $Json | ConvertFrom-Json -ErrorAction Stop
    $assetsProperty = if ($null -ne $manifest) { $manifest.PSObject.Properties['Assets'] } else { $null }
    if (-not $assetsProperty) { throw 'Assets がありません' }
    $versions = @(foreach ($asset in @($assetsProperty.Value)) {
        if ($null -eq $asset) { throw 'Assets に null があります' }
        $type = $asset.PSObject.Properties['Type']
        if (-not $type -or [string]$type.Value -cne 'Full') { continue }
        $versionProperty = $asset.PSObject.Properties['Version']
        $m = [regex]::Match($(if ($versionProperty) { [string]$versionProperty.Value } else { '' }), '^(\d+)\.(\d+)\.(\d+)')
        if (-not $m.Success) { throw 'Full の項目の Version が x.y.z の形ではありません' }
        [version]"$($m.Groups[1].Value).$($m.Groups[2].Value).$($m.Groups[3].Value)"
    })
    if ($versions.Count -eq 0) { throw 'Type が Full の項目がありません' }
    return ($versions | Sort-Object | Select-Object -Last 1)
}

# 公開済みフィードの最大の Full の版が、今回の版より新しければ throw する (-AllowOlder で意図したロールバックだけ許す)。
# 清掃で旧版の nupkg が墓石になっていない旧版のタグを再実行すると、nupkg の照合で止まらずに固定名とフィードが
# 旧版へ置き換わるため、最初の PUT より前に呼ぶ。同じ版は従来どおり nupkg の照合に任せる。
#   - 今回のフィードが解釈できなければ throw (今回の版が分からないまま配信しない)
#   - 公開済みのフィードが無い ($null。初回配信) か解釈できないときは、警告つきで通す
#     (壊れたフィードを新しい版の配信で直せるようにするため)
# 戻り値: 判定 (Proceed / ProceedFirstDelivery / ProceedUnreadable / ProceedAllowOlder)、今回と公開済みの版。
function Assert-ReleaseNotOlder {
    param(
        [Parameter(Mandatory)][string]$LocalManifestJson,
        # $null は「公開済みのフィードが無い」。[string] 型にすると $null が空文字へ変わり区別できなくなるため object で受ける。
        [AllowNull()][AllowEmptyString()][object]$PublishedManifestJson,
        [switch]$AllowOlder
    )
    $local = Get-ManifestFullMaxVersion -Json $LocalManifestJson
    if ($null -eq $PublishedManifestJson) {
        Write-Warning '公開済みのフィードがありません (初回配信とみなします)。版の新旧は確かめません。'
        return [pscustomobject]@{ Decision = 'ProceedFirstDelivery'; Local = $local; Published = $null }
    }
    try {
        $published = Get-ManifestFullMaxVersion -Json ([string]$PublishedManifestJson)
    }
    catch {
        Write-Warning "公開済みのフィードを解釈できないため、版の新旧を確かめずに配信します: $($_.Exception.Message)"
        return [pscustomobject]@{ Decision = 'ProceedUnreadable'; Local = $local; Published = $null }
    }
    if ($published -gt $local) {
        if ($AllowOlder) {
            Write-Warning "公開済みの版 ($published) より古い版 ($local) を、-AllowOlder の指定により配信します。"
            return [pscustomobject]@{ Decision = 'ProceedAllowOlder'; Local = $local; Published = $published }
        }
        throw "公開済みの版 ($published) が今回の版 ($local) より新しいため、何も置きません。意図したロールバックだけ -AllowOlder (release.yml は allow_older) で許可します。"
    }
    return [pscustomobject]@{ Decision = 'Proceed'; Local = $local; Published = $published }
}
