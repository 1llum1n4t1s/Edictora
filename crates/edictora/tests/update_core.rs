//! 自動更新・Velopack のフックの純粋な部分のテスト（通信・レジストリ・Update.exe なし）。
//! 版の解釈と比較・フィードの解釈と更新先の選択・マニフェスト・配信元 URL・フック引数・登録内容・保存先の既定値。
//!
//! 構成は関数ごとのモジュール。1 テストは 1 つの例だけを呼ぶ（似た例は小さなマクロで 1 例 1 テストに展開する）。
// テスト名に SemVer・SDK などの英大文字を含めるため
#![allow(non_snake_case)]

use std::cmp::Ordering;
use std::path::Path;

use edictora::app_paths::{LOCAL_DATA_DIR_NAME, default_local_root};
use edictora::install::hooks::{
    HookAction, HookKind, UPDATER_EXE, hook_action, parse_hook, registration_for,
};
use edictora::install::is_launched_by_velopack_without_command;
use edictora::update::feed::{
    FeedAsset, UpdateCheck, check_for_updates, is_safe_file_name, parse_feed,
};
use edictora::update::manifest::{DEFAULT_CHANNEL, Manifest, parse_manifest};
use edictora::update::source::{DEFAULT_SOURCE_URL, UpdateSource, is_safe_channel};
use edictora::update::version::Version;

fn v(s: &str) -> Version {
    Version::parse(s).unwrap_or_else(|| panic!("版として読めません: {s}"))
}

// ───────── 保存先 ─────────

mod default_local_root_of {
    use super::*;

    #[test]
    fn データフォルダーの名前はEdictora_Data() {
        assert_eq!(LOCAL_DATA_DIR_NAME, "Edictora.Data");
    }

    #[test]
    fn 既定の根はインストール先と別のフォルダー() {
        assert_eq!(
            default_local_root(Path::new(r"C:\Users\u\AppData\Local")),
            Path::new(r"C:\Users\u\AppData\Local\Edictora.Data")
        );
    }
}

// ───────── 版 ─────────

mod version_parse {
    use super::*;

    /// 正しい版: (major, minor, patch, プレリリースか) と、元の文字列のままの表示
    macro_rules! accepted {
        ($($name:ident: $text:expr => ($major:expr, $minor:expr, $patch:expr, $pre:expr);)*) => {$(
            #[test]
            fn $name() {
                let version = Version::parse($text).expect($text);
                assert_eq!(
                    (version.major, version.minor, version.patch, version.is_prerelease(), version.to_string()),
                    ($major, $minor, $patch, $pre, $text.to_string())
                );
            }
        )*};
    }

    macro_rules! rejected {
        ($($name:ident: $text:expr;)*) => {$(
            #[test]
            fn $name() {
                assert_eq!(Version::parse($text), None);
            }
        )*};
    }

    accepted! {
        普通の3つ組: "1.0.5" => (1, 0, 5, false);
        ゼロを含む3つ組: "0.0.1" => (0, 0, 1, false);
        複数桁の数: "10.20.30" => (10, 20, 30, false);
        u64の最大値: "18446744073709551615.0.0" => (u64::MAX, 0, 0, false);
        プレリリース: "1.0.0-alpha.1" => (1, 0, 0, true);
        数字のゼロだけのプレリリース識別子: "1.0.0-0" => (1, 0, 0, true);
        ビルドメタデータ: "1.0.0+build.5" => (1, 0, 0, false);
        ビルドメタデータの識別子は先頭が0でもよい: "1.0.0+001" => (1, 0, 0, false);
        ビルドメタデータの識別子にハイフン: "1.0.0+a-b" => (1, 0, 0, false);
        プレリリースの識別子にハイフンとビルドメタデータ: "1.0.0-rc-1+x" => (1, 0, 0, true);
    }

    rejected! {
        空文字列: "";
        数が2つ: "1.0";
        数が4つ: "1.0.0.0";
        先頭にv: "v1.0.0";
        先頭に空白: " 1.0.0";
        末尾に空白: "1.0.0 ";
        数の先頭が0: "01.0.0";
        数が空: "1..0";
        数が負: "-1.0.0";
        数が数字でない: "1.a.0";
        数がu64を超える: "18446744073709551616.0.0";
        全角の数字: "１.0.0";
        プレリリースが空: "1.0.0-";
        プレリリースの識別子が空: "1.0.0-a..b";
        数字のプレリリース識別子の先頭が0: "1.0.0-01";
        数字のプレリリース識別子がu64を超える: "1.0.0-18446744073709551616";
        プレリリースの識別子に下線: "1.0.0-alpha_1";
        プレリリースの識別子にASCII外の文字: "1.0.0-あ";
        ビルドメタデータが空: "1.0.0+";
        ビルドメタデータの識別子が空: "1.0.0+a..b";
        ビルドメタデータに加算記号: "1.0.0+a+b";
    }
}

mod version_cmp {
    use super::*;

    macro_rules! orders {
        ($($name:ident: $left:expr, $right:expr => $order:expr;)*) => {$(
            #[test]
            fn $name() {
                assert_eq!(v($left).cmp(&v($right)), $order);
            }
        )*};
    }

    orders! {
        patchが大きい方が高い: "1.0.6", "1.0.5" => Ordering::Greater;
        minorは数値で比べる: "1.10.0", "1.9.9" => Ordering::Greater;
        majorが優先: "2.0.0", "1.99.99" => Ordering::Greater;
        プレリリース付きは無しより低い: "1.0.0-rc.1", "1.0.0" => Ordering::Less;
        数字の識別子は数値で比べる: "1.0.0-alpha.10", "1.0.0-alpha.2" => Ordering::Greater;
        数字の識別子は英字を含む識別子より低い: "1.0.0-alpha.1", "1.0.0-alpha.beta" => Ordering::Less;
        識別子が多い方が高い: "1.0.0-alpha.1", "1.0.0-alpha" => Ordering::Greater;
        ビルドメタデータは優先順位に含めない: "1.0.0+a", "1.0.0+b" => Ordering::Equal;
    }
}

// ───────── フィード ─────────

const FEED: &str = r#"{
  "Assets": [
    {"PackageId":"Edictora","Version":"1.0.5","Type":"Full","FileName":"Edictora-1.0.5-full.nupkg","SHA1":"AA","SHA256":"BB","Size":100,"NotesMarkdown":"","NotesHtml":""},
    {"PackageId":"Edictora","Version":"1.0.7","Type":"Delta","FileName":"Edictora-1.0.7-delta.nupkg","SHA1":"CC","SHA256":"","Size":10},
    {"PackageId":"Edictora","Version":"1.0.6","Type":"Full","FileName":"Edictora-1.0.6-full.nupkg","SHA1":"DD","SHA256":"EE","Size":200}
  ]
}"#;

fn asset_1_0_6() -> FeedAsset {
    FeedAsset {
        package_id: "Edictora".to_string(),
        version: "1.0.6".to_string(),
        kind: "Full".to_string(),
        file_name: "Edictora-1.0.6-full.nupkg".to_string(),
        sha1: "DD".to_string(),
        sha256: "EE".to_string(),
        size: 200,
    }
}

mod parse_feed_of {
    use super::*;

    #[test]
    fn 項目が3つのフィード() {
        let assets = parse_feed(FEED).unwrap();
        assert_eq!(
            assets,
            vec![
                FeedAsset {
                    package_id: "Edictora".to_string(),
                    version: "1.0.5".to_string(),
                    kind: "Full".to_string(),
                    file_name: "Edictora-1.0.5-full.nupkg".to_string(),
                    sha1: "AA".to_string(),
                    sha256: "BB".to_string(),
                    size: 100,
                },
                FeedAsset {
                    package_id: "Edictora".to_string(),
                    version: "1.0.7".to_string(),
                    kind: "Delta".to_string(),
                    file_name: "Edictora-1.0.7-delta.nupkg".to_string(),
                    sha1: "CC".to_string(),
                    sha256: String::new(),
                    size: 10,
                },
                asset_1_0_6(),
            ]
        );
    }

    #[test]
    fn キーは大文字小文字を区別しない() {
        let assets = parse_feed(
            r#"{"ASSETS":[{"PACKAGEID":"P","version":"1.0.0","TYPE":"full","filename":"A-1.0.0-full.nupkg","Sha1":"s1","sha256":"s2","SIZE":3}]}"#,
        )
        .unwrap();
        assert_eq!(
            assets,
            vec![FeedAsset {
                package_id: "P".to_string(),
                version: "1.0.0".to_string(),
                kind: "full".to_string(),
                file_name: "A-1.0.0-full.nupkg".to_string(),
                sha1: "s1".to_string(),
                sha256: "s2".to_string(),
                size: 3,
            }]
        );
    }

    #[test]
    fn 無いキーは既定値() {
        let assets = parse_feed(r#"{"Assets":[{}]}"#).unwrap();
        assert_eq!(assets, vec![FeedAsset::default()]);
    }

    #[test]
    fn 知らないキーは無視する() {
        let assets = parse_feed(r#"{"Assets":[{"Unknown":1,"Version":"1.0.0"}]}"#).unwrap();
        assert_eq!(
            assets,
            vec![FeedAsset {
                version: "1.0.0".to_string(),
                ..FeedAsset::default()
            }]
        );
    }

    #[test]
    fn 先頭のBOMは読み飛ばす() {
        let assets = parse_feed("\u{feff}{\"Assets\":[{\"Version\":\"1.0.0\"}]}").unwrap();
        assert_eq!(
            assets,
            vec![FeedAsset {
                version: "1.0.0".to_string(),
                ..FeedAsset::default()
            }]
        );
    }

    #[test]
    fn Assetsが無ければ空() {
        assert_eq!(parse_feed("{}"), Ok(Vec::new()));
    }

    #[test]
    fn JSONでなければエラー() {
        let message = parse_feed("not json").unwrap_err();
        assert!(
            message.starts_with("フィードが JSON として読めません: "),
            "{message}"
        );
    }

    #[test]
    fn 全体がオブジェクトでなければエラー() {
        assert_eq!(
            parse_feed("[]"),
            Err("フィードが JSON のオブジェクトではありません".to_string())
        );
    }

    #[test]
    fn Assetsが配列でなければエラー() {
        assert_eq!(
            parse_feed(r#"{"Assets":{}}"#),
            Err("フィードの Assets が配列ではありません".to_string())
        );
    }

    #[test]
    fn Sizeが負ならエラー() {
        assert_eq!(
            parse_feed(r#"{"Assets":[{"Size":-1}]}"#),
            Err("フィードの Assets[0]: size が 0 以上の整数ではありません".to_string())
        );
    }

    #[test]
    fn 文字列の項目が数ならエラー() {
        assert_eq!(
            parse_feed(r#"{"Assets":[{"Version":1}]}"#),
            Err("フィードの Assets[0]: version が文字列ではありません".to_string())
        );
    }

    #[test]
    fn 文字列の項目がnullならエラー() {
        assert_eq!(
            parse_feed(r#"{"Assets":[{"SHA256":null}]}"#),
            Err("フィードの Assets[0]: sha256 が文字列ではありません".to_string())
        );
    }
}

mod check_for_updates_of {
    use super::*;

    fn feed(json: &str) -> Vec<FeedAsset> {
        parse_feed(json).unwrap()
    }

    #[test]
    fn 現在より新しい完全パッケージの最大の版を選ぶ() {
        // Delta の 1.0.7 は選ばない
        assert_eq!(
            check_for_updates(&feed(FEED), &v("1.0.5")),
            UpdateCheck::UpdateAvailable {
                asset: asset_1_0_6(),
                version: v("1.0.6")
            }
        );
    }

    #[test]
    fn 現在と同じ版なら更新なし() {
        assert_eq!(
            check_for_updates(&feed(FEED), &v("1.0.6")),
            UpdateCheck::NoUpdateAvailable { latest: v("1.0.6") }
        );
    }

    #[test]
    fn 現在の方が新しければダウングレードしない() {
        assert_eq!(
            check_for_updates(&feed(FEED), &v("2.0.0")),
            UpdateCheck::NoUpdateAvailable { latest: v("1.0.6") }
        );
    }

    #[test]
    fn プレリリースの現在からは同じ番号の正式版へ上げる() {
        let assets = feed(r#"{"Assets":[{"Version":"1.0.0","Type":"Full"}]}"#);
        assert_eq!(
            check_for_updates(&assets, &v("1.0.0-rc.1")),
            UpdateCheck::UpdateAvailable {
                asset: FeedAsset {
                    version: "1.0.0".to_string(),
                    kind: "Full".to_string(),
                    ..FeedAsset::default()
                },
                version: v("1.0.0")
            }
        );
    }

    #[test]
    fn 項目が無ければ空扱い() {
        assert_eq!(
            check_for_updates(&[], &v("1.0.0")),
            UpdateCheck::RemoteIsEmpty
        );
    }

    #[test]
    fn Deltaしか無ければ空扱い() {
        let assets = feed(r#"{"Assets":[{"Version":"9.9.9","Type":"Delta"}]}"#);
        assert_eq!(
            check_for_updates(&assets, &v("1.0.0")),
            UpdateCheck::RemoteIsEmpty
        );
    }

    #[test]
    fn 版を解釈できないものだけなら空扱い() {
        let assets = feed(r#"{"Assets":[{"Version":"x","Type":"Full"}]}"#);
        assert_eq!(
            check_for_updates(&assets, &v("1.0.0")),
            UpdateCheck::RemoteIsEmpty
        );
    }

    #[test]
    fn 版を解釈できないものは飛ばして残りから選ぶ() {
        let assets = feed(
            r#"{"Assets":[{"Version":"x","Type":"Full"},{"Version":"2.0.0","Type":"Full","FileName":"ok.nupkg"}]}"#,
        );
        assert_eq!(
            check_for_updates(&assets, &v("1.0.0")),
            UpdateCheck::UpdateAvailable {
                asset: FeedAsset {
                    version: "2.0.0".to_string(),
                    kind: "Full".to_string(),
                    file_name: "ok.nupkg".to_string(),
                    ..FeedAsset::default()
                },
                version: v("2.0.0")
            }
        );
    }

    #[test]
    fn Typeの大文字小文字は区別しない() {
        let assets = feed(r#"{"Assets":[{"Version":"2.0.0","Type":"FULL"}]}"#);
        assert_eq!(
            check_for_updates(&assets, &v("1.0.0")),
            UpdateCheck::UpdateAvailable {
                asset: FeedAsset {
                    version: "2.0.0".to_string(),
                    kind: "FULL".to_string(),
                    ..FeedAsset::default()
                },
                version: v("2.0.0")
            }
        );
    }

    #[test]
    fn 同じ版の完全パッケージが並べば先のものを選ぶ() {
        let assets = feed(
            r#"{"Assets":[{"Version":"2.0.0","Type":"Full","FileName":"first-full.nupkg"},{"Version":"2.0.0","Type":"FULL","FileName":"second-full.nupkg"}]}"#,
        );
        assert_eq!(
            check_for_updates(&assets, &v("1.0.0")),
            UpdateCheck::UpdateAvailable {
                asset: FeedAsset {
                    version: "2.0.0".to_string(),
                    kind: "Full".to_string(),
                    file_name: "first-full.nupkg".to_string(),
                    ..FeedAsset::default()
                },
                version: v("2.0.0")
            }
        );
    }
}

mod is_safe_file_name_of {
    use super::*;

    macro_rules! allowed {
        ($($name:ident: $text:expr;)*) => {$(
            #[test]
            fn $name() {
                assert!(is_safe_file_name($text));
            }
        )*};
    }

    macro_rules! refused {
        ($($name:ident: $text:expr;)*) => {$(
            #[test]
            fn $name() {
                assert!(!is_safe_file_name($text));
            }
        )*};
    }

    allowed! {
        素のnupkg: "Edictora-1.0.6-full.nupkg";
        ビルドメタデータの加算記号を含む: "Edictora-1.0.6+b.1-full.nupkg";
    }

    refused! {
        空: "";
        親フォルダーへの相対: "../Edictora-1.0.6-full.nupkg";
        バックスラッシュ付きの親フォルダー: r"..\x.nupkg";
        スラッシュ: "a/b.nupkg";
        バックスラッシュ: r"a\b.nupkg";
        ドライブ指定: "C:x.nupkg";
        先頭がドット: ".hidden.nupkg";
        拡張子がnupkgでない: "Edictora-1.0.6-full.exe";
        空白を含む: "a b.nupkg";
        問い合わせ文字列を含む: "a?x=1.nupkg";
        パーセントエンコードを含む: "a%2F.nupkg";
    }
}

// ───────── マニフェスト ─────────

const NUSPEC: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://schemas.microsoft.com/packaging/2010/07/nuspec.xsd">
  <metadata>
    <!-- vpk が書く nuspec -->
    <id>Edictora</id>
    <title>Edictora</title>
    <version>1.0.5</version>
    <authors>Kagayoi</authors>
    <description>Chrome Web Store &amp; 掲載情報</description>
    <mainExe>edictora.exe</mainExe>
    <channel>win</channel>
    <releaseNotes><![CDATA[<b>notes</b>]]></releaseNotes>
  </metadata>
</package>"#;

/// 必須の要素を持つ最小のマニフェストの `<id>` の中身だけを差し替える
fn manifest_with_id(id_element: &str) -> String {
    format!(
        "<package><metadata>{id_element}<version>1.0.5</version><mainExe>a.exe</mainExe></metadata></package>"
    )
}

fn id_of(xml: &str) -> String {
    parse_manifest(xml).unwrap().id
}

const MALFORMED: &str = "マニフェストの XML が正しくありません";

mod parse_manifest_of {
    use super::*;

    #[test]
    fn nuspecからidと版とチャンネルと主exeを読む() {
        assert_eq!(
            parse_manifest(NUSPEC),
            Ok(Manifest {
                id: "Edictora".to_string(),
                version: v("1.0.5"),
                channel: "win".to_string(),
                main_exe: "edictora.exe".to_string(),
            })
        );
    }

    #[test]
    fn 既定のチャンネルはwin() {
        assert_eq!(DEFAULT_CHANNEL, "win");
    }

    #[test]
    fn チャンネルの要素が無ければwin() {
        let xml = NUSPEC.replace("<channel>win</channel>", "");
        assert_eq!(parse_manifest(&xml).unwrap().channel, "win");
    }

    #[test]
    fn チャンネルの要素が自己終了で空ならwin() {
        let xml = NUSPEC.replace("<channel>win</channel>", "<channel/>");
        assert_eq!(parse_manifest(&xml).unwrap().channel, "win");
    }

    #[test]
    fn 空白だけのチャンネルはwin() {
        let xml = NUSPEC.replace("<channel>win</channel>", "<channel>  </channel>");
        assert_eq!(parse_manifest(&xml).unwrap().channel, "win");
    }

    #[test]
    fn 指定のチャンネルを読む() {
        let xml = NUSPEC.replace("<channel>win</channel>", "<channel>beta</channel>");
        assert_eq!(parse_manifest(&xml).unwrap().channel, "beta");
    }

    #[test]
    fn 名前空間の接頭辞付きの要素も読む() {
        let xml = r#"<n:package xmlns:n="x"><n:metadata><n:id>A</n:id><n:version>2.0.0-rc.1</n:version><n:mainExe>a.exe</n:mainExe></n:metadata></n:package>"#;
        assert_eq!(
            parse_manifest(xml),
            Ok(Manifest {
                id: "A".to_string(),
                version: v("2.0.0-rc.1"),
                channel: "win".to_string(),
                main_exe: "a.exe".to_string(),
            })
        );
    }

    #[test]
    fn 先頭のBOMは読み飛ばす() {
        let xml = format!("\u{feff}{NUSPEC}");
        assert_eq!(parse_manifest(&xml).unwrap().id, "Edictora");
    }

    #[test]
    fn コメントの中の要素は読まない() {
        let xml = NUSPEC.replace("<!-- vpk が書く nuspec -->", "<!-- <id>Other</id> -->");
        assert_eq!(parse_manifest(&xml).unwrap().id, "Edictora");
    }

    #[test]
    fn 処理命令とDOCTYPEは読み飛ばす() {
        let xml = format!(
            "<!DOCTYPE package><?pi data?>{}",
            manifest_with_id("<id>A</id>")
        );
        assert_eq!(id_of(&xml), "A");
    }

    #[test]
    fn CDATAの中身は文字列として読む() {
        assert_eq!(id_of(&manifest_with_id("<id><![CDATA[A<B]]></id>")), "A<B");
    }

    #[test]
    fn 空白だけのCDATAは文字列として数えない() {
        assert_eq!(
            parse_manifest(&manifest_with_id("<id><![CDATA[ ]]></id>")),
            Err("マニフェストに id がありません".to_string())
        );
    }

    #[test]
    fn 要素の外のCDATAは無視する() {
        let xml = format!("<![CDATA[x]]>{}", manifest_with_id("<id>A</id>"));
        assert_eq!(id_of(&xml), "A");
    }

    #[test]
    fn 要素の外の文字列は無視する() {
        let xml = format!("before{}after", manifest_with_id("<id>A</id>"));
        assert_eq!(id_of(&xml), "A");
    }

    #[test]
    fn 同じ要素が複数あれば最後のものを使う() {
        assert_eq!(
            id_of(&manifest_with_id("<id>First</id><id>Last</id>")),
            "Last"
        );
    }

    #[test]
    fn 閉じていないコメントはエラー() {
        assert_eq!(
            parse_manifest("<package><!-- x"),
            Err(MALFORMED.to_string())
        );
    }

    #[test]
    fn 閉じていないCDATAはエラー() {
        assert_eq!(
            parse_manifest("<package><id><![CDATA[x"),
            Err(MALFORMED.to_string())
        );
    }

    #[test]
    fn 閉じていない処理命令はエラー() {
        assert_eq!(parse_manifest("<?xml version"), Err(MALFORMED.to_string()));
    }

    #[test]
    fn 閉じていない終了タグはエラー() {
        assert_eq!(
            parse_manifest("<package></package"),
            Err(MALFORMED.to_string())
        );
    }

    #[test]
    fn 閉じていない開始タグはエラー() {
        assert_eq!(parse_manifest("<package><id"), Err(MALFORMED.to_string()));
    }

    #[test]
    fn 名前の無いタグはエラー() {
        assert_eq!(
            parse_manifest("<package><></package>"),
            Err(MALFORMED.to_string())
        );
    }

    #[test]
    fn idが無ければエラー() {
        let xml = NUSPEC.replace("<id>Edictora</id>", "");
        assert_eq!(
            parse_manifest(&xml),
            Err("マニフェストに id がありません".to_string())
        );
    }

    #[test]
    fn 空白だけのidは無いのと同じ() {
        assert_eq!(
            parse_manifest(&manifest_with_id("<id>  </id>")),
            Err("マニフェストに id がありません".to_string())
        );
    }

    #[test]
    fn versionが無ければエラー() {
        let xml = NUSPEC.replace("<version>1.0.5</version>", "");
        assert_eq!(
            parse_manifest(&xml),
            Err("マニフェストに version がありません".to_string())
        );
    }

    #[test]
    fn 閉じていない要素のまま終わっても読めた分で判定する() {
        // version が無いことを指摘する（XML の誤りにはしない）
        assert_eq!(
            parse_manifest("<package><metadata><id>A"),
            Err("マニフェストに version がありません".to_string())
        );
    }

    #[test]
    fn versionがSemVerでなければエラー() {
        let xml = NUSPEC.replace("<version>1.0.5</version>", "<version>1.0</version>");
        assert_eq!(
            parse_manifest(&xml),
            Err("マニフェストの version が正しくありません: 1.0".to_string())
        );
    }

    #[test]
    fn versionが0_0_0なら無いのと同じ() {
        let xml = NUSPEC.replace("<version>1.0.5</version>", "<version>0.0.0</version>");
        assert_eq!(
            parse_manifest(&xml),
            Err("マニフェストに version がありません".to_string())
        );
    }

    #[test]
    fn versionが0_0_0のプレリリースは許す() {
        let xml = NUSPEC.replace("<version>1.0.5</version>", "<version>0.0.0-rc.1</version>");
        assert_eq!(parse_manifest(&xml).unwrap().version, v("0.0.0-rc.1"));
    }

    #[test]
    fn mainExeが無ければエラー() {
        let xml = NUSPEC.replace("<mainExe>edictora.exe</mainExe>", "");
        assert_eq!(
            parse_manifest(&xml),
            Err("マニフェストに mainExe がありません".to_string())
        );
    }
}

/// 実体参照の戻し（`<id>` の中の文字列で確かめる）
mod manifest_entities {
    use super::*;

    macro_rules! decoded {
        ($($name:ident: $raw:expr => $expected:expr;)*) => {$(
            #[test]
            fn $name() {
                let xml = manifest_with_id(&format!("<id>{}</id>", $raw));
                assert_eq!(id_of(&xml), $expected);
            }
        )*};
    }

    decoded! {
        小なり: "A&lt;B" => "A<B";
        大なり: "A&gt;B" => "A>B";
        アンパサンド: "A&amp;B" => "A&B";
        二重引用符: "A&quot;B" => "A\"B";
        一重引用符: "A&apos;B" => "A'B";
        十六進の数値参照: "&#x41;" => "A";
        大文字Xの16進の数値参照: "&#X41;" => "A";
        十進の数値参照: "&#65;" => "A";
        ASCII外の数値参照: "&#x3042;" => "あ";
        連続する参照: "&amp;&amp;" => "&&";
        戻した結果は再び戻さない: "&amp;lt;" => "&lt;";
        ASCII外の文字と参照: "日本&amp;語" => "日本&語";
        知らない参照はそのまま残す: "A&foo;B" => "A&foo;B";
        名前が空の参照はそのまま残す: "A&;B" => "A&;B";
        セミコロンが無ければそのまま残す: "A&B" => "A&B";
        サロゲートの数値参照はそのまま残す: "&#xD800;" => "&#xD800;";
        範囲外の数値参照はそのまま残す: "&#x110000;" => "&#x110000;";
        十六進でない数値参照はそのまま残す: "&#xZZ;" => "&#xZZ;";
        十進でない数値参照はそのまま残す: "&#6x;" => "&#6x;";
    }
}

// ───────── 配信元 ─────────

mod update_source_parse {
    use super::*;

    /// 解釈した結果の、パッケージの接続先 (https か, ホスト, ポート, パス)
    fn target_of(url: &str) -> (bool, String, u16, String) {
        let t = UpdateSource::parse(url)
            .expect(url)
            .package_target("A-1.0.0-full.nupkg");
        (t.secure, t.host, t.port, t.path)
    }

    fn error_of(url: &str) -> String {
        UpdateSource::parse(url).unwrap_err()
    }

    macro_rules! parsed {
        ($($name:ident: $url:expr => ($secure:expr, $host:expr, $port:expr, $path:expr);)*) => {$(
            #[test]
            fn $name() {
                assert_eq!(target_of($url), ($secure, $host.to_string(), $port, $path.to_string()));
            }
        )*};
    }

    macro_rules! refused {
        ($($name:ident: $url:expr => $message:expr;)*) => {$(
            #[test]
            fn $name() {
                assert_eq!(error_of($url), $message);
            }
        )*};
    }

    const NEEDS_HTTPS: &str = "https:// で始まる URL を指定してください";
    const BAD_CHARS: &str = "URL に使えない文字（? # @ \\ 空白など）が含まれています";
    const BAD_PORT: &str = "ポート番号が正しくありません";
    const BAD_HOST: &str = "ホスト名が正しくありません";
    const PLAIN_HTTP: &str = "平文の http は 127.0.0.1 だけに使えます";

    parsed! {
        httpsの既定ポートは443: "https://example.com" => (true, "example.com", 443, "/A-1.0.0-full.nupkg");
        httpsのポート指定: "https://example.com:8443" => (true, "example.com", 8443, "/A-1.0.0-full.nupkg");
        httpの127_0_0_1の既定ポートは80: "http://127.0.0.1" => (false, "127.0.0.1", 80, "/A-1.0.0-full.nupkg");
        httpの127_0_0_1のポート指定とパス: "http://127.0.0.1:8123/base/" => (false, "127.0.0.1", 8123, "/base/A-1.0.0-full.nupkg");
        スキームとホストは大文字小文字を区別せず小文字にする: "HTTPS://Example.COM:8443/x" => (true, "example.com", 8443, "/x/A-1.0.0-full.nupkg");
        根の末尾のスラッシュは取り除く: "https://a.example/x//" => (true, "a.example", 443, "/x/A-1.0.0-full.nupkg");
        スラッシュだけの根は根なし: "https://a.example/" => (true, "a.example", 443, "/A-1.0.0-full.nupkg");
        ホスト名にハイフン: "https://a-b.example" => (true, "a-b.example", 443, "/A-1.0.0-full.nupkg");
        パスにコロン: "https://a.example/x:y" => (true, "a.example", 443, "/x:y/A-1.0.0-full.nupkg");
        パスの名前の一部に連続するドット: "https://a.example/x..y" => (true, "a.example", 443, "/x..y/A-1.0.0-full.nupkg");
    }

    refused! {
        スキームが無い: "edictora.kagayoi.com" => NEEDS_HTTPS;
        ftp: "ftp://127.0.0.1" => NEEDS_HTTPS;
        空文字列: "" => NEEDS_HTTPS;
        ASCII外の文字がスキームの長さの途中にある: "日本語日本語日本語" => NEEDS_HTTPS;
        問い合わせ文字列: "https://a.example/x?y=1" => BAD_CHARS;
        フラグメント: "https://a.example/#x" => BAD_CHARS;
        ユーザー情報: "https://user@a.example" => BAD_CHARS;
        バックスラッシュ: r"https://a.example\x" => BAD_CHARS;
        空白: "https://a b.example" => BAD_CHARS;
        制御文字: "https://a.example/\u{7}" => BAD_CHARS;
        ポートが0: "https://a.example:0" => BAD_PORT;
        ポートが範囲外: "https://a.example:99999" => BAD_PORT;
        ポートが数字でない: "https://a.example:abc" => BAD_PORT;
        ポートが空: "https://a.example:" => BAD_PORT;
        ホストが空: "https://" => BAD_HOST;
        ホストに下線: "https://a_b.example" => BAD_HOST;
        ホストにASCII外の文字: "https://日本.example" => BAD_HOST;
        平文のhttpは127_0_0_1以外を拒む: "http://example.com" => PLAIN_HTTP;
        localhostも拒む: "http://localhost:80" => PLAIN_HTTP;
        別のループバックのアドレスも拒む: "http://127.0.0.2" => PLAIN_HTTP;
        ホストが127_0_0_1で始まる別名でも拒む: "http://127.0.0.1.example" => PLAIN_HTTP;
        パスに親フォルダー: "https://a.example/../x" => "パスに .. は使えません";
        パスの末尾が親フォルダー: "https://a.example/x/.." => "パスに .. は使えません";
    }
}

mod update_source_display_url {
    use super::*;

    macro_rules! displayed {
        ($($name:ident: $url:expr => $expected:expr;)*) => {$(
            #[test]
            fn $name() {
                assert_eq!(UpdateSource::parse($url).unwrap().display_url(), $expected);
            }
        )*};
    }

    displayed! {
        httpsの既定ポートは省く: "https://example.com" => "https://example.com";
        httpsで既定ポートを明示しても省く: "https://example.com:443" => "https://example.com";
        httpsの既定でないポートは示す: "https://example.com:8443/x" => "https://example.com:8443/x";
        httpの既定ポートは省く: "http://127.0.0.1:80" => "http://127.0.0.1";
        httpの既定でないポートは示す: "http://127.0.0.1:8123/base/" => "http://127.0.0.1:8123/base";
        ホストは小文字で示す: "HTTPS://Example.COM/x" => "https://example.com/x";
    }
}

mod update_source_other {
    use super::*;

    #[test]
    fn 本番の配信元のURL() {
        assert_eq!(DEFAULT_SOURCE_URL, "https://edictora.kagayoi.com");
    }

    #[test]
    fn 差し替えが無ければ本番() {
        assert_eq!(
            UpdateSource::from_override(None),
            Ok(UpdateSource::production())
        );
    }

    #[test]
    fn 差し替えが空白だけなら本番() {
        assert_eq!(
            UpdateSource::from_override(Some("  ")),
            Ok(UpdateSource::production())
        );
    }

    #[test]
    fn 本番はhttpsのedictora_kagayoi_com() {
        assert_eq!(
            UpdateSource::production().display_url(),
            "https://edictora.kagayoi.com"
        );
    }

    #[test]
    fn 差し替えの誤りは環境変数名と理由を示す() {
        assert_eq!(
            UpdateSource::from_override(Some("http://example.com")),
            Err("環境変数 EDICTORA_UPDATE_URL の値が正しくありません: 平文の http は 127.0.0.1 だけに使えます"
                .to_string())
        );
    }

    #[test]
    fn フィードの接続先は版とidだけを問い合わせる() {
        let t = UpdateSource::production().feed_target("win", "1.0.5", "Edictora");
        // 端末固有の stagingId は送らない
        assert_eq!(
            (t.secure, t.host, t.port, t.path),
            (
                true,
                "edictora.kagayoi.com".to_string(),
                443,
                "/releases.win.json?localVersion=1.0.5&id=Edictora".to_string()
            )
        );
    }

    #[test]
    fn パッケージの接続先() {
        assert_eq!(
            UpdateSource::production()
                .package_target("Edictora-1.0.6-full.nupkg")
                .path,
            "/Edictora-1.0.6-full.nupkg"
        );
    }
}

mod is_safe_channel_of {
    use super::*;

    #[test]
    fn 英数字だけ() {
        assert!(is_safe_channel("win"));
    }

    #[test]
    fn ドットと下線とハイフンを含む() {
        assert!(is_safe_channel("win-beta_1.x"));
    }

    #[test]
    fn 空は不可() {
        assert!(!is_safe_channel(""));
    }

    #[test]
    fn スラッシュは不可() {
        assert!(!is_safe_channel("../x"));
    }

    #[test]
    fn 問い合わせ文字は不可() {
        assert!(!is_safe_channel("a?b"));
    }
}

// ───────── フック ─────────

mod parse_hook_of {
    use super::*;

    #[test]
    fn installは版を持つ() {
        let hook = parse_hook(&["--veloapp-install", "1.0.5"]).unwrap();
        assert_eq!(
            (hook.kind, hook.version),
            (HookKind::Install, Some(v("1.0.5")))
        );
    }

    #[test]
    fn 先頭の引数だけを小文字にして照合し_後ろに余分な引数があってもよい() {
        let hook = parse_hook(&["--VeloApp-Updated", "1.0.6", "x"]).unwrap();
        assert_eq!(hook.kind, HookKind::Updated);
    }

    #[test]
    fn obsolete() {
        let hook = parse_hook(&["--veloapp-obsolete", "1.0.5"]).unwrap();
        assert_eq!(hook.kind, HookKind::Obsolete);
    }

    #[test]
    fn uninstall() {
        let hook = parse_hook(&["--veloapp-uninstall", "1.0.5"]).unwrap();
        assert_eq!(hook.kind, HookKind::Uninstall);
    }

    #[test]
    fn 版を解釈できなくてもフックとして扱う() {
        // 処理はせず 0 で終える
        let hook = parse_hook(&["--veloapp-install", "abc"]).unwrap();
        assert_eq!(hook.version, None);
    }

    #[test]
    fn 引数が1つだけならフックではない() {
        assert!(parse_hook(&["--veloapp-install"]).is_none());
    }

    #[test]
    fn 別の引数が先ならフックではない() {
        assert!(parse_hook(&["diff", "--veloapp-install"]).is_none());
    }

    #[test]
    fn 引数が無ければフックではない() {
        assert!(parse_hook::<&str>(&[]).is_none());
    }
}

mod registration_for_of {
    use super::*;

    #[test]
    fn 更新用exeの名前() {
        assert_eq!(UPDATER_EXE, "edictora-updater.exe");
    }

    #[test]
    fn Runの値の名前はインストール先の名前から決める() {
        let reg = registration_for(Path::new(r"C:\Users\u\AppData\Local\Edictora"));
        assert_eq!(reg.run_value_name, "Edictora Updater");
    }

    #[test]
    fn Runのコマンドはcurrentの更新用exeを引用符で囲む() {
        let reg = registration_for(Path::new(r"C:\Users\u\AppData\Local\Edictora"));
        assert_eq!(
            reg.run_command,
            r#""C:\Users\u\AppData\Local\Edictora\current\edictora-updater.exe""#
        );
    }

    #[test]
    fn PATHの要素はcurrent() {
        let reg = registration_for(Path::new(r"C:\Users\u\AppData\Local\Edictora"));
        assert_eq!(reg.path_entry, r"C:\Users\u\AppData\Local\Edictora\current");
    }

    #[test]
    fn packIdを変えた検証用インストールとは名前が重ならない() {
        let reg = registration_for(Path::new(r"C:\Users\u\AppData\Local\EdictoraTest"));
        assert_eq!(reg.run_value_name, "EdictoraTest Updater");
    }

    #[test]
    fn packIdを変えた検証用インストールとはPATHの要素が重ならない() {
        let main = registration_for(Path::new(r"C:\Users\u\AppData\Local\Edictora"));
        let test = registration_for(Path::new(r"C:\Users\u\AppData\Local\EdictoraTest"));
        assert_ne!(test.path_entry, main.path_entry);
    }
}

mod is_launched_by_velopack_without_command_of {
    use super::*;

    const NONE: [&str; 0] = [];

    #[test]
    fn 初回起動の印があり引数が無ければ該当() {
        assert!(is_launched_by_velopack_without_command(
            &NONE,
            Some("true"),
            None
        ));
    }

    #[test]
    fn 再起動の印があり引数が無ければ該当() {
        assert!(is_launched_by_velopack_without_command(
            &NONE,
            None,
            Some("true")
        ));
    }

    #[test]
    fn 印が無ければ該当しない() {
        assert!(!is_launched_by_velopack_without_command(&NONE, None, None));
    }

    #[test]
    fn 引数があれば該当しない() {
        assert!(!is_launched_by_velopack_without_command(
            &["diff"],
            Some("true"),
            None
        ));
    }
}

mod hook_action_of {
    use super::*;

    macro_rules! actions {
        ($($name:ident: $kind:expr, $portable:expr => $action:expr;)*) => {$(
            #[test]
            fn $name() {
                assert_eq!(hook_action($kind, $portable), $action);
            }
        )*};
    }

    actions! {
        installは登録する: HookKind::Install, false => HookAction::Register;
        updatedは登録する: HookKind::Updated, false => HookAction::Register;
        Portable版のinstallでは登録しない: HookKind::Install, true => HookAction::Nothing;
        Portable版のupdatedでは登録しない: HookKind::Updated, true => HookAction::Nothing;
        uninstallは解除する: HookKind::Uninstall, false => HookAction::Unregister;
        解除は自分の値の掃除だけなのでPortable版でも行う: HookKind::Uninstall, true => HookAction::Unregister;
        obsoleteは何もしない: HookKind::Obsolete, false => HookAction::Nothing;
    }
}
