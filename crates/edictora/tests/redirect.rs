//! MSIX パッケージのアプリ専用領域へのリダイレクト検出（`redirect`）のテスト。
//!
//! 実ファイルでの最終パス解決と、設定が無いときの候補の案内を、作業フォルダーの下に作った偽の `Packages` で確かめる
//! （実際の `%LOCALAPPDATA%\Packages` や `%APPDATA%\Edictora` には触れない）。

mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use common::{Scratch, config_err, test_paths};
use edictora::config;
use edictora::redirect::{find_redirect, resolve_final_path};

/// 大文字小文字を区別しない比較用の表記（Windows のパスは区別しない。最終パスの大文字小文字は実体の綴りになる）
#[cfg(windows)]
fn lower(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

/// 作業フォルダーの下に `a.txt` を置いたもの
fn dir_with_file() -> (Scratch, PathBuf) {
    // 同時に走るテストの Scratch が、空になった親フォルダーを消し合わないよう、呼び出しごとに別の名前にする
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let dir = Scratch::new(&format!(
        "redirect_plain_{}",
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let file = dir.join("a.txt");
    std::fs::write(&file, "x").unwrap();
    (dir, file)
}

mod find_redirect {
    use super::*;

    #[test]
    fn 通常のファイルはリダイレクトされない() {
        let (_dir, file) = dir_with_file();
        assert_eq!(find_redirect(&file), None);
    }

    #[test]
    fn 通常のフォルダーはリダイレクトされない() {
        let (dir, _file) = dir_with_file();
        assert_eq!(find_redirect(&dir), None);
    }

    #[test]
    fn 無いパスは判定できずnone() {
        let (dir, _file) = dir_with_file();
        assert_eq!(find_redirect(&dir.join("none")), None);
    }

    #[test]
    fn 無いパスを判定しても作らない() {
        let (dir, _file) = dir_with_file();
        let _ = find_redirect(&dir.join("none"));
        assert!(!dir.join("none").exists());
    }
}

#[cfg(windows)]
mod resolve_final_path {
    use super::*;

    #[test]
    fn 既存のファイルの最終パスは_verbatim接頭辞のない通常の表記() {
        let (_dir, file) = dir_with_file();
        let resolved = resolve_final_path(&file).unwrap();
        assert_eq!(lower(&resolved), lower(&file));
    }

    #[test]
    fn 既存のフォルダーも開ける() {
        let (dir, _file) = dir_with_file();
        let resolved = resolve_final_path(&dir).unwrap();
        assert_eq!(lower(&resolved), lower(&dir));
    }

    #[test]
    fn 無いパスはnone() {
        let (dir, _file) = dir_with_file();
        assert_eq!(resolve_final_path(&dir.join("none")), None);
    }

    #[test]
    fn nul文字を含むパスはnone() {
        assert_eq!(resolve_final_path(Path::new("a\0b")), None);
    }

    #[test]
    fn 最初の取得バッファ_1024文字を超える長いパスも取り直して返す() {
        let (dir, _file) = dir_with_file();
        // 200 文字のフォルダー名を 6 段重ねて 1200 文字を超える（`\\?\` を付けて開く）
        let mut deep = PathBuf::from(format!(r"\\?\{}", dir.display()));
        for level in 0..6u8 {
            deep.push(format!("{level}{}", "d".repeat(199)));
        }
        std::fs::create_dir_all(&deep).unwrap();

        let resolved = resolve_final_path(&deep).unwrap();

        assert_eq!(
            lower(&resolved),
            lower(&deep).trim_start_matches(r"\\?\").to_string()
        );
    }
}

#[cfg(not(windows))]
mod resolve_final_path {
    use super::*;

    #[test]
    fn windows以外では常にnone() {
        let (_dir, file) = dir_with_file();
        assert_eq!(resolve_final_path(&file), None);
    }
}

// ───────── 設定が無いときの案内（config::load と find_package_configs・package_config_hint） ─────────

mod 設定が無いときの案内 {
    use super::*;

    /// 偽の Packages: <root>/<name>/LocalCache/Roaming/Edictora/config.json を作る
    fn fake_package(root: &Path, name: &str, with_config: bool) {
        let dir = root
            .join(name)
            .join("LocalCache")
            .join("Roaming")
            .join("Edictora");
        std::fs::create_dir_all(&dir).unwrap();
        if with_config {
            std::fs::write(dir.join("config.json"), "{}").unwrap();
        }
    }

    fn candidate(root: &Path, name: &str) -> PathBuf {
        root.join(name)
            .join("LocalCache")
            .join("Roaming")
            .join("Edictora")
            .join("config.json")
    }

    /// 案内の付かない「設定ファイルがありません」
    fn plain_message(path: &Path) -> String {
        format!(
            "設定ファイルがありません: {}（README の設定例を参考に作成してください）",
            path.display()
        )
    }

    #[test]
    fn 設定が無いとき専用領域の候補をエラーに添える() {
        let dir = Scratch::new("redirect_hint");
        let root = dir.join("Packages");
        fake_package(&root, "Claude_x", true);
        let paths = test_paths(&dir).with_packages_root(&root);

        let message = config_err(config::load(None, None, None, true, &paths));

        let requested = paths.default_config_path();
        assert_eq!(
            message,
            format!(
                "{}\nアプリ専用領域（Claude デスクトップなど、パッケージ内のアプリだけが見える場所）に設定ファイルがあります:\n  {}\n通常のターミナルから使うには、{} へ移してください。",
                plain_message(&requested),
                candidate(&root, "Claude_x").display(),
                requested.display()
            )
        );
    }

    #[test]
    fn 案内しても候補を動かさず本物の場所に何も作らない() {
        let dir = Scratch::new("redirect_hint_read_only");
        let root = dir.join("Packages");
        fake_package(&root, "Claude_x", true);
        let paths = test_paths(&dir).with_packages_root(&root);

        let _ = config::load(None, None, None, true, &paths);

        assert_eq!(
            (
                candidate(&root, "Claude_x").is_file(),
                paths.default_config_path().exists()
            ),
            (true, false)
        );
    }

    #[test]
    fn 候補が無ければ案内を添えない() {
        let dir = Scratch::new("redirect_nohint_no_candidate");
        let root = dir.join("Packages");
        fake_package(&root, "Claude_x", false);
        let paths = test_paths(&dir).with_packages_root(&root);

        assert_eq!(
            config_err(config::load(None, None, None, true, &paths)),
            plain_message(&paths.default_config_path())
        );
    }

    #[test]
    fn 専用領域の根が無ければ候補があっても案内を添えない() {
        let dir = Scratch::new("redirect_nohint_no_root");
        let root = dir.join("Packages");
        fake_package(&root, "Claude_y", true);
        // テスト・保存先を差し替えた実行（根を渡さない）
        let paths = test_paths(&dir);

        assert_eq!(
            config_err(config::load(None, None, None, true, &paths)),
            plain_message(&paths.default_config_path())
        );
    }

    #[test]
    fn 設定を明示したときは候補があっても案内を添えない() {
        let dir = Scratch::new("redirect_nohint_explicit");
        let root = dir.join("Packages");
        fake_package(&root, "Claude_y", true);
        let paths = test_paths(&dir).with_packages_root(&root);
        let explicit = dir.join("explicit.json");

        assert_eq!(
            config_err(config::load(
                Some(explicit.to_str().unwrap()),
                None,
                None,
                true,
                &paths
            )),
            plain_message(&explicit)
        );
    }
}
