//! Windows の CNG（bcrypt.dll）を直接宣言して使うハッシュ・HMAC・乱数。
//!
//! 依存を増やさないため、Windows API を直接宣言する。パッケージと画素のハッシュ（`update/hash.rs`）と
//! AMO の JWT の署名（`amo_api/jwt.rs`）が共有する。

pub(crate) use sys::{Algorithm, Hasher, random};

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

    #[derive(Clone, Copy)]
    pub enum Algorithm {
        Sha1,
        Sha256,
    }

    impl Algorithm {
        fn id(self) -> &'static str {
            match self {
                Algorithm::Sha1 => "SHA1",
                Algorithm::Sha256 => "SHA256",
            }
        }

        fn len(self) -> usize {
            match self {
                Algorithm::Sha1 => 20,
                Algorithm::Sha256 => 32,
            }
        }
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

    /// 1 つのハッシュ（または HMAC）の計算（drop でハンドルを閉じる）
    pub struct Hasher {
        algorithm: Handle,
        hash: Handle,
        kind: Algorithm,
    }

    impl Hasher {
        /// `hmac_key` を渡すと HMAC になる。鍵の長さが u32 に収まることは呼び出し側が確かめる
        pub fn new(kind: Algorithm, hmac_key: Option<&[u8]>) -> io::Result<Hasher> {
            let id: Vec<u16> = kind.id().encode_utf16().chain(std::iter::once(0)).collect();
            let provider_flags = if hmac_key.is_some() {
                BCRYPT_ALG_HANDLE_HMAC_FLAG
            } else {
                0
            };
            // 鍵がない・空のときは null と 0 を渡す
            let key = hmac_key.unwrap_or_default();
            let key_ptr = if key.is_empty() { null() } else { key.as_ptr() };
            let key_len = u32::try_from(key.len()).expect("鍵の長さは呼び出し側が検査する");
            let mut hasher = Hasher {
                algorithm: null_mut(),
                hash: null_mut(),
                kind,
            };
            // SAFETY: id は NUL 終端の UTF-16、algorithm は書き込み先の変数
            check(
                unsafe {
                    BCryptOpenAlgorithmProvider(
                        &mut hasher.algorithm,
                        id.as_ptr(),
                        null(),
                        provider_flags,
                    )
                },
                "BCryptOpenAlgorithmProvider",
            )?;
            // SAFETY: ハッシュオブジェクトの領域は CNG に任せる（null・0 は Windows 7 以降で可）。
            // key_ptr は key_len バイトの読み取り領域（鍵がないときは null と 0）
            check(
                unsafe {
                    BCryptCreateHash(
                        hasher.algorithm,
                        &mut hasher.hash,
                        null_mut(),
                        0,
                        key_ptr,
                        key_len,
                        0,
                    )
                },
                "BCryptCreateHash",
            )?;
            Ok(hasher)
        }

        pub fn update(&mut self, data: &[u8]) -> io::Result<()> {
            // u32 を超える長さは分けて渡す
            for chunk in data.chunks(u32::MAX as usize) {
                // SAFETY: chunk は有効な読み取り領域
                check(
                    unsafe { BCryptHashData(self.hash, chunk.as_ptr(), chunk.len() as u32, 0) },
                    "BCryptHashData",
                )?;
            }
            Ok(())
        }

        pub fn finish(&mut self) -> io::Result<Vec<u8>> {
            let mut out = vec![0u8; self.kind.len()];
            // SAFETY: out はハッシュ長ちょうどの書き込み可能な領域
            check(
                unsafe { BCryptFinishHash(self.hash, out.as_mut_ptr(), out.len() as u32, 0) },
                "BCryptFinishHash",
            )?;
            Ok(out)
        }
    }

    impl Drop for Hasher {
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

    /// OS の乱数で `buffer` を埋める
    pub fn random(buffer: &mut [u8]) -> io::Result<()> {
        // u32 を超える長さは分けて渡す
        for chunk in buffer.chunks_mut(u32::MAX as usize) {
            // SAFETY: chunk は書き込み可能な領域。提供者ハンドルは null（システム既定の RNG を指定する旗と組）
            check(
                unsafe {
                    BCryptGenRandom(
                        null_mut(),
                        chunk.as_mut_ptr(),
                        chunk.len() as u32,
                        BCRYPT_USE_SYSTEM_PREFERRED_RNG,
                    )
                },
                "BCryptGenRandom",
            )?;
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod sys {
    use std::io;

    #[derive(Clone, Copy)]
    pub enum Algorithm {
        Sha1,
        Sha256,
    }

    pub struct Hasher;

    fn unsupported() -> io::Error {
        io::Error::other(crate::trs!(
            "update.hash_computation_is_available_only_on_windows"
        ))
    }

    impl Hasher {
        pub fn new(_kind: Algorithm, _hmac_key: Option<&[u8]>) -> io::Result<Hasher> {
            Err(unsupported())
        }
        pub fn update(&mut self, _data: &[u8]) -> io::Result<()> {
            Ok(())
        }
        pub fn finish(&mut self) -> io::Result<Vec<u8>> {
            Ok(Vec::new())
        }
    }

    pub fn random(_buffer: &mut [u8]) -> io::Result<()> {
        Err(unsupported())
    }
}
