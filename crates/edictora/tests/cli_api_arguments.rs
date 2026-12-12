//! `edictora api <action>` の引数の解釈（`cli::api_args`）の結合テスト。
//!
//! 守りたい契約: 書き込みの確認（--yes）・範囲・日付・版・列挙・ZIP の形式の誤りは、すべて通信の前に終了コード 2 で止まる。
//! 環境変数の注入が無い CliApp（`with_cws_api` を呼ばない）で流すので、引数が正しければ「この環境では使えない」の終了コード 1 で
//! 止まり、通信は一切起きない（誤りの終了コード 2 と区別できる）。Chrome は開かない（開く関数は呼ばれたら panic）。

mod common;

use common::{ITEM_A as ITEM, test_paths, work_dir};
use edictora::cancel::CancelToken;
use edictora::cli::{BrowserOpener, CliApp};
use edictora::dashboard::browser::{DashboardBrowser, DashboardBrowserOptions};

fn no_browser(_: &DashboardBrowserOptions, _: &CancelToken) -> edictora::Result<DashboardBrowser> {
    panic!("このテストでは Chrome を開いてはいけません");
}

/// CliApp を実行し、(終了コード, 標準出力, 標準エラー) を返す
fn run(args: &[&str]) -> (i32, String, String) {
    let dir = work_dir("cli-api-arguments");
    let mut out = Vec::new();
    let mut err = Vec::new();
    let opener: &BrowserOpener = &no_browser;
    let code =
        CliApp::new(&mut out, &mut err, test_paths(&dir), opener).run(args, &CancelToken::new());
    (
        code,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

/// 引数が正しく、環境（注入）が無いだけで止まること（終了コード 1・標準出力なし）
fn assert_accepted(args: &[&str]) {
    let (code, out, err) = run(args);
    assert_eq!((code, out.as_str()), (1, ""), "{args:?}\n{err}");
    assert!(err.contains("この環境"), "{args:?}\n{err}");
}

/// 引数の誤りとして終了コード 2・標準出力なしで止まること。標準エラーを返す
fn assert_usage_error(args: &[&str]) -> String {
    let (code, out, err) = run(args);
    assert_eq!((code, out.as_str()), (2, ""), "{args:?}\n{err}");
    err
}

/// 検査を通る最小の ZIP を書いて、そのパスを返す。
/// テストは並列に走るので、同じ名前を渡されても呼び出しごとに別のファイルにする（書き込み中の読み取りを避ける）
fn valid_zip(name: &str) -> String {
    static SEQUENCE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let unique = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = work_dir("cli-api-arguments-zip").join(format!("{unique}-{name}"));
    std::fs::write(&path, b"PK\x03\x04dummy").unwrap();
    path.to_str().unwrap().to_string()
}

mod action {
    use super::*;

    #[test]
    fn 操作が無ければ一覧を示して終了コード2() {
        let err = assert_usage_error(&["api"]);

        assert!(
            err.contains("upload-and-publish") && err.contains("rating-summary"),
            "{err}"
        );
    }

    #[test]
    fn 知らない操作は名前と一覧を示して終了コード2() {
        let err = assert_usage_error(&["api", "get", "--item", ITEM]);

        assert!(err.contains("get") && err.contains("metrics"), "{err}");
    }

    #[test]
    fn 操作の大文字小文字は区別しない() {
        assert_accepted(&["api", "STATUS", "--item", ITEM]);
        assert_accepted(&["API", "Rating-Summary", "--item", ITEM]);
    }

    #[test]
    fn helpは項目なしでも成功して使い方を出す() {
        let (code, out, _) = run(&["api", "--help"]);

        assert_eq!(code, 0);
        assert!(
            out.contains("edictora api") && out.contains("rollback"),
            "{out}"
        );
    }

    #[test]
    fn 操作ごとのhelpでも値の位置のhelpは解釈しない() {
        let (code, out, _) = run(&["api", "status", "--help"]);
        assert_eq!(code, 0);
        assert!(out.contains("edictora api"), "{out}");

        // `--reason=--help` の値の `--help` は、ヘルプにならず値として扱う
        assert_accepted(&[
            "api",
            "rollback",
            "--item",
            ITEM,
            "--new-version",
            "1.0.1",
            "--reason=--help",
            "--validate-only",
        ]);
    }
}

mod item {
    use super::*;

    #[test]
    fn 項目idは必須() {
        assert_usage_error(&["api", "status"]);
    }

    #[test]
    fn 項目idは1回だけ() {
        let err = assert_usage_error(&["api", "status", "--item", ITEM, "--item", ITEM]);

        assert!(err.contains("--item"), "{err}");
    }

    #[test]
    fn 項目idの形式を確かめる() {
        assert_usage_error(&["api", "status", "--item", "short"]);
        assert_usage_error(&["api", "status", "--item", &ITEM.replace('a', "z")]);
        assert_usage_error(&["api", "status", "--item="]);
    }

    #[test]
    fn 項目idは前後の空白を除き小文字にして受け付ける() {
        assert_accepted(&[
            "api",
            "status",
            "--item",
            &format!("  {}  ", ITEM.to_uppercase()),
        ]);
    }

    #[test]
    fn 等号の形式も受け付ける() {
        assert_accepted(&["api", "status", &format!("--item={ITEM}")]);
    }

    #[test]
    fn 環境変数のアイテムidは読まない() {
        // CWS_ITEM_ID があっても --item の代わりにならない（このテストは環境変数を書き換えず、--item なしが誤りであることだけを確かめる）
        assert_usage_error(&["api", "reviews"]);
    }
}

mod forbidden_options {
    use super::*;

    #[test]
    fn 共通オプションは使えない() {
        for option in ["--config", "--profile", "--chrome", "--locale", "--only"] {
            let err = assert_usage_error(&["api", "status", "--item", ITEM, option, "x"]);
            assert!(err.contains(option), "{option}: {err}");
        }
        assert_usage_error(&["api", "status", "--item", ITEM, "--show-browser"]);
    }

    #[test]
    fn 知らないオプションと余計な引数は誤り() {
        assert_usage_error(&["api", "status", "--item", ITEM, "--bogus"]);
        assert_usage_error(&["api", "status", "--item", ITEM, "extra"]);
    }

    #[test]
    fn その操作に無いオプションは誤り() {
        assert_usage_error(&["api", "status", "--item", ITEM, "--zip", "x.zip"]);
        assert_usage_error(&[
            "api",
            "cancel-submission",
            "--item",
            ITEM,
            "--staged",
            "--yes",
        ]);
        assert_usage_error(&["api", "reviews", "--item", ITEM, "--metric", "installs"]);
    }

    #[test]
    fn 値が要るオプションの値が無ければ誤り() {
        assert_usage_error(&["api", "reviews", "--item", ITEM, "--page-size"]);
    }
}

mod confirmation {
    use super::*;

    #[test]
    fn 書き込みは_yesが無ければ通信の前に終了コード2() {
        let zip = valid_zip("a.zip");
        let cases: Vec<Vec<&str>> = vec![
            vec!["api", "upload", "--item", ITEM, "--zip", &zip],
            vec!["api", "publish", "--item", ITEM],
            vec!["api", "upload-and-publish", "--item", ITEM, "--zip", &zip],
            vec!["api", "cancel-submission", "--item", ITEM],
            vec![
                "api",
                "deploy-percentage",
                "--item",
                ITEM,
                "--percent",
                "50",
            ],
            vec![
                "api",
                "rollback",
                "--item",
                ITEM,
                "--new-version",
                "1.0.1",
                "--reason",
                "x",
            ],
        ];
        for args in cases {
            let err = assert_usage_error(&args);
            assert!(err.contains("--yes"), "{args:?}\n{err}");
        }
    }

    #[test]
    fn 書き込みは_yesがあれば受け付ける() {
        let zip = valid_zip("a.zip");

        assert_accepted(&["api", "upload", "--item", ITEM, "--zip", &zip, "--yes"]);
        assert_accepted(&["api", "publish", "--item", ITEM, "--yes"]);
        assert_accepted(&[
            "api",
            "upload-and-publish",
            "--item",
            ITEM,
            "--zip",
            &zip,
            "--yes",
        ]);
        assert_accepted(&["api", "cancel-submission", "--item", ITEM, "--yes"]);
        assert_accepted(&[
            "api",
            "deploy-percentage",
            "--item",
            ITEM,
            "--percent",
            "50",
            "--yes",
        ]);
    }

    #[test]
    fn 検証のみのロールバックは_yesが要らない() {
        assert_accepted(&[
            "api",
            "rollback",
            "--item",
            ITEM,
            "--new-version",
            "1.0.1",
            "--reason",
            "x",
            "--validate-only",
        ]);
        assert_accepted(&[
            "api",
            "rollback",
            "--item",
            ITEM,
            "--new-version",
            "1.0.1",
            "--reason",
            "x",
            "--yes",
        ]);
    }

    #[test]
    fn 読み取りに_yesを付けると誤り() {
        for args in [
            vec!["api", "status", "--item", ITEM, "--yes"],
            vec!["api", "reviews", "--item", ITEM, "--yes"],
            vec!["api", "rating-summary", "--item", ITEM, "--yes"],
            vec![
                "api", "metrics", "--item", ITEM, "--metric", "installs", "--yes",
            ],
        ] {
            assert_usage_error(&args);
        }
    }

    #[test]
    fn reasonの値が_yesでも確認にはならない() {
        // `--reason --yes` の値は reason として消費され、確認の --yes にはならない
        assert_usage_error(&[
            "api",
            "rollback",
            "--item",
            ITEM,
            "--new-version",
            "1.0.1",
            "--reason",
            "--yes",
        ]);
        assert_usage_error(&[
            "api",
            "rollback",
            "--item",
            ITEM,
            "--new-version",
            "1.0.1",
            "--reason=--yes",
        ]);
    }
}

mod numbers {
    use super::*;

    #[test]
    fn 割合は0から100の整数() {
        for bad in ["-1", "101", "abc", "", "5.5", "999999999999"] {
            assert_usage_error(&[
                "api",
                "deploy-percentage",
                "--item",
                ITEM,
                &format!("--percent={bad}"),
                "--yes",
            ]);
        }
        for ok in ["0", "100", "37"] {
            assert_accepted(&[
                "api",
                "deploy-percentage",
                "--item",
                ITEM,
                &format!("--percent={ok}"),
                "--yes",
            ]);
        }
    }

    #[test]
    fn 公開の初期割合も0から100() {
        assert_usage_error(&[
            "api",
            "publish",
            "--item",
            ITEM,
            "--deploy-percentage=101",
            "--yes",
        ]);
        assert_accepted(&[
            "api",
            "publish",
            "--item",
            ITEM,
            "--deploy-percentage=0",
            "--staged",
            "--yes",
        ]);
    }

    #[test]
    fn レビューのページ数は1から200() {
        assert_usage_error(&["api", "reviews", "--item", ITEM, "--page-size=0"]);
        assert_usage_error(&["api", "reviews", "--item", ITEM, "--page-size=201"]);
        assert_accepted(&["api", "reviews", "--item", ITEM, "--page-size=200"]);
        assert_accepted(&["api", "reviews", "--item", ITEM, "--page-size=1"]);
    }

    #[test]
    fn 指標のページ数は1から1000() {
        assert_usage_error(&[
            "api",
            "metrics",
            "--item",
            ITEM,
            "--metric=installs",
            "--page-size=1001",
        ]);
        assert_accepted(&[
            "api",
            "metrics",
            "--item",
            ITEM,
            "--metric=installs",
            "--page-size=1000",
        ]);
    }
}

mod metrics {
    use super::*;

    #[test]
    fn 指標は必須で決まった7つだけ() {
        assert_usage_error(&["api", "metrics", "--item", ITEM]);
        assert_usage_error(&["api", "metrics", "--item", ITEM, "--metric=bogus"]);
        for m in [
            "installs",
            "installs-7d",
            "uninstalls",
            "users",
            "users-7d",
            "impressions",
            "page-views",
        ] {
            assert_accepted(&["api", "metrics", "--item", ITEM, &format!("--metric={m}")]);
        }
        assert_accepted(&[
            "api",
            "metrics",
            "--item",
            ITEM,
            "--metric=installs",
            "--metric=users",
        ]);
    }

    #[test]
    fn 軸は決まった12個のうち1つまで() {
        assert_usage_error(&[
            "api",
            "metrics",
            "--item",
            ITEM,
            "--metric=installs",
            "--dimension=bogus",
        ]);
        assert_usage_error(&[
            "api",
            "metrics",
            "--item",
            ITEM,
            "--metric=installs",
            "--dimension=os",
            "--dimension=country",
        ]);
        for d in [
            "os",
            "app-version",
            "country",
            "install-source",
            "install-type",
            "language",
            "enabled",
            "utm-campaign",
            "utm-content",
            "utm-medium",
            "utm-source",
            "utm-term",
        ] {
            assert_accepted(&[
                "api",
                "metrics",
                "--item",
                ITEM,
                "--metric=installs",
                &format!("--dimension={d}"),
            ]);
        }
    }

    #[test]
    fn 日付は実在するものだけで始まりが終わりを超えない() {
        let m = "--metric=installs";
        for bad in [
            "2026-02-30",
            "2026-13-01",
            "26-01-01",
            "2026/01/01",
            "",
            "2026-1-1",
        ] {
            assert_usage_error(&[
                "api",
                "metrics",
                "--item",
                ITEM,
                m,
                &format!("--first-date={bad}"),
            ]);
            assert_usage_error(&[
                "api",
                "metrics",
                "--item",
                ITEM,
                m,
                &format!("--last-date={bad}"),
            ]);
        }
        assert_usage_error(&[
            "api",
            "metrics",
            "--item",
            ITEM,
            m,
            "--first-date=2026-02-02",
            "--last-date=2026-02-01",
        ]);
        assert_accepted(&[
            "api",
            "metrics",
            "--item",
            ITEM,
            m,
            "--first-date=2024-02-29",
            "--last-date=2024-02-29",
        ]);
        assert_usage_error(&[
            "api",
            "metrics",
            "--item",
            ITEM,
            m,
            "--first-date=2025-02-29",
        ]);
    }
}

mod rollback {
    use super::*;

    fn rollback(extra: &[&str]) -> Vec<String> {
        let mut v: Vec<String> = ["api", "rollback", "--item", ITEM, "--validate-only"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        v.extend(extra.iter().map(|s| s.to_string()));
        v
    }

    fn run_owned(args: &[String]) -> (i32, String, String) {
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        run(&refs)
    }

    #[test]
    fn 版は1から4個の0から65535の整数をドットで区切る() {
        for ok in [
            "1",
            "1.2",
            "1.2.3",
            "1.2.3.4",
            "0.0.0.0",
            "65535.65535.65535.65535",
        ] {
            let (code, _, err) =
                run_owned(&rollback(&[&format!("--new-version={ok}"), "--reason=x"]));
            assert_eq!(code, 1, "{ok}: {err}");
        }
        for bad in [
            "",
            "a",
            "1.2.3.4.5",
            "1.-2",
            "65536",
            "1..2",
            "1.2.",
            ".1",
            "01x",
        ] {
            let (code, _, err) =
                run_owned(&rollback(&[&format!("--new-version={bad}"), "--reason=x"]));
            assert_eq!(code, 2, "{bad}: {err}");
        }
    }

    #[test]
    fn 戻し先の版も同じ形式() {
        let (code, _, _) = run_owned(&rollback(&[
            "--new-version=2.0",
            "--reason=x",
            "--target-version=1.9",
        ]));
        assert_eq!(code, 1);
        let (code, _, _) = run_owned(&rollback(&[
            "--new-version=2.0",
            "--reason=x",
            "--target-version=v1",
        ]));
        assert_eq!(code, 2);
    }

    #[test]
    fn 理由は必須で空や制御文字を含めない() {
        let (code, _, _) = run_owned(&rollback(&["--new-version=2.0"]));
        assert_eq!(code, 2);
        let (code, _, _) = run_owned(&rollback(&["--new-version=2.0", "--reason="]));
        assert_eq!(code, 2);
        let (code, _, _) = run_owned(&rollback(&["--new-version=2.0", "--reason=a\nb"]));
        assert_eq!(code, 2);
        let (code, _, _) = run_owned(&rollback(&["--new-version=2.0", "--reason=a\u{7}b"]));
        assert_eq!(code, 2);
    }

    #[test]
    fn 新しい版は必須() {
        let (code, _, _) = run_owned(&rollback(&["--reason=x"]));
        assert_eq!(code, 2);
    }
}

mod zip {
    use super::*;

    #[test]
    fn zipは必須() {
        assert_usage_error(&["api", "upload", "--item", ITEM, "--yes"]);
        assert_usage_error(&["api", "upload-and-publish", "--item", ITEM, "--yes"]);
    }

    #[test]
    fn 存在しないzipは誤り() {
        let missing = work_dir("cli-api-arguments-zip").join("missing.zip");

        let err = assert_usage_error(&[
            "api",
            "upload",
            "--item",
            ITEM,
            "--zip",
            missing.to_str().unwrap(),
            "--yes",
        ]);

        assert!(err.contains("missing.zip"), "{err}");
    }

    #[test]
    fn フォルダーや空のファイルは誤り() {
        let dir = work_dir("cli-api-arguments-zip");
        let empty = dir.join("empty.zip");
        std::fs::write(&empty, b"").unwrap();

        assert_usage_error(&[
            "api",
            "upload",
            "--item",
            ITEM,
            "--zip",
            dir.to_str().unwrap(),
            "--yes",
        ]);
        assert_usage_error(&[
            "api",
            "upload",
            "--item",
            ITEM,
            "--zip",
            empty.to_str().unwrap(),
            "--yes",
        ]);
    }

    #[test]
    fn 先頭がpkでなければ誤り() {
        let path = work_dir("cli-api-arguments-zip").join("not-a-zip.zip");
        std::fs::write(&path, b"<html>not a zip</html>").unwrap();

        assert_usage_error(&[
            "api",
            "upload",
            "--item",
            ITEM,
            "--zip",
            path.to_str().unwrap(),
            "--yes",
        ]);
    }

    #[test]
    fn 先頭がpkの通常のファイルは受け付ける() {
        let zip = valid_zip("ok.zip");

        assert_accepted(&["api", "upload", "--item", ITEM, "--zip", &zip, "--yes"]);
        assert_accepted(&[
            "api",
            "upload",
            "--item",
            ITEM,
            &format!("--zip={zip}"),
            "--yes",
        ]);
    }
}
