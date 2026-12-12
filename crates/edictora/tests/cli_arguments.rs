//! C# の CliArguments.test.cs（CliAppTests）の移植。
//! 引数の解釈（`cli::args::parse`）のテストは、関数と同じファイルの `src/cli/args.rs` の `mod tests` にある。
//! ここは CliApp の実行（終了コード・出力・Chrome を開く前に止まること）と、本物の exe の表示言語を確かめる。
//! CliApp のテストは、ブラウザを開く関数に「呼ばれたら失敗する」ものを渡す（Chrome を開く前に終わることを確かめる）。

mod common;

use common::{ITEM_A as ITEM, ITEM_B as ITEM2, test_paths, work_dir};
use edictora::cancel::CancelToken;
use edictora::cli::{BrowserOpener, CliApp};
use edictora::dashboard::browser::{DashboardBrowser, DashboardBrowserOptions};

/// Chrome を開いてはいけないテストで渡す関数（呼ばれたら失敗させる）
fn no_browser(_: &DashboardBrowserOptions, _: &CancelToken) -> edictora::Result<DashboardBrowser> {
    panic!("このテストでは Chrome を開いてはいけません");
}

/// CliApp を実行し、(終了コード, 標準出力, 標準エラー) を返す
fn run(dir_name: &str, args: &[&str]) -> (i32, String, String) {
    let dir = work_dir(dir_name);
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

fn write_config(dir_name: &str) -> String {
    let dir = work_dir(dir_name);
    let config = dir.join("config.json");
    std::fs::write(
        &config,
        format!(
            r#"{{ "items": [ {{ "itemId": "{ITEM}", "locales": {{ "ja": {{ "homepageUrl": "https://example.com/" }} }} }} ] }}"#
        ),
    )
    .unwrap();
    config.to_str().unwrap().to_string()
}

mod run {
    use super::*;

    #[test]
    fn ヘルプは成功で使い方を出す() {
        let (code, output, _) = run("cli-help", &["--help"]);

        assert_eq!(code, 0);
        assert!(output.contains("edictora submit  --item <id> --yes"));
        assert!(output.contains("--only"));
        assert!(output.contains("--image-scope"));
    }

    #[test]
    fn バージョンはパッケージの版をedictora_版の書式で出す() {
        // 版は Cargo.toml の [workspace.package] version に一元化しているので、テストに版番号を直書きしない
        let (code, output, _) = run("cli-version", &["--version"]);

        assert_eq!(
            (code, output.trim()),
            (
                0,
                format!("edictora {}", env!("CARGO_PKG_VERSION")).as_str()
            )
        );
    }

    #[test]
    fn 引数の誤りはブラウザを開かず終了コード2でエラー行を出す() {
        let (code, output, err) = run("cli-usage", &["submit", "--item", "abc"]);

        assert_eq!(
            (code, output.as_str(), err.as_str()),
            (
                2,
                "",
                "エラー: --item は 32 文字の CWS アイテム ID で指定してください: abc\n"
            )
        );
    }

    #[test]
    fn 設定ファイルが無ければブラウザを開かず終了コード2() {
        let dir = work_dir("cli-missing-config");
        let missing = dir.join("none.json");

        let (code, _, err) = run(
            "cli-missing-config",
            &["diff", "--config", missing.to_str().unwrap()],
        );

        assert_eq!(code, 2);
        assert!(err.contains("設定ファイルがありません"), "{err}");
    }

    #[test]
    fn 設定に無いアイテムはブラウザを開かず終了コード2() {
        let config = write_config("cli-unknown-item");

        let (code, _, err) = run(
            "cli-unknown-item",
            &["push", "--config", &config, "--item", ITEM2, "--yes"],
        );

        assert_eq!(
            (code, err.as_str()),
            (
                2,
                format!("エラー: 設定ファイルにアイテム {ITEM2} がありません\n").as_str()
            )
        );
    }

    #[test]
    fn 指定ロケールを持たないアイテムを明示したら終了コード2() {
        let config = write_config("cli-unknown-locale");

        let (code, _, err) = run(
            "cli-unknown-locale",
            &[
                "diff", "--config", &config, "--item", ITEM, "--locale", "fr",
            ],
        );

        assert_eq!(code, 2);
        assert!(err.contains("ロケール fr がありません"), "{err}");
    }

    #[test]
    fn どのアイテムにも指定ロケールが無ければ終了コード2() {
        let config = write_config("cli-no-item-with-locale");

        let (code, _, err) = run(
            "cli-no-item-with-locale",
            &["diff", "--config", &config, "--locale", "fr"],
        );

        assert_eq!(
            (code, err.as_str()),
            (
                2,
                "エラー: 指定したロケール（fr）を持つアイテムが設定にありません\n"
            )
        );
    }

    #[test]
    fn 対象が無い組み合わせはブラウザを開かず終了コード2() {
        let config = write_config("cli-images-nothing");

        // テキストだけのアイテムに --only images
        let (code, _, err) = run(
            "cli-images-nothing",
            &[
                "diff", "--config", &config, "--item", ITEM, "--only", "images",
            ],
        );

        assert_eq!(code, 2);
        assert!(err.contains(ITEM), "{err}");
    }

    #[test]
    fn 画像ファイルが無ければブラウザを開かず終了コード2() {
        let dir = work_dir("cli-images-missing-file");
        let config = dir.join("config.json");
        std::fs::write(
            &config,
            format!(
                r#"{{ "items": [ {{ "itemId": "{ITEM}", "baseDir": "{}", "images": {{ "marquee": "none.png" }} }} ] }}"#,
                dir.to_str().unwrap().replace('\\', "/")
            ),
        )
        .unwrap();

        let (code, _, err) = run(
            "cli-images-missing-file",
            &[
                "diff",
                "--config",
                config.to_str().unwrap(),
                "--only",
                "images",
            ],
        );

        assert_eq!(code, 2);
        assert!(err.contains("none.png"), "{err}");
    }

    #[test]
    fn 規格外の画像はブラウザを開かず終了コード2() {
        let dir = work_dir("cli-images-bad-png");
        let config = dir.join("config.json");
        std::fs::write(dir.join("marquee.png"), b"not a png at all, just text").unwrap();
        std::fs::write(
            &config,
            format!(
                r#"{{ "items": [ {{ "itemId": "{ITEM}", "baseDir": "{}", "images": {{ "marquee": "marquee.png" }} }} ] }}"#,
                dir.to_str().unwrap().replace('\\', "/")
            ),
        )
        .unwrap();

        let (code, _, err) = run(
            "cli-images-bad-png",
            &["push", "--config", config.to_str().unwrap(), "--yes"],
        );

        assert_eq!(code, 2);
        assert!(err.contains("PNG"), "{err}");
    }
}

// ───────── 本物の exe（プロセスを起動する。表示言語の判定の配線だけを確かめる）─────────

/// 環境変数を明示して exe を起動する（保存先は作業フォルダーの下。Chrome は開かない）。
/// ライブラリのテストの言語は `.cargo/config.toml` の `EDICTORA_LANGUAGE=ja` で日本語に固定されているので、
/// ほかの言語の出力は exe を起動して確かめる。親から言語の変数が漏れないよう先に全部消す
fn run_exe(dir_name: &str, envs: &[(&str, &str)], args: &[&str]) -> (i32, String, String) {
    let dir = work_dir(dir_name);
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_edictora"));
    command
        .args(args)
        .env(edictora::app_paths::LOCAL_ROOT_ENV, dir.join("local"))
        .env(edictora::app_paths::ROAMING_ROOT_ENV, dir.join("roaming"))
        // Velopack の初回起動の印が親から漏れても、引数ありなので通常の CLI として動くが、念のため消す
        .env_remove("VELOPACK_FIRSTRUN")
        .env_remove("VELOPACK_RESTART");
    for name in [
        edictora::i18n::LANGUAGE_ENV,
        edictora::i18n::LEGACY_LANGUAGE_ENV,
        "LC_ALL",
        "LC_MESSAGES",
        "LANG",
    ] {
        command.env_remove(name);
    }
    for (name, value) in envs {
        command.env(name, value);
    }
    let output = command.output().expect("edictora を起動できません");
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// 未知のコマンドを渡して、エラー行の言語を返す（終了コードは 2 であること）
fn error_line_of_exe(dir_name: &str, envs: &[(&str, &str)]) -> String {
    let (code, _, err) = run_exe(dir_name, envs, &["frobnicate"]);
    assert_eq!(code, 2, "{err}");
    err
}

mod exe {
    use super::*;

    #[test]
    fn 引数の誤りはedictora_languageがenなら英語() {
        let err = error_line_of_exe("cli-usage-en", &[("EDICTORA_LANGUAGE", "en")]);

        assert!(
            err.starts_with("Error: Unknown command: frobnicate"),
            "{err}"
        );
    }

    #[test]
    fn 引数の誤りはedictora_languageがjaなら日本語() {
        let err = error_line_of_exe("cli-usage-ja", &[("EDICTORA_LANGUAGE", "ja")]);

        assert!(
            err.starts_with("エラー: 不明なコマンドです: frobnicate"),
            "{err}"
        );
    }

    #[test]
    fn 旧名のedictora_langも読む() {
        let err = error_line_of_exe("cli-legacy-en", &[("EDICTORA_LANG", "en")]);

        assert!(err.starts_with("Error: Unknown command"), "{err}");
    }

    #[test]
    fn 旧名と新名が両方あれば新名が優先される() {
        let err = error_line_of_exe(
            "cli-legacy-both",
            &[("EDICTORA_LANG", "en"), ("EDICTORA_LANGUAGE", "ja")],
        );

        assert!(err.starts_with("エラー: "), "{err}");
    }

    #[test]
    fn edictora_languageはlc_allとlangより優先される() {
        let err = error_line_of_exe(
            "cli-order-1",
            &[("EDICTORA_LANGUAGE", "en"), ("LC_ALL", "ja_JP.UTF-8")],
        );

        assert!(err.starts_with("Error: "), "{err}");
    }

    #[test]
    fn lc_allがcなら未設定扱いでlangへ進む() {
        let err = error_line_of_exe("cli-order-2", &[("LC_ALL", "C"), ("LANG", "ja_JP.UTF-8")]);

        assert!(err.starts_with("エラー: "), "{err}");
    }

    #[test]
    fn 未対応の言語は英語() {
        let err = error_line_of_exe("cli-order-3", &[("LANG", "it_IT.UTF-8")]);

        assert!(err.starts_with("Error: "), "{err}");
    }

    #[test]
    fn velopackが引数なしで起動したら案内だけを出して終了コード0でchromeを開かない() {
        let (code, out, err) = run_exe(
            "cli-velopack-firstrun",
            &[("VELOPACK_FIRSTRUN", "1"), ("EDICTORA_LANGUAGE", "ja")],
            &[],
        );

        assert_eq!(
            (code, out.as_str(), err.as_str()),
            (
                0,
                "",
                "Edictora をインストールしました。コマンドプロンプトで edictora --help を実行すると使い方を表示します。\n"
            )
        );
    }

    #[test]
    fn 環境変数が無ければ引数なしは既定のdiffとして設定を読みに行く() {
        // VELOPACK_* が無い引数なしの起動は案内ではなく通常の CLI（設定ファイルが無いので 2 で止まり、Chrome は開かない）
        let (code, _, err) = run_exe("cli-no-args", &[("EDICTORA_LANGUAGE", "ja")], &[]);

        assert_eq!(code, 2, "{err}");
    }
}
