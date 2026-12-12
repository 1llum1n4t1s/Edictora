//! AMO（addons.mozilla.org）の API 認証に使う JWT（HS256）の作成。
//!
//! AMO は API ごとに、発行者（`iss`）と秘密を HS256 で署名した短命の JWT を `Authorization: JWT <token>` で受け取る。
//! 依存を増やさないため、HMAC-SHA256 は `update/hash.rs` と同じ Windows の CNG（bcrypt.dll）を直接宣言して使い、
//! base64url は自前、乱数は `BCryptGenRandom` を使う。
//!
//! - ヘッダーは `{"alg":"HS256","typ":"JWT"}` 固定。ペイロードは `iss`・`jti`（毎回違う）・`iat`・`exp`（`iat` の 60 秒後）。
//! - 時刻と乱数は引数で注入できる（[`create_jwt`] は純粋な計算。[`system_unix_time`]・[`system_random`] が本番の供給元）。
//!   テストは RFC 4231 の HMAC の試験値と、固定入力の JWT で確かめる。
//! - 秘密は引数の借用だけで持ち、値をエラー文に出さない。

use std::io;

/// JWT の有効期間（秒）。AMO は 5 分以内を求める。短くして漏れた場合の被害を抑える
pub const JWT_LIFETIME_SECONDS: u64 = 60;

/// `jti` に使う乱数のバイト数（16 進で 32 文字）
pub const JTI_RANDOM_BYTES: usize = 16;

/// 固定のヘッダー
const HEADER_JSON: &str = r#"{"alg":"HS256","typ":"JWT"}"#;

/// base64url（RFC 4648 の URL 安全な文字、パディングなし）
pub fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(chunk.get(1).copied().unwrap_or(0));
        let b2 = u32::from(chunk.get(2).copied().unwrap_or(0));
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[(n >> 6) as usize & 63] as char);
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[n as usize & 63] as char);
        }
    }
    out
}

/// 小文字の 16 進
pub fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// JWT を作る（純粋な計算）。`issued_at` は UNIX 秒、`jti` は毎回違う識別子。
/// 署名の計算に失敗したときだけ Err（CNG の失敗）
pub fn create_jwt(issuer: &str, secret: &str, issued_at: u64, jti: &str) -> io::Result<String> {
    let header = base64url(HEADER_JSON.as_bytes());
    // 文字列の値は JSON として正しく escape する（issuer・jti は呼び出し側が検査済みだが、念のため）
    let payload = format!(
        "{{\"iss\":{},\"jti\":{},\"iat\":{},\"exp\":{}}}",
        json_string(issuer),
        json_string(jti),
        issued_at,
        issued_at + JWT_LIFETIME_SECONDS
    );
    let signing_input = format!("{header}.{}", base64url(payload.as_bytes()));
    let signature = hmac_sha256(secret.as_bytes(), signing_input.as_bytes())?;
    Ok(format!("{signing_input}.{}", base64url(&signature)))
}

fn json_string(value: &str) -> String {
    serde_json::to_string(value).expect("文字列の JSON 化は失敗しない")
}

/// 時刻と乱数を注入して JWT を作る（`jti` は乱数 16 バイトの 16 進）
pub fn create_jwt_with(
    issuer: &str,
    secret: &str,
    now: &dyn Fn() -> u64,
    random: &dyn Fn(&mut [u8]) -> io::Result<()>,
) -> io::Result<String> {
    let mut buffer = [0u8; JTI_RANDOM_BYTES];
    random(&mut buffer)?;
    create_jwt(issuer, secret, now(), &to_hex(&buffer))
}

/// 現在の UNIX 秒（本番の時刻の供給元）
pub fn system_unix_time() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// OS の乱数で `buffer` を埋める（本番の乱数の供給元。`BCryptGenRandom`）
pub fn system_random(buffer: &mut [u8]) -> io::Result<()> {
    sys::random(buffer)
}

/// HMAC-SHA256（Windows の CNG）
pub fn hmac_sha256(key: &[u8], message: &[u8]) -> io::Result<[u8; 32]> {
    sys::hmac_sha256(key, message)
}

#[cfg(windows)]
mod sys {
    use std::ffi::c_void;
    use std::io;
    use std::ptr::{null, null_mut};

    type Handle = *mut c_void;

    /// アルゴリズム提供者を HMAC 用に開く旗
    const BCRYPT_ALG_HANDLE_HMAC_FLAG: u32 = 0x0000_0008;
    /// 乱数の提供者を指定せず、システム既定の RNG を使う旗
    const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x0000_0002;

    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptOpenAlgorithmProvider(
            algorithm: *mut Handle,
            alg_id: *const u16,
            implementation: *const u16,
            flags: u32,
        ) -> i32;
        fn BCryptCloseAlgorithmProvider(algorithm: Handle, flags: u32) -> i32;
        fn BCryptCreateHash(
            algorithm: Handle,
            hash: *mut Handle,
            hash_object: *mut u8,
            hash_object_len: u32,
            secret: *const u8,
            secret_len: u32,
            flags: u32,
        ) -> i32;
        fn BCryptHashData(hash: Handle, input: *const u8, input_len: u32, flags: u32) -> i32;
        fn BCryptFinishHash(hash: Handle, output: *mut u8, output_len: u32, flags: u32) -> i32;
        fn BCryptDestroyHash(hash: Handle) -> i32;
        fn BCryptGenRandom(algorithm: Handle, buffer: *mut u8, len: u32, flags: u32) -> i32;
    }

    fn check(status: i32, api: &str) -> io::Result<()> {
        // NTSTATUS は 0 以上が成功
        if status >= 0 {
            Ok(())
        } else {
            Err(io::Error::other(crate::tr!(
                "update.hash_computation_failed_ntstatus_0x",
                status = format!("{:08X}", status as u32),
                api = api
            )))
        }
    }

    /// 開いた CNG のハンドル（drop で閉じる）
    struct Hmac {
        algorithm: Handle,
        hash: Handle,
    }

    impl Drop for Hmac {
        fn drop(&mut self) {
            // SAFETY: それぞれ CNG が返した有効なハンドルを 1 回だけ閉じる
            unsafe {
                if !self.hash.is_null() {
                    BCryptDestroyHash(self.hash);
                }
                if !self.algorithm.is_null() {
                    BCryptCloseAlgorithmProvider(self.algorithm, 0);
                }
            }
        }
    }

    pub fn hmac_sha256(key: &[u8], message: &[u8]) -> io::Result<[u8; 32]> {
        let id: Vec<u16> = "SHA256".encode_utf16().chain(std::iter::once(0)).collect();
        let key_len = u32::try_from(key.len())
            .map_err(|_| io::Error::other(crate::trs!("amo.the_signing_key_is_too_long")))?;
        let mut state = Hmac {
            algorithm: null_mut(),
            hash: null_mut(),
        };
        // SAFETY: id は NUL 終端の UTF-16、algorithm は書き込み先の変数
        check(
            unsafe {
                BCryptOpenAlgorithmProvider(
                    &mut state.algorithm,
                    id.as_ptr(),
                    null(),
                    BCRYPT_ALG_HANDLE_HMAC_FLAG,
                )
            },
            "BCryptOpenAlgorithmProvider",
        )?;
        let key_ptr = if key.is_empty() { null() } else { key.as_ptr() };
        // SAFETY: ハッシュオブジェクトの領域は CNG に任せる。key は key_len バイトの読み取り領域
        check(
            unsafe {
                BCryptCreateHash(
                    state.algorithm,
                    &mut state.hash,
                    null_mut(),
                    0,
                    key_ptr,
                    key_len,
                    0,
                )
            },
            "BCryptCreateHash",
        )?;
        // u32 を超える長さは分けて渡す
        for chunk in message.chunks(u32::MAX as usize) {
            // SAFETY: chunk は有効な読み取り領域
            check(
                unsafe { BCryptHashData(state.hash, chunk.as_ptr(), chunk.len() as u32, 0) },
                "BCryptHashData",
            )?;
        }
        let mut out = [0u8; 32];
        // SAFETY: out は SHA-256 の出力長ちょうどの書き込み可能な領域
        check(
            unsafe { BCryptFinishHash(state.hash, out.as_mut_ptr(), out.len() as u32, 0) },
            "BCryptFinishHash",
        )?;
        Ok(out)
    }

    pub fn random(buffer: &mut [u8]) -> io::Result<()> {
        let len = u32::try_from(buffer.len())
            .map_err(|_| io::Error::other(crate::trs!("amo.the_signing_key_is_too_long")))?;
        // SAFETY: buffer は len バイトの書き込み可能な領域。提供者ハンドルは null（システム既定の RNG を指定する旗と組）
        check(
            unsafe {
                BCryptGenRandom(
                    null_mut(),
                    buffer.as_mut_ptr(),
                    len,
                    BCRYPT_USE_SYSTEM_PREFERRED_RNG,
                )
            },
            "BCryptGenRandom",
        )
    }
}

#[cfg(not(windows))]
mod sys {
    use std::io;

    pub fn hmac_sha256(_key: &[u8], _message: &[u8]) -> io::Result<[u8; 32]> {
        Err(io::Error::other(crate::trs!(
            "update.hash_computation_is_available_only_on_windows"
        )))
    }

    pub fn random(_buffer: &mut [u8]) -> io::Result<()> {
        Err(io::Error::other(crate::trs!(
            "update.hash_computation_is_available_only_on_windows"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        to_hex(bytes)
    }

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    // RFC 4231 の試験値（HMAC-SHA-256）
    #[test]
    fn rfc4231_ケース1() {
        let key = [0x0b; 20];
        assert_eq!(
            hex(&hmac_sha256(&key, b"Hi There").unwrap()),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
    }

    #[test]
    fn rfc4231_ケース2() {
        assert_eq!(
            hex(&hmac_sha256(b"Jefe", b"what do ya want for nothing?").unwrap()),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn rfc4231_ケース3() {
        let key = [0xaa; 20];
        let data = [0xdd; 50];
        assert_eq!(
            hex(&hmac_sha256(&key, &data).unwrap()),
            "773ea91e36800e46854db8ebd09181a72959098b3ef8c122d9635514ced565fe"
        );
    }

    #[test]
    fn rfc4231_ケース4() {
        let key = unhex("0102030405060708090a0b0c0d0e0f10111213141516171819");
        let data = [0xcd; 50];
        assert_eq!(
            hex(&hmac_sha256(&key, &data).unwrap()),
            "82558a389a443c0ea4cc819899f2083a85f0faa3e578f8077a2e3ff46729665b"
        );
    }

    #[test]
    fn rfc4231_ケース6_ブロック長より長い鍵() {
        let key = [0xaa; 131];
        assert_eq!(
            hex(&hmac_sha256(
                &key,
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )
            .unwrap()),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn rfc4231_ケース7_長い鍵と長い本文() {
        let key = [0xaa; 131];
        let data = b"This is a test using a larger than block-size key and a larger than block-size data. The key needs to be hashed before being used by the HMAC algorithm.";
        assert_eq!(
            hex(&hmac_sha256(&key, data).unwrap()),
            "9b09ffa71b942fcb27635fbcd5b0e944bfdc63644f0713938a7f51535c3a35e2"
        );
    }

    #[test]
    fn base64urlはrfc4648の試験値でパディングなし() {
        assert_eq!(base64url(b""), "");
        assert_eq!(base64url(b"f"), "Zg");
        assert_eq!(base64url(b"fo"), "Zm8");
        assert_eq!(base64url(b"foo"), "Zm9v");
        assert_eq!(base64url(b"foob"), "Zm9vYg");
        assert_eq!(base64url(b"fooba"), "Zm9vYmE");
        assert_eq!(base64url(b"foobar"), "Zm9vYmFy");
        // + と / ではなく - と _ を使う
        assert_eq!(base64url(&[0xfb, 0xff, 0xfe]), "-__-");
    }

    #[test]
    fn 固定入力のjwtは期待の文字列になる() {
        // 値は Bun（node:crypto の HMAC）で独立に計算したもの
        let token = create_jwt(
            "user:12345:67",
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            1_700_000_000,
            "00112233445566778899aabbccddeeff",
        )
        .unwrap();
        assert_eq!(token, FIXED_JWT);
    }

    // 公開してよい試験用の固定値（鍵は上のテストに書いたダミー）。秘密ではない
    const FIXED_JWT: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJpc3MiOiJ1c2VyOjEyMzQ1OjY3IiwianRpIjoiMDAxMTIyMzM0NDU1NjY3Nzg4OTlhYWJiY2NkZGVlZmYiLCJpYXQiOjE3MDAwMDAwMDAsImV4cCI6MTcwMDAwMDA2MH0.4TTZCTeMBUXZpwcnLIfO6cTxCFV5qxpjqHXN4im86bM"; // gitleaks:allow

    #[test]
    fn jwtのペイロードはexpがiatの60秒後() {
        let token = create_jwt("user:1:2-aaaa", "s".repeat(32).as_str(), 100, "j").unwrap();
        let parts: Vec<&str> = token.split('.').collect();
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[0], "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9");
        // ペイロードを base64url から戻す（テスト用の最小実装）
        let payload = String::from_utf8(decode_base64url(parts[1])).unwrap();
        assert_eq!(
            payload,
            r#"{"iss":"user:1:2-aaaa","jti":"j","iat":100,"exp":160}"#
        );
    }

    fn decode_base64url(s: &str) -> Vec<u8> {
        let value = |c: u8| match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            _ => panic!("不正な文字"),
        };
        let mut out = Vec::new();
        for chunk in s.as_bytes().chunks(4) {
            let mut n = 0u32;
            for (i, c) in chunk.iter().enumerate() {
                n |= u32::from(value(*c)) << (18 - 6 * i);
            }
            out.push((n >> 16) as u8);
            if chunk.len() > 2 {
                out.push((n >> 8) as u8);
            }
            if chunk.len() > 3 {
                out.push(n as u8);
            }
        }
        out
    }

    #[test]
    fn 注入した時刻と乱数からjtiと時刻が決まる() {
        let token = create_jwt_with(
            "user:1:2-aaaa",
            &"s".repeat(32),
            &|| 500,
            &|buf: &mut [u8]| {
                buf.fill(0xab);
                Ok(())
            },
        )
        .unwrap();
        let payload =
            String::from_utf8(decode_base64url(token.split('.').nth(1).unwrap())).unwrap();
        assert_eq!(
            payload,
            r#"{"iss":"user:1:2-aaaa","jti":"abababababababababababababababab","iat":500,"exp":560}"#
        );
    }

    #[test]
    fn 乱数が失敗したらjwtを作らない() {
        let result = create_jwt_with(
            "user:1:2-aaaa",
            &"s".repeat(32),
            &|| 0,
            &|_: &mut [u8]| Err(io::Error::other("x")),
        );
        assert!(result.is_err());
    }

    #[test]
    fn システムの乱数は呼ぶたびに違う値を返す() {
        let mut a = [0u8; 16];
        let mut b = [0u8; 16];
        system_random(&mut a).unwrap();
        system_random(&mut b).unwrap();
        assert_ne!(a, b);
        assert_ne!(a, [0u8; 16]);
    }

    #[test]
    fn システムの時刻は2024年以降() {
        assert!(system_unix_time() > 1_704_067_200);
    }
}
