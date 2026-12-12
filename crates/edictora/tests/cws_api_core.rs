//! Chrome Web Store API の純粋な部分（`cws_api`）のテスト。通信はしない。
//!
//! 守りたい契約:
//! - クエリ・本文は指定された値だけを入れ、値は URL エスケープされる
//! - upload の結果は「完了を確認できたときだけ」成功。処理中・不明は publish に進ませない
//! - 環境変数の不足は名前だけ、不正は理由だけを出し、値を出さない
//! - 秘密の値と publisherId は、どんな文字列からも伏せ字になる

use edictora::cws_api::auth::{
    ENV_CLIENT_ID, ENV_CLIENT_SECRET, ENV_PUBLISHER_ID, ENV_REFRESH_TOKEN, is_valid_publisher_id,
    parse_token_response,
};
use edictora::cws_api::outcome::{
    UploadOutcome, classify_upload, error_hint, summarize_status, upload_state_of,
};
use edictora::cws_api::query::{
    MetricsQuery, PublishOptions, ReviewsQuery, RollbackOptions, deploy_percentage_body, parse_date,
};
use edictora::cws_api::redact::SecretRedactor;
use edictora::cws_api::{CwsEndpoints, CwsEnv};
use serde_json::{Value, json};

mod query {
    use super::*;

    #[test]
    fn レビューは指定した引数だけをクエリにする() {
        assert_eq!(ReviewsQuery::default().to_query(), "");
        let q = ReviewsQuery {
            page_size: Some(50),
            page_token: Some("a b&c=d".into()),
            order_by: Some("create_time desc".into()),
            filter: Some("rating = 1".into()),
        };

        let query = q.to_query();

        assert!(query.starts_with("pageSize=50&pageToken="), "{query}");
        // 区切り文字になる値は URL エスケープされ、別のパラメーターにならない
        assert!(
            !query.contains("a b&c=d") && !query.contains(' '),
            "{query}"
        );
        assert_eq!(query.matches('&').count(), 3, "{query}");
    }

    #[test]
    fn 指標は繰り返しのmetricsと日付の分解を作る() {
        let q = MetricsQuery {
            metrics: vec!["installs".into(), "users".into()],
            dimension: Some("country".into()),
            first_date: Some("2026-01-05".into()),
            last_date: Some("2026-02-28".into()),
            page_size: Some(10),
            page_token: None,
        };

        let query = q.to_query();

        assert_eq!(
            query,
            "metrics=installs&metrics=users&dimensions=country\
             &timeSpec.firstDate.year=2026&timeSpec.firstDate.month=1&timeSpec.firstDate.day=5\
             &timeSpec.lastDate.year=2026&timeSpec.lastDate.month=2&timeSpec.lastDate.day=28\
             &pageSize=10"
        );
    }

    #[test]
    fn 指標は何も指定しなければ空() {
        assert_eq!(MetricsQuery::default().to_query(), "");
    }

    #[test]
    fn 指標の値と続きのトークンはurlエスケープして別のパラメーターにしない() {
        let q = MetricsQuery {
            metrics: vec!["a b".into()],
            page_token: Some("x&y=z".into()),
            ..Default::default()
        };

        assert_eq!(q.to_query(), "metrics=a%20b&pageToken=x%26y%3Dz");
    }

    #[test]
    fn 指標の終了日だけでも分解して付ける() {
        let q = MetricsQuery {
            last_date: Some("2026-02-28".into()),
            ..Default::default()
        };

        assert_eq!(
            q.to_query(),
            "timeSpec.lastDate.year=2026&timeSpec.lastDate.month=2&timeSpec.lastDate.day=28"
        );
    }

    #[test]
    fn 指標の存在しない日付は黙って省く() {
        // 日付は引数の解析で検査済みの前提（ここへ届いた不正な値は付けない）
        let q = MetricsQuery {
            first_date: Some("2025-02-29".into()),
            last_date: Some("2026-1-1".into()),
            ..Default::default()
        };

        assert_eq!(q.to_query(), "");
    }

    #[test]
    fn 日付は存在するものだけ() {
        assert_eq!(parse_date("2024-02-29"), Some((2024, 2, 29)));
        assert_eq!(parse_date("2025-02-29"), None);
        assert_eq!(parse_date("2026-04-31"), None);
        assert_eq!(parse_date("2026-00-10"), None);
        assert_eq!(parse_date("2026-1-1"), None);
        assert_eq!(parse_date("abc"), None);
    }

    #[test]
    fn 公開の本文は指定した値だけで無指定なら本文なし() {
        assert_eq!(PublishOptions::default().to_body(), None);

        let body = PublishOptions {
            staged: true,
            deploy_percentage: Some(20),
            skip_review: true,
            block_on_warnings: true,
        }
        .to_body()
        .unwrap();

        let v: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(
            v,
            json!({
                "publishType": "STAGED_PUBLISH",
                "deployInfos": [{ "deployPercentage": 20 }],
                "skipReview": true,
                "blockOnWarnings": true
            })
        );
        let only = PublishOptions {
            skip_review: true,
            ..Default::default()
        }
        .to_body()
        .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&only).unwrap(),
            json!({ "skipReview": true })
        );
    }

    #[test]
    fn ロールバックの本文は指定時だけ戻し先と検証のみを入れる() {
        let plain = RollbackOptions {
            new_version: "2.0.0".into(),
            reason: "bad \"build\"".into(),
            target_version: None,
            validate_only: false,
        }
        .to_body();
        let full = RollbackOptions {
            new_version: "2.0.0".into(),
            reason: "r".into(),
            target_version: Some("1.0.0".into()),
            validate_only: true,
        }
        .to_body();

        assert_eq!(
            serde_json::from_str::<Value>(&plain).unwrap(),
            json!({ "newVersion": "2.0.0", "rollbackReason": "bad \"build\"" })
        );
        assert_eq!(
            serde_json::from_str::<Value>(&full).unwrap(),
            json!({
                "newVersion": "2.0.0", "rollbackReason": "r",
                "targetCrxVersion": "1.0.0", "validateOnly": true
            })
        );
    }

    #[test]
    fn 割合の本文() {
        assert_eq!(deploy_percentage_body(40), r#"{"deployPercentage":40}"#);
    }
}

mod upload_outcome {
    use super::*;

    #[test]
    fn 完了を確認できたときだけ成功() {
        for state in ["SUCCEEDED", "SUCCESS"] {
            assert_eq!(
                classify_upload(200, &json!({ "uploadState": state }).to_string()),
                UploadOutcome::Succeeded,
                "{state}"
            );
        }
        // itemError が null や空の配列なら「無い」とみなす
        assert_eq!(
            classify_upload(200, r#"{"uploadState":"SUCCEEDED","itemError":null}"#),
            UploadOutcome::Succeeded
        );
        assert_eq!(
            classify_upload(200, r#"{"uploadState":"SUCCEEDED","itemError":[]}"#),
            UploadOutcome::Succeeded
        );
    }

    #[test]
    fn 失敗は確定として扱う() {
        assert_eq!(
            classify_upload(200, r#"{"uploadState":"FAILED"}"#),
            UploadOutcome::Failed
        );
        assert_eq!(
            classify_upload(200, r#"{"uploadState":"NOT_FOUND"}"#),
            UploadOutcome::Failed
        );
        assert_eq!(
            classify_upload(400, r#"{"uploadState":"SUCCEEDED"}"#),
            UploadOutcome::Failed
        );
        // 5xx はサーバー側で処理済みかもしれないので、失敗と決めず未確認にする
        assert_eq!(classify_upload(500, ""), UploadOutcome::Unconfirmed);
        assert_eq!(
            classify_upload(503, r#"{"uploadState":"FAILED"}"#),
            UploadOutcome::Unconfirmed
        );
        assert_eq!(classify_upload(429, ""), UploadOutcome::Failed);
        assert_eq!(classify_upload(404, "not json"), UploadOutcome::Failed);
    }

    #[test]
    fn itemerrorが空でなければ成功の状態でも失敗() {
        for body in [
            r#"{"uploadState":"SUCCEEDED","itemError":[{"error_code":"X"}]}"#,
            r#"{"uploadState":"SUCCEEDED","itemError":"boom"}"#,
            r#"{"uploadState":"SUCCEEDED","itemError":{"a":1}}"#,
        ] {
            assert_eq!(classify_upload(200, body), UploadOutcome::Failed, "{body}");
        }
    }

    #[test]
    fn 処理中は成功にしない() {
        for state in ["IN_PROGRESS", "PROCESSING", "UPLOAD_IN_PROGRESS"] {
            assert_eq!(
                classify_upload(200, &json!({ "uploadState": state }).to_string()),
                UploadOutcome::Processing,
                "{state}"
            );
        }
    }

    #[test]
    fn 状態が無い_知らない値_解釈できない応答は未確認() {
        for body in [
            "{}",
            r#"{"uploadState":"SOMETHING_NEW"}"#,
            r#"{"uploadState":3}"#,
            r#"{"uploadState":null}"#,
            "",
            "<html>",
            "[]",
            r#""SUCCEEDED""#,
        ] {
            assert_eq!(
                classify_upload(200, body),
                UploadOutcome::Unconfirmed,
                "{body:?}"
            );
        }
        // 小文字は完了と認めない
        assert_eq!(
            classify_upload(200, r#"{"uploadState":"succeeded"}"#),
            UploadOutcome::Unconfirmed
        );
    }

    #[test]
    fn 状態の取り出し() {
        assert_eq!(
            upload_state_of(r#"{"uploadState":"FAILED"}"#).as_deref(),
            Some("FAILED")
        );
        assert_eq!(upload_state_of(r#"{"uploadState":1}"#), None);
        assert_eq!(upload_state_of("nope"), None);
    }

    #[test]
    fn ステータスの境界は199と300と499が失敗_200と299は本文で決まり_500から未確認() {
        let done = r#"{"uploadState":"SUCCEEDED"}"#;

        for (status, expected) in [
            (199, UploadOutcome::Failed),
            (200, UploadOutcome::Succeeded),
            (299, UploadOutcome::Succeeded),
            (300, UploadOutcome::Failed),
            (499, UploadOutcome::Failed),
            (500, UploadOutcome::Unconfirmed),
            (599, UploadOutcome::Unconfirmed),
        ] {
            assert_eq!(classify_upload(status, done), expected, "{status}");
        }
    }

    #[test]
    fn 失敗の状態は大文字小文字を区別し_小文字は未確認() {
        assert_eq!(
            classify_upload(200, r#"{"uploadState":"failed"}"#),
            UploadOutcome::Unconfirmed
        );
    }

    #[test]
    fn itemerrorが空の文字列やfalseでも空とはみなさず失敗() {
        // 「無い」とみなすのは null と空の配列だけ
        for body in [
            r#"{"uploadState":"SUCCEEDED","itemError":""}"#,
            r#"{"uploadState":"SUCCEEDED","itemError":false}"#,
            r#"{"uploadState":"SUCCEEDED","itemError":0}"#,
            r#"{"uploadState":"SUCCEEDED","itemError":{}}"#,
        ] {
            assert_eq!(classify_upload(200, body), UploadOutcome::Failed, "{body}");
        }
    }
}

mod summary {
    use super::*;

    #[test]
    fn 状態の要約は公開版と申請版と問題を示す() {
        let body = json!({
            "takenDown": false,
            "warned": true,
            "lastAsyncUploadState": "SUCCEEDED",
            "publishedItemRevisionStatus": {
                "state": "PUBLISHED",
                "distributionChannels": [{ "crxVersion": "1.0.0", "deployPercentage": 100 }]
            },
            "submittedItemRevisionStatus": {
                "state": "PENDING_REVIEW",
                "distributionChannels": [{ "crxVersion": "1.1.0", "deployPercentage": 10 }]
            }
        })
        .to_string();

        let s = summarize_status(&body).unwrap();

        for needle in [
            "SUCCEEDED",
            "PUBLISHED",
            "PENDING_REVIEW",
            "version=1.0.0",
            "version=1.1.0",
            "deploy=10%",
        ] {
            assert!(s.contains(needle), "{needle}\n{s}");
        }
        // 警告があれば「問題」として挙げる
        assert!(s.contains("warned"), "{s}");
    }

    #[test]
    fn 理由を取り出せなくても承認と読まれる書き方にしない() {
        let s = summarize_status(r#"{"takenDown":false}"#).unwrap();

        assert!(s.contains("自動では抽出できませんでした"), "{s}");
    }

    #[test]
    fn 拒否理由は再帰的に拾って重複させない() {
        let s = summarize_status(
            r#"{"publishedItemRevisionStatus":{"rejectionReason":"Bad icon","nested":{"violationDetail":["A","A"]}}}"#,
        )
        .unwrap();

        assert!(s.contains("rejectionReason: Bad icon"), "{s}");
        assert_eq!(s.matches("violationDetail: A").count(), 1, "{s}");
    }

    #[test]
    fn 解釈できない応答は要約なし() {
        assert_eq!(summarize_status("nope"), None);
        assert_eq!(summarize_status("[1]"), None);
    }

    const ISSUES_NONE: &str =
        "問題: 自動では抽出できませんでした。却下の理由などは生の応答で確かめてください";
    const POLICY_ACTION: &str = "ポリシー上の対応が必要です: 削除または警告の詳細をデベロッパー ダッシュボードで確認してください";

    /// 見出し付きの要約の全体（行は 1 行ずつ渡す）
    fn summary_of(lines: &[&str]) -> Option<String> {
        Some(format!("── 要約 ──\n{}", lines.join("\n")))
    }

    #[test]
    fn 空のオブジェクトは問題を抽出できなかったことだけを示す() {
        assert_eq!(summarize_status("{}"), summary_of(&[ISSUES_NONE]));
    }

    #[test]
    fn 削除済みはポリシー上の対応と理由を示す() {
        assert_eq!(
            summarize_status(r#"{"takenDown":true}"#),
            summary_of(&[
                "削除済み: true",
                POLICY_ACTION,
                "問題:",
                "  - takenDown: ポリシー違反でアイテムが削除されました",
            ])
        );
    }

    #[test]
    fn 警告ありはポリシー上の対応と理由を示す() {
        assert_eq!(
            summarize_status(r#"{"warned":true}"#),
            summary_of(&[
                "警告あり: true",
                POLICY_ACTION,
                "問題:",
                "  - warned: 未解決のポリシー警告があります",
            ])
        );
    }

    #[test]
    fn 全項目がそろえば決まった順に並べる() {
        let body = json!({
            "takenDown": true,
            "warned": true,
            "lastAsyncUploadState": "SUCCEEDED",
            "status": "ACTIVE",
            "crxVersion": "1.0",
            "deployPercentage": 5,
            "publishedItemRevisionStatus": { "state": "PUBLISHED" },
            "submittedItemRevisionStatus": { "state": "PENDING_REVIEW" }
        })
        .to_string();

        assert_eq!(
            summarize_status(&body),
            summary_of(&[
                "削除済み: true",
                "警告あり: true",
                "最後のアップロードの状態: SUCCEEDED",
                POLICY_ACTION,
                "状態: ACTIVE",
                "バージョン: 1.0",
                "配信: 5%",
                "公開版の状態: PUBLISHED",
                "申請版の状態: PENDING_REVIEW",
                "問題:",
                "  - takenDown: ポリシー違反でアイテムが削除されました",
                "  - warned: 未解決のポリシー警告があります",
            ])
        );
    }

    #[test]
    fn 状態の候補は先に挙げたキーを採る() {
        assert_eq!(
            summarize_status(r#"{"status":"A","state":"B","reviewStatus":"C","itemStatus":"D"}"#),
            summary_of(&["状態: A", ISSUES_NONE])
        );
        for key in ["state", "reviewStatus", "itemStatus"] {
            assert_eq!(
                summarize_status(&json!({ key: "V" }).to_string()),
                summary_of(&["状態: V", ISSUES_NONE]),
                "{key}"
            );
        }
    }

    #[test]
    fn バージョンと配信の候補は先に挙げたキーを採る() {
        assert_eq!(
            summarize_status(r#"{"crxVersion":"1","version":"2","publishedVersion":"3"}"#),
            summary_of(&["バージョン: 1", ISSUES_NONE])
        );
        for key in ["version", "publishedVersion"] {
            assert_eq!(
                summarize_status(&json!({ key: "V" }).to_string()),
                summary_of(&["バージョン: V", ISSUES_NONE]),
                "{key}"
            );
        }
        assert_eq!(
            summarize_status(r#"{"deployPercentage":10,"publishedDeployPercentage":20}"#),
            summary_of(&["配信: 10%", ISSUES_NONE])
        );
        assert_eq!(
            summarize_status(r#"{"publishedDeployPercentage":12.5}"#),
            summary_of(&["配信: 12.5%", ISSUES_NONE])
        );
    }

    #[test]
    fn 空の文字列や文字列と数値以外の値は拾わない() {
        assert_eq!(
            summarize_status(r#"{"status":"","version":true,"deployPercentage":[1],"state":null}"#),
            summary_of(&[ISSUES_NONE])
        );
    }

    #[test]
    fn 真偽値でない削除済みと警告は示さない() {
        assert_eq!(
            summarize_status(r#"{"takenDown":"true","warned":1}"#),
            summary_of(&[ISSUES_NONE])
        );
    }

    mod revision {
        use super::*;

        #[test]
        fn オブジェクトでない版は何も示さない() {
            for body in [
                r#"{"publishedItemRevisionStatus":null}"#,
                r#"{"publishedItemRevisionStatus":"PUBLISHED"}"#,
                r#"{"submittedItemRevisionStatus":["a"]}"#,
            ] {
                assert_eq!(summarize_status(body), summary_of(&[ISSUES_NONE]), "{body}");
            }
        }

        #[test]
        fn 状態だけの申請版() {
            assert_eq!(
                summarize_status(r#"{"submittedItemRevisionStatus":{"state":"PENDING_REVIEW"}}"#),
                summary_of(&["申請版の状態: PENDING_REVIEW", ISSUES_NONE])
            );
        }

        #[test]
        fn 空の状態は示さない() {
            assert_eq!(
                summarize_status(r#"{"publishedItemRevisionStatus":{"state":""}}"#),
                summary_of(&[ISSUES_NONE])
            );
        }

        #[test]
        fn チャネルが配列でなければ状態だけ示す() {
            assert_eq!(
                summarize_status(
                    r#"{"publishedItemRevisionStatus":{"state":"P","distributionChannels":{"crxVersion":"1"}}}"#
                ),
                summary_of(&["公開版の状態: P", ISSUES_NONE])
            );
        }

        #[test]
        fn 公開版と申請版のチャネルは版と配信を取り違えずに示す() {
            let body = json!({
                "publishedItemRevisionStatus": {
                    "distributionChannels": [{ "crxVersion": "1.0.0", "deployPercentage": 100 }]
                },
                "submittedItemRevisionStatus": {
                    "distributionChannels": [{ "crxVersion": "1.1.0", "deployPercentage": 10 }]
                }
            })
            .to_string();

            assert_eq!(
                summarize_status(&body),
                summary_of(&[
                    "公開版のチャネル 1: version=1.0.0, deploy=100%",
                    "申請版のチャネル 1: version=1.1.0, deploy=10%",
                    ISSUES_NONE,
                ])
            );
        }

        #[test]
        fn チャネルは版だけ_配信だけも示し_空と配列でない要素は飛ばすが番号は進む() {
            // 仕様: 番号は API の配列内の位置なので、飛ばしたチャネルも番号を進める（2 番目と 4 番目だけが出る）
            let body = json!({
                "publishedItemRevisionStatus": {
                    "distributionChannels": [1, { "crxVersion": 2 }, {}, { "deployPercentage": "50" }]
                }
            })
            .to_string();

            assert_eq!(
                summarize_status(&body),
                summary_of(&[
                    "公開版のチャネル 2: version=2",
                    "公開版のチャネル 4: deploy=50%",
                    ISSUES_NONE,
                ])
            );
        }
    }

    mod reasons {
        use super::*;

        /// 問題の行だけを取り出した全体（理由があれば `問題:` と各行、無ければ抽出できなかった行）
        fn issues(body: &str) -> Option<String> {
            let lines: Vec<String> = summarize_status(body)?
                .lines()
                .skip(1)
                .map(String::from)
                .collect();
            Some(lines.join("\n"))
        }

        fn found(reasons: &[&str]) -> Option<String> {
            let mut lines = vec!["問題:".to_string()];
            lines.extend(reasons.iter().map(|r| format!("  - {r}")));
            Some(lines.join("\n"))
        }

        #[test]
        fn 理由の文字列は前後の空白を除いて拾う() {
            assert_eq!(
                issues(r#"{"rejectionReason":"  Bad icon  "}"#),
                found(&["rejectionReason: Bad icon"])
            );
        }

        #[test]
        fn 空白だけの理由は拾わない() {
            assert_eq!(
                issues(r#"{"rejectionReason":"   "}"#),
                Some(ISSUES_NONE.to_string())
            );
        }

        #[test]
        fn キーは大文字小文字を区別せず部分一致で見る() {
            for key in [
                "Reason",
                "violationList",
                "REJECTION_NOTE",
                "warnings",
                "detailText",
                "errorMessage",
            ] {
                assert_eq!(
                    issues(&json!({ key: "x" }).to_string()),
                    found(&[&format!("{key}: x")]),
                    "{key}"
                );
            }
        }

        #[test]
        fn 理由らしくないキーの文字列は拾わない() {
            assert_eq!(
                issues(r#"{"title":"nope","note":"nope"}"#),
                Some(ISSUES_NONE.to_string())
            );
        }

        #[test]
        fn 理由の配列は空の文字列を飛ばして文字列だけを拾う() {
            assert_eq!(
                issues(r#"{"violations":["", " ", "A"," B "]}"#),
                found(&["violations: A", "violations: B"])
            );
        }

        #[test]
        fn 理由の配列の中のオブジェクトはさらにたどる() {
            assert_eq!(
                issues(r#"{"details":[{"message":"m"}]}"#),
                found(&["message: m"])
            );
        }

        #[test]
        fn 理由らしくないキーの配列と入れ物もたどる() {
            assert_eq!(
                issues(r#"{"items":[{"warning":"w"}],"box":{"reason":"r"}}"#),
                found(&["reason: r", "warning: w"])
            );
        }

        #[test]
        fn 理由らしいキーの値がオブジェクトならたどり_数値や真偽値は拾わない() {
            assert_eq!(
                issues(r#"{"message":{"detail":"d"}}"#),
                found(&["detail: d"])
            );
            assert_eq!(
                issues(r#"{"reason":5,"warning":true,"detail":null}"#),
                Some(ISSUES_NONE.to_string())
            );
        }

        #[test]
        fn 同じ理由は1つにまとめる() {
            assert_eq!(
                issues(r#"{"a":{"reason":"same"},"b":{"reason":"same"}}"#),
                found(&["reason: same"])
            );
        }

        /// 理由を持つ入れ物を `depth` 段の入れ子の奥に置いた本文（理由を持つ入れ物の深さが `depth`）
        fn nested(depth: usize) -> String {
            let mut value = json!({ "reason": "deep" });
            for _ in 0..depth {
                value = json!({ "n": value });
            }
            value.to_string()
        }

        #[test]
        fn 深さ6までの理由は拾い_7からは拾わない() {
            assert_eq!(issues(&nested(0)), found(&["reason: deep"]));
            assert_eq!(issues(&nested(6)), found(&["reason: deep"]));
            assert_eq!(issues(&nested(7)), Some(ISSUES_NONE.to_string()));
        }

        fn numbered(count: usize) -> String {
            let reasons: Vec<String> = (1..=count).map(|n| format!("r{n:02}")).collect();
            json!({ "reasons": reasons }).to_string()
        }

        #[test]
        fn 表示する理由は20件まで() {
            let twenty: Vec<String> = (1..=20).map(|n| format!("reasons: r{n:02}")).collect();
            let twenty: Vec<&str> = twenty.iter().map(String::as_str).collect();

            assert_eq!(issues(&numbered(20)), found(&twenty));
            assert_eq!(issues(&numbered(21)), found(&twenty));
        }
    }
}

mod hints {
    use super::*;

    #[test]
    fn 審査中は待つ案内で自動の取り消しを勧めない() {
        let h = error_hint(400, r#"{"error":{"message":"Item is in review"}}"#).unwrap();

        assert!(h.contains("審査が終わるのを待って"), "{h}");
        assert!(
            h.contains("利用者が望む場合だけ") && h.contains("cancel-submission --yes"),
            "{h}"
        );
    }

    #[test]
    fn 認証_重複版_上限_アイテムなしの助言() {
        assert!(error_hint(401, "").unwrap().contains("CWS_REFRESH_TOKEN"));
        assert!(error_hint(403, "").unwrap().contains("CWS_CLIENT_ID"));
        assert!(
            error_hint(409, "version already exists")
                .unwrap()
                .contains("manifest.json")
        );
        assert!(error_hint(429, "").unwrap().contains("クォータ"));
        assert!(error_hint(404, "").unwrap().contains("アイテム ID"));
        assert!(
            error_hint(404, "publisher not found")
                .unwrap()
                .contains("CWS_PUBLISHER_ID")
        );
        assert!(
            error_hint(404, "could not find handler")
                .unwrap()
                .contains("空か不正")
        );
    }

    #[test]
    fn 該当しなければ助言なし() {
        assert_eq!(error_hint(500, "internal"), None);
        assert_eq!(error_hint(200, "{}"), None);
    }

    /// 助言の全文（辞書のキーで指す）
    fn authentication() -> Option<String> {
        Some(edictora::trs!("api.hint_authentication_failed").to_string())
    }
    fn in_review() -> Option<String> {
        Some(edictora::trs!("api.hint_in_review").to_string())
    }
    fn item_id_malformed() -> Option<String> {
        Some(edictora::trs!("api.hint_item_id_malformed").to_string())
    }
    fn item_not_found() -> Option<String> {
        Some(edictora::trs!("api.hint_item_not_found").to_string())
    }
    fn publisher_not_found() -> Option<String> {
        Some(edictora::trs!("api.hint_publisher_not_found").to_string())
    }
    fn rate_limited() -> Option<String> {
        Some(edictora::trs!("api.hint_rate_limited").to_string())
    }
    fn version_exists() -> Option<String> {
        Some(edictora::trs!("api.hint_version_exists").to_string())
    }

    #[test]
    fn アイテムidが不正な助言はほかのどの助言より先() {
        for status in [401, 404, 429] {
            assert_eq!(
                error_hint(status, "Could Not Find Handler for publisher not found"),
                item_id_malformed(),
                "{status}"
            );
        }
    }

    #[test]
    fn 発行者が見つからない助言はnot_foundかno_publisherのときで_認証と404より先() {
        for (status, body) in [
            (404, "publisher not found"),
            (401, "Publisher Not Found"),
            (400, "no publisher for this account"),
        ] {
            assert_eq!(error_hint(status, body), publisher_not_found(), "{body}");
        }
        // 発行者の語だけでは発行者の助言にしない（404 なら一般の助言）
        assert_eq!(error_hint(404, "publisher"), item_not_found());
        assert_eq!(error_hint(400, "publisher"), None);
    }

    #[test]
    fn 認証の助言はステータス401と403と各語で出る() {
        for (status, body) in [
            (401, ""),
            (403, ""),
            (400, "invalid_grant"),
            (400, "Unauthorized"),
            (400, "Invalid Credentials"),
            (400, "insufficient permission to edit"),
        ] {
            assert_eq!(
                error_hint(status, body),
                authentication(),
                "{status} {body}"
            );
        }
    }

    #[test]
    fn 認証の助言は審査中や上限より先() {
        assert_eq!(error_hint(401, "item is in review"), authentication());
        assert_eq!(error_hint(403, "quota"), authentication());
    }

    #[test]
    fn 審査中の助言は各語で出て_上限や404より先() {
        for body in [
            "in review",
            "Pending Review",
            "being reviewed",
            "not updatable",
            "ITEM_NOT_UPDATABLE",
            "review in progress",
        ] {
            assert_eq!(error_hint(400, body), in_review(), "{body}");
        }
        assert_eq!(error_hint(429, "in review"), in_review());
        assert_eq!(error_hint(404, "in review"), in_review());
    }

    #[test]
    fn 版の重複の助言は各語と_versionとconflictの組で出る() {
        for body in [
            "version already exists",
            "this package has already been uploaded",
            "Duplicate Version",
            "version conflict",
            "Conflict in VERSION",
        ] {
            assert_eq!(error_hint(409, body), version_exists(), "{body}");
        }
        // 片方の語だけでは出さない
        assert_eq!(error_hint(409, "conflict"), None);
        assert_eq!(error_hint(400, "version"), None);
    }

    #[test]
    fn 上限の助言は429と各語で出て_404より先() {
        for (status, body) in [
            (429, ""),
            (400, "quota exceeded"),
            (400, "Rate Limit"),
            (400, "too many requests"),
            (404, "quota"),
        ] {
            assert_eq!(error_hint(status, body), rate_limited(), "{status} {body}");
        }
    }

    #[test]
    fn アイテムなしの助言は404かnot_foundの本文で出る() {
        assert_eq!(error_hint(404, ""), item_not_found());
        assert_eq!(error_hint(200, "Item NOT FOUND"), item_not_found());
        assert_eq!(error_hint(410, "gone"), None);
    }
}

mod token {
    use super::*;

    #[test]
    fn 想定どおりの応答だけを受け付ける() {
        let token = parse_token_response(
            r#"{"access_token":"tok","expires_in":3599,"token_type":"Bearer"}"#,
        )
        .unwrap();

        assert_eq!(token.expose(), "tok");
    }

    #[test]
    fn 形が違えば本文を出さずに想定外の応答で失敗する() {
        for body in [
            r#"{"access_token":"","expires_in":3599}"#,
            r#"{"access_token":"x"}"#,
            r#"{"access_token":"x","expires_in":"3599"}"#,
            r#"{"access_token":5,"expires_in":3599}"#,
            "[]",
            "<html>secret-page</html>",
            "",
        ] {
            let message = parse_token_response(body).unwrap_err().to_string();

            assert!(message.contains("想定外"), "{body:?}: {message}");
            assert!(!message.contains("secret-page"), "{message}");
        }
    }

    #[test]
    fn デバッグ表示は値を出さない() {
        let token = parse_token_response(r#"{"access_token":"super-secret-token","expires_in":1}"#)
            .unwrap();

        assert!(!format!("{token:?}").contains("super-secret-token"));
    }
}

mod environment {
    use super::*;

    fn env(
        client_id: Option<&str>,
        secret: Option<&str>,
        refresh: Option<&str>,
        publisher: Option<&str>,
    ) -> CwsEnv {
        CwsEnv {
            client_id: client_id.map(String::from),
            client_secret: secret.map(String::from),
            refresh_token: refresh.map(String::from),
            publisher_id: publisher.map(String::from),
        }
    }

    #[test]
    fn 不足は変数の名前だけを並べる() {
        let message = env(Some("id-VALUE"), None, Some("  "), Some("pub-VALUE"))
            .credentials()
            .unwrap_err()
            .to_string();

        assert!(
            message.contains(ENV_CLIENT_SECRET) && message.contains(ENV_REFRESH_TOKEN),
            "{message}"
        );
        assert!(
            !message.contains(ENV_CLIENT_ID) && !message.contains(ENV_PUBLISHER_ID),
            "{message}"
        );
        assert!(!message.contains("VALUE"), "{message}");
    }

    #[test]
    fn 発行者idの形式が不正なら値を出さずに誤りにする() {
        let message = env(
            Some("a"),
            Some("b"),
            Some("c"),
            Some("bad/../publisher?x=1"),
        )
        .credentials()
        .unwrap_err()
        .to_string();

        assert!(message.contains(ENV_PUBLISHER_ID), "{message}");
        assert!(
            !message.contains("bad/") && !message.contains("publisher?"),
            "{message}"
        );
    }

    #[test]
    fn 発行者idの許可する文字() {
        assert!(is_valid_publisher_id("abc-DEF_123.x"));
        assert!(is_valid_publisher_id(&"a".repeat(128)));
        assert!(!is_valid_publisher_id(&"a".repeat(129)));
        for bad in [
            "", "a/b", "a b", "a?b", "a#b", "日本", "a\nb", "a%2fb", "me", "ME", "Me", "abc",
            "1234567",
        ] {
            assert!(!is_valid_publisher_id(bad), "{bad:?}");
        }
    }

    #[test]
    fn 別名のmeや短すぎる値は受け付けず実際のidが必要と示す() {
        for bad in ["me", "ME", " Me ", "abc", "1234567"] {
            let message = env(Some("a"), Some("b"), Some("c"), Some(bad))
                .credentials()
                .unwrap_err()
                .to_string();

            assert!(
                message.contains(ENV_PUBLISHER_ID) && message.contains("実際の発行者 ID"),
                "{bad:?}: {message}"
            );
        }
        assert!(
            env(Some("a"), Some("b"), Some("c"), Some("12345678"))
                .credentials()
                .is_ok()
        );
    }

    #[test]
    fn そろっていれば前後の空白を除いて認証情報にする() {
        let c = env(Some(" id "), Some("s"), Some("r"), Some(" publisher-1 "))
            .credentials()
            .unwrap();

        assert_eq!(
            (c.client_id.as_str(), c.publisher_id.as_str()),
            ("id", "publisher-1")
        );
        assert_eq!(format!("{c:?}"), "CwsCredentials(<redacted>)");
    }

    #[test]
    fn デバッグ表示は値を出さない() {
        let e = env(
            Some("CLIENT-ID-VALUE"),
            Some("SECRET-VALUE"),
            Some("REFRESH-VALUE"),
            Some("PUB-VALUE"),
        );

        let debug = format!("{e:?}");

        for value in [
            "CLIENT-ID-VALUE",
            "SECRET-VALUE",
            "REFRESH-VALUE",
            "PUB-VALUE",
        ] {
            assert!(!debug.contains(value), "{debug}");
        }
    }

    #[test]
    fn 接続先は本番の固定値でループバックは127_0_0_1だけ() {
        let production = format!("{:?}", CwsEndpoints::production());
        let loopback = format!("{:?}", CwsEndpoints::loopback(4321));

        assert!(
            production.contains("chromewebstore.googleapis.com"),
            "{production}"
        );
        assert!(production.contains("oauth2.googleapis.com"), "{production}");
        assert!(
            loopback.contains("127.0.0.1") && loopback.contains("4321"),
            "{loopback}"
        );
        assert!(!loopback.contains("googleapis"), "{loopback}");
    }
}

mod redaction {
    use super::*;

    fn redactor() -> SecretRedactor {
        let mut r = SecretRedactor::new();
        r.add_publisher("my-publisher-123");
        for s in [
            "client-id-abc",
            "client-secret-xyz",
            "1//refresh-token-qqq",
            "ya29.access-token-www",
        ] {
            r.add_secret(s);
        }
        r
    }

    #[test]
    fn 秘密と発行者idを伏せる() {
        let text = "id=client-id-abc secret=client-secret-xyz refresh=1//refresh-token-qqq access=ya29.access-token-www pub=my-publisher-123";

        let out = redactor().apply(text);

        for value in [
            "client-id-abc",
            "client-secret-xyz",
            "refresh-token-qqq",
            "access-token-www",
            "my-publisher-123",
        ] {
            assert!(!out.contains(value), "{value}: {out}");
        }
        assert!(
            out.contains("<secret>") && out.contains("<publisher>"),
            "{out}"
        );
    }

    #[test]
    fn urlの発行者部分は登録していなくても伏せる() {
        let out = SecretRedactor::new()
            .apply("GET https://x/v2/publishers/some-other-publisher/items/abc:fetchStatus");

        assert!(!out.contains("some-other-publisher"), "{out}");
        assert!(out.contains("publishers/<publisher>"), "{out}");
    }

    #[test]
    fn 長い値を先に置き換えて断片を残さない() {
        let mut r = SecretRedactor::new();
        r.add_secret("abc");
        r.add_secret("abcdef-longer");

        let out = r.apply("value=abcdef-longer end");

        assert_eq!(out, "value=<secret> end");
    }

    #[test]
    fn 実際の長さの発行者idなら周囲の単語を壊さない() {
        let mut r = SecretRedactor::new();
        r.add_publisher("0123abcd-publisher");

        assert_eq!(
            r.apply("name: me, home, game 0123abcd-publisher"),
            "name: me, home, game <publisher>"
        );
    }

    #[test]
    fn 空の値は登録しても何も壊さない() {
        let mut r = SecretRedactor::new();
        r.add_secret("");
        r.add_publisher("");

        assert_eq!(r.apply("plain text"), "plain text");
    }

    #[test]
    fn デバッグ表示は登録した値を出さない() {
        let debug = format!("{:?}", redactor());

        for value in [
            "client-id-abc",
            "client-secret-xyz",
            "refresh-token-qqq",
            "my-publisher-123",
        ] {
            assert!(!debug.contains(value), "{debug}");
        }
    }
}
