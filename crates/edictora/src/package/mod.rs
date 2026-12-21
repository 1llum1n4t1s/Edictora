//! 拡張機能のパッケージ（ZIP・XPI）の読み取り。ストアへ新規作成するとき、送る前に中身を確かめるために使う
//! （CWS と AMO で共有する。通信はしない）。

pub mod manifest;
pub mod zip;

pub use manifest::{LocalizedName, Manifest, read_manifest};
