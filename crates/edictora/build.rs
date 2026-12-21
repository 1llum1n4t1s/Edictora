//! exe（edictora / edictora-updater）にアプリアイコン `icon/app.ico` を埋め込む。
//!
//! MSVC の link.exe は `.res` をそのまま入力にできるので、rc.exe や crate を使わずに
//! ICO から `.res`（RT_ICON と RT_GROUP_ICON だけ）を組み立てて bin のリンクに渡す。

use std::{env, fs, path::PathBuf};

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;

fn main() {
    let icon = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../../icon/app.ico");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", icon.display());
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }

    let ico = fs::read(&icon).expect("icon/app.ico を読めません");
    let u16_at = |at: usize| u16::from_le_bytes(ico[at..at + 2].try_into().unwrap());
    let u32_at = |at: usize| u32::from_le_bytes(ico[at..at + 4].try_into().unwrap()) as usize;

    let mut res = Vec::new();
    // 32 ビット形式の .res は、先頭に空のリソースを 1 つ置く
    push_resource(&mut res, 0, 0, &[]);

    let count = u16_at(4);
    // GRPICONDIR: ICONDIR の各項目の末尾（ファイル内の位置）を、リソース ID に置き換えたもの
    let mut group = ico[..6].to_vec();
    for (index, id) in (1..=count).enumerate() {
        let entry = 6 + 16 * index;
        let (size, offset) = (u32_at(entry + 8), u32_at(entry + 12));
        push_resource(&mut res, RT_ICON, id, &ico[offset..offset + size]);
        group.extend_from_slice(&ico[entry..entry + 12]);
        group.extend_from_slice(&id.to_le_bytes());
    }
    // エクスプローラーは ID が最小のグループをファイルのアイコンにする
    push_resource(&mut res, RT_GROUP_ICON, 1, &group);

    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("app_icon.res");
    fs::write(&out, res).expect("app_icon.res を書けません");
    println!("cargo:rustc-link-arg-bins={}", out.display());
}

/// 種類と名前を番号で指すリソースを 1 件足す（ヘッダーは 32 バイト固定、本文は 4 バイト境界）。
fn push_resource(res: &mut Vec<u8>, kind: u16, name: u16, data: &[u8]) {
    res.extend_from_slice(&(data.len() as u32).to_le_bytes());
    res.extend_from_slice(&32u32.to_le_bytes());
    for value in [0xFFFF, kind, 0xFFFF, name] {
        res.extend_from_slice(&u16::to_le_bytes(value));
    }
    // DataVersion・MemoryFlags・LanguageId・Version・Characteristics はすべて 0
    res.extend_from_slice(&[0; 16]);
    res.extend_from_slice(data);
    res.resize(res.len().next_multiple_of(4), 0);
}
