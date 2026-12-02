# SORACOM Harvest Files Drive - 開発者向けガイド

本書は、SORACOM Harvest Files Drive for Windows のビルド、テスト、インストーラー作成、およびアーキテクチャに関する開発者・コントリビューター向けドキュメントです。

エンドユーザー向けの使い方・GUI 操作ガイドは [README.md](README.md) を参照してください。

---

## 開発環境と前提条件

本プロジェクトの開発・ビルドには以下の環境が必要です：

- **Windows 10 / 11 (64bit)**
- **Rust toolchain** (stable)
  - `rustup default stable`
- **WinFsp**:
  Windows 仮想ファイルシステムドライバおよび開発ヘッダ・ライブラリが必要です。
  ```powershell
  winget install WinFsp.WinFsp
  ```
- **libclang / LLVM**:
  WinFsp の C バインディング生成（bindgen）に必要です。
  以下のいずれかをインストールしてください：
  - LLVM 公式インストーラ（推奨）: `winget install LLVM.LLVM`
  - Visual Studio (2019/2022) の「C++ によるデスクトップ開発」付属 Clang
  - Python clang パッケージ: `pip install clang`
- **NSIS (Nullsoft Scriptable Install System)**（インストーラー作成時のみ）:
  ```powershell
  winget install NSIS.NSIS
  ```

---

## ビルド方法

ビルドスクリプト `build.cmd`（または `build.ps1`）は、環境内の `libclang.dll` や WinFsp インストール先を自動検出し、環境変数の設定を自動で行います。

### 推奨ビルド方法 (`build.cmd`)

PowerShell の実行ポリシー制限（Execution Policy）に影響されず、コマンドプロンプトや PowerShell からそのまま実行できます：

```cmd
# 通常のデバッグビルド
build.cmd

# リリース用バイナリのビルド (target/release/ に出力)
build.cmd -Release

# 構文・型チェックのみ高速実行
build.cmd -Check

# ユニットテストの実行
build.cmd -Test

# NSIS によるインストーラーの作成 (Release ビルド + パッケージング)
build.cmd -Installer
```

> **Note (PowerShell から `build.ps1` を直接実行する場合)**:
> ```powershell
> # 一時的にポリシーを回避して実行
> powershell -ExecutionPolicy Bypass -File .\build.ps1 -Release
> 
> # または、現在のユーザーに対してローカルスクリプト実行を許可
> Set-ExecutionPolicy -Scope CurrentUser -ExecutionPolicy RemoteSigned
> .\build.ps1 -Release
> ```

### 手動で `cargo` を直接実行する場合

環境変数 `LIBCLANG_PATH` と、WinFsp の `bin` ディレクトリを `PATH` に設定した上で実行してください：

```powershell
# 例: LLVM 64bit を使用する場合
$env:LIBCLANG_PATH = "C:\Program Files\LLVM\bin"
$env:PATH = "C:\Program Files (x86)\WinFsp\bin;" + $env:PATH

cargo build --release
```

---

## インストーラーのパッケージング

Windows 向けのインストーラー（セットアップ exe）は NSIS を使用して生成します。

```cmd
build.cmd -Installer
```

このスクリプトを実行すると：
1. リリースバイナリ（`harvest-files-drive.exe`）をビルド
2. `installer/harvest-files-drive.nsi` をコンパイル
3. `dist/harvest-files-drive-setup-<version>.exe` にインストーラーを出力

### バージョン管理の一元化 (Single Source of Truth)

本プロジェクトにおけるバージョン番号の唯一の信頼できる情報源（Source of Truth）は **`Cargo.toml`** です。

- **CLI / アプリ本体**: `clap` の `version` 属性により、コンパイル時に `env!("CARGO_PKG_VERSION")` から自動取得されます。
- **Windows .exe リソース**: `build.rs` 内の `winres` が `Cargo.toml` のバージョン情報を読み取り、実行ファイルのプロパティ（ファイルバージョン・製品バージョン）に埋め込みます。
- **ビルドスクリプト (`build.ps1`)**: スクリプト冒頭で `Cargo.toml` からバージョン番号を動的に抽出してインストーラー名等に使用します。
- **NSIS インストーラー (`installer/harvest-files-drive.nsi`)**: `build.ps1` 経由では引数で渡され、NSIS 単体実行時も `!searchparse` により `Cargo.toml` から自動抽出されます。

> **Note**: バージョンアップを行う際は、**`Cargo.toml` の `version` フィールドを書き換えるだけで完了**します。他のファイルを手動で修正する必要はありません。

### インストーラーの設計と仕様
- **多言語対応**: 日本語（CP932）および英語（Unicode）のネイティブ表示に対応。
- **WinFsp 検証**: WinFsp ランタイムのインストール状況をレジストリから検出し、未導入時はダウンロード案内ページへ誘導。
- **ショートカット & 自動起動**: スタートメニュー、デスクトップ、および Windows ログイン時のタスクトレイ常駐レジストリ（`Run` キー）を管理。
- **クリーンなアンインストール**: 実行ファイル、ショートカット、自動起動設定を安全に削除。

※ NSIS 採用に関する技術的検討と背景は [ADR 0001: インストーラー作成ツールとして NSIS を採用](docs/adr/0001-use-nsis-for-installer.md) を参照してください。

---

## CI (GitHub Actions)

ブランチへの push のたびに、GitHub Actions ワークフロー（`.github/workflows/ci.yml`）が `windows-latest` 上で以下を実行します（タグ push はリリース用ワークフローが担当するため対象外）。

- WinFsp および NSIS のセットアップ
- `build.ps1 -Test` でユニットテストを実行
- `build.ps1 -Installer` でインストーラーをビルドし、Actions の成果物（`installer`、保存期間 7 日）としてアップロード

同じブランチに続けて push した場合、実行中の古いワークフローはキャンセルされます。

---

## リリース自動化 (GitHub Actions)

Git のバージョンタグ（例: `v1.0.0`）をリモートリポジトリにプッシュすると、GitHub Actions ワークフロー（`.github/workflows/release.yml`）が自動でトリガーされます。

1. **事前準備**: `Cargo.toml` の `version` をリリースするバージョンに更新し、`Cargo.lock` の更新と合わせてコミットします。ワークフローは `Cargo.toml` を書き換えず、タグとバージョンが一致しない場合は失敗します。
2. **タグ push による自動実行**（タグは `vX.Y.Z` 形式のみ対象）:
   ```bash
   git tag v1.0.0
   git push origin v1.0.0
   ```
3. **実行内容**（権限を最小化するため 3 つのジョブに分割しています）:
   - **Build**（`windows-latest`、`contents: read` のみ）
     - タグ名（例: `v1.0.0`）からバージョン番号（`1.0.0`）を抽出し、`Cargo.toml` のバージョンと一致することを確認
     - WinFsp および NSIS をセットアップし、`build.ps1 -Installer -Version 1.0.0` でインストーラー（`harvest-files-drive-setup-1.0.0.exe`）をビルド
     - ビルドによって追跡対象ファイル（`Cargo.lock` など）が変更されていないことを確認
   - **Attest**（`id-token: write` / `attestations: write`）
     - `actions/attest` でインストーラーにビルド来歴（build provenance）の attestation を付与
   - **Create release**（`contents: write`）
     - `gh attestation verify` で attestation を検証
     - SHA-256 チェックサムファイル（`SHA256SUMS.txt`）を生成
     - GitHub Releases を作成し、インストーラーとチェックサムを公開（リリースノート自動生成付き）

ダウンロードしたインストーラーは、以下のコマンドで出どころを検証できます。

```bash
gh attestation verify harvest-files-drive-setup-1.0.0.exe --repo soracom-labs/harvest-files-drive
```

---

## アーキテクチャ

本アプリケーションは、Windows カーネルからのファイルシステム要求（I/O コールバック）を受け取り、SORACOM Harvest Files の REST API と連携するユーザー空間ファイルシステム（FUSE 相当）として動作します。

```text
[ Windows エクスプローラー / アプリケーション ]
                 │
                 │ (Windows I/O 要求: Open, Read, Write, Overwrite, Rename, Delete)
                 ▼
┌────────────────────────────────────────────────────────┐
│ WinFsp FileSystemContext (src/fs/winfsp_fs.rs)         │
│   - Windows カーネルからの I/O コールバックを処理          │
│   - Read-Only モード時の書き込みブロック判定            │
└───────────────┬────────────────────────┬───────────────┘
                │                        │
                ▼                        ▼
┌──────────────────────────────┐ ┌───────────────────────┐
│ キャッシュ & ステージング層     │ │ SORACOM API クライアント │
│ (src/fs/cache.rs, staging.rs)│ │ (src/soracom/client.rs)│
│  - メタデータキャッシュ (TTL) │ │  - 認証トークン自動管理 │
│  - ライトバック一時ファイル   │ │  - Harvest Files API  │
│  - リネーム/移動の階層追従   │ │    (GET, PUT, DELETE) │
│  - パスマッパー (Scoped Root) │ │                       │
└──────────────────────────────┘ └───────────────────────┘
```

### 主要モジュール

| モジュール | パス | 責務 |
| :--- | :--- | :--- |
| **ファイルシステム実装** | `src/fs/winfsp_fs.rs` | WinFsp コールバックの受領、属性・ディレクトリ一覧・読み書きの委譲 |
| **メタデータキャッシュ** | `src/fs/cache.rs` | ディレクトリ一覧・ファイル属性の TTL キャッシュ（API コール削減） |
| **ライトバック・ステージング** | `src/fs/staging.rs` | 一時ローカルファイルへの書き込みと、クローズ時の一括アップロード |
| **パスマッパー** | `src/fs/path_mapper.rs` | Windows パス (`\`) と Harvest Files パス (`/`) の相互変換、Scoped Root の透過処理 |
| **SORACOM API** | `src/soracom/client.rs` | 認証トークン管理、Harvest Files オブジェクトの送受信、課金情報取得 |
| **課金監視** | `src/billing_monitor.rs` | Harvest Files の当月利用額の定期取得、トレイ通知、上限超過時の自動 RO 切替 |
| **GUI 設定ダイアログ** | `src/settings_gui.rs` | eframe (egui) による設定管理画面（ドライブ設定、課金・通知設定） |
| **タスクトレイ** | `src/tray.rs` | トレイアイコン常駐、課金額表示、エクスプローラー連携、設定画面起動 |
| **マネージャー** | `src/manager.rs` | 複数ドライブの同時マウントライフサイクル管理 |

---

## 内部仕様・設計上の考慮点

### 1. ライトバック・ステージング
オブジェクトストレージである SORACOM Harvest Files は「ランダム書き込み（ファイルの途中だけ変更する）」に対応していません。
そのため、書き込み（Create / Overwrite / Write）時は以下の手順で処理しています：
1. ローカルのテンポラリディレクトリ（`staging.rs`）に一時ファイルを作成。
2. アプリケーションからのランダム書き込みや追記は一時ファイルに対して実行。
3. ファイルのハンドルが閉じられた（Close / Cleanup）タイミングで、SORACOM Harvest Files API へ一括 PUT。
4. アップロード完了後、一時ファイルを削除し、メタデータキャッシュを即座に更新。

### 2. ファイル名の大文字小文字の競合（Case Sensitivity）
- **クラウド側**: SORACOM Harvest Files は大文字小文字を厳格に区別（`abc.txt` と `Abc.txt` を別ファイルとして保持可能）。
- **Windows 側**: エクスプローラーや Windows API は大文字小文字を区別せず、リネーム要求等で全大文字パスを渡してくることがあります。

#### ハンドリング方針
- **候補が 1 つだけ存在する場合**: 大文字小文字の差異を自動吸収して対象ファイルを特定。
- **大文字小文字違いの同名ファイルが同一フォルダに重複する場合**: 意図しないファイルを誤って削除・上書きする事故を防ぐため、リネームや移動の操作要求に対して即座に安全エラー（`STATUS_OBJECT_NAME_COLLISION`）を返して保護します。

### 3. 仮想空き容量報告
Windows エクスプローラーの「PC」ビューで空き容量不足警告が発生するのを回避し、アプリケーションの事前書き込み容量チェックを通すため、ファイルシステム情報として仮想的に **1.00 TB（空き 1.00 TB）** を報告しています（Read-Only ドライブの場合も同様）。

---

## プロジェクト構造

```text
harvest-files-drive/
├── assets/             # アイコン画像等のリソース
├── bin/                # 補助スクリプト・ツール
├── docs/               # 設計ドキュメント・ADR
│   └── adr/
├── installer/          # NSIS インストーラースクリプト
├── src/
│   ├── fs/             # WinFsp 仮想ファイルシステム・キャッシュ・ステージング
│   ├── soracom/        # SORACOM API クライアント・認証・型定義
│   ├── autostart.rs    # Windows スタートアップ（レジストリ）管理
│   ├── billing_monitor.rs # 課金監視・通知・自動RO化
│   ├── cli.rs          # CLI 引数パース (clap)
│   ├── config.rs       # TOML 設定ファイルの読み書き
│   ├── i18n.rs         # 多言語リソース
│   ├── manager.rs      # マウントマネージャー
│   ├── settings_gui.rs # GUI 設定画面 (egui)
│   ├── tray.rs         # タスクトレイ常駐メニュー
│   └── main.rs         # エントリポイント
├── build.cmd           # Windows 推奨ビルドスクリプト
├── build.ps1           # PowerShell ビルドスクリプト
└── Cargo.toml
```
