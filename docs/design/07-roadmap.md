# 07. ロードマップ

## M1: Wayland 上の基本 UI

- [x] リアクティブシステム（signal / memo / effect / batch / owner）
- [x] ノードツリー・ビルダー API・動的な子（`dyn_view` / `show` / `for_each`）
- [x] スタイル（型付き API、hover / active / focus パッチ、継承）
- [x] 物理整数ピクセルのスタイル解決と自前 Flex レイアウト
- [x] wgpu レンダラ（角丸矩形・枠線・影・グリフ）
- [x] Wayland バックエンド（fractional scale、入力、カーソル形状）
- [x] ドキュメント横断のテキスト選択（ドラッグ、ダブル/トリプルクリック、コピー、primary selection）
- [x] TextInput / TextArea（編集、クリップボード、undo）
- [x] IME（text-input-v3、preedit 表示）
- [x] 基本ウィジェット: Button, Checkbox, Switch, Slider, ScrollView, TextField, Card（[21](21-widgets.md) で一式に）
- [x] オフスクリーン描画（`headless`）と、合成イベントによる統合テスト
- [x] ダメージトラッキング（変更矩形の計算・部分描画・Wayland の dmabuf presenter と `damage_buffer`）
- [x] スクロールレイヤー（上下左右のスクロールで、動いた分だけ描く）
- [x] CPU 側の差分化（スタイル解決は変わったノードだけ、ペイントとヒットテストは見える範囲だけ）
- [x] 慣性スクロールと全体設定（[08](08-scrolling-and-settings.md)）
- [x] CSS と同じ影（外側・内側）、`z_index`、ポップアップ、プルダウンリスト（[09](09-shadows-stacking-popups.md)）
- [x] フレームの先行（Auto / Enable / Disable / Custom）、フレーム計測、`request_frame`（[10](10-frame-pacing.md)）
- [x] `translate` / `scale` / `rotate` と合成レイヤー（[12](12-transform.md)）
- [x] `transition`、`animated`、`Spring`、`show` と `for_each` の `enter` / `exit`、`for_each` の `moves`（[13](13-animation.md)）
- [x] グループ不透明度（[12](12-transform.md)）
- [x] カスタムシェーダーの `fill` / `overlay`（[14](14-shaders.md)）
- [x] アプリに同梱したフォントの登録（[04](04-text.md)）
- [x] Material 3 Expressive の部品の最小版（[15](15-md3e.md)）
- [x] `filter`、`blur`、`backdrop_blur`、入力を読むシェーダー（[16](16-filters.md)）
- [x] 可変フォントの軸の指定とアニメーション（[17](17-font-axes.md)）
- [x] Material Symbols のアイコン（[18](18-icons.md)）
- [x] MD3E のトグル、アイコンボタン、FAB、ボタングループ（[19](19-buttons.md)）
- [x] MD3E の残りの部品、`portal`、`set_timeout`、ショーケース（[20](20-md3e-components.md)）
- [x] 標準の部品の一式、`Sheet`、テーマ、見えている行だけ作るリストとテーブル（[21](21-widgets.md)）
- [x] つかみ、アプリ内と OS の DnD、並べ替え（[23](23-drag-and-drop.md)）
- [x] 選択した文字のドラッグとテキスト入力へのドロップ（[23](23-drag-and-drop.md)）
- [x] 動画（`video`、FFmpeg は実行時に読み込む）（[24](24-video.md)）
- [x] `flex-wrap`、`align-content`（[03](03-layout.md)）
- [x] パス描画、`svg` と形のノード、SVG ファイルの読み込み（[25](25-svg.md)）
- [x] ウィンドウと要素のフルスクリーン（[27](27-fullscreen.md)）
- [x] `rich_text`（段落の中の `span` とノード）（[28](28-markdown.md)）
- [x] `text_editor`（1 行を 1 つのノードにし、装飾で隠す、置き換える、スタイルを付ける）（[28](28-markdown.md) の M3）

### M1 の既知の制限

- 実機での確認が必要: IME（fcitx5 等）・クリップボード・primary selection の Wayland 往復
- フレームの先行は、コンポジタが AMD で動く構成で NVIDIA dGPU も有効なときを未確認
- サーバ側装飾が無いコンポジタでは、`title_bar` を置かないとタイトルバーが出ない（[36](36-multi-window.md)）
- カスタムシェーダー、MD3E の部品、`filter` と backdrop、可変フォントの軸、アイコン、画像は、内蔵 GPU をコンポジタの出力にした状態と 60 Hz での性能が未計測

## M2: 実用性

- カスタム影（[14](14-shaders.md)）、ウィンドウの後ろのぼかし（`ext-background-effect-v1`）
- MD3E の入力モード（日付、時刻）、ロケール（[20](20-md3e-components.md)）
- CSS サブセット（スタイルシート・クラス・ホットリロード）
- Grid
- CSD（クライアント側装飾）、複数ウィンドウ：2026-11-07 に作った（サブウィンドウ、ウィンドウごとのスレッド、飾りの取り決め、閉じる前のハンドラ、`title_bar`。[36](36-multi-window.md)）
- AccessKit によるアクセシビリティ
- 要素インスペクタ

## M3: 多言語・多プラットフォーム

- `anti-webui-ffi`（C ABI）、C++ / C# バインディング
- Windows バックエンド：2026-11-08 に作った（Win32、DPI はモニターごと、DirectComposition の上の DX12、垂直同期のスレッド、IMM32 の IME、ポップアップ、複数ウィンドウ。[39](39-platform-windows.md)）。自前のスワップチェーンと `Present1` の dirty rects によるダメージトラッキング、OLE の DnD、TSF は今後
- ブラウザ（WebAssembly）：2026-12-24 に作った（WebGPU と WebGL 2、1 枚の canvas への部分描画、分割フォント、IME、クリップボード、ポップアップ。[42](42-platform-web.md)）。手での確認待ち。画像の貼り付け、OS とのファイルの DnD、読み上げ、`video` と `code` は今後
- X11 バックエンド：2026-11-07 に作った（DRI3 と Present でダメージトラッキング。[35](35-platform-x11.md)）
- macOS バックエンド：2026-11-07 に作った（AppKit、`IOSurface` での部分描画と `CADisplayLink`、IME、ポップアップ、OS との DnD、`spawn_window` の別スレッド。[38](38-platform-macos.md)）

## M4: おまけ機能

- PDF ビュワー（`hayro` を土台に、PDF.js 以上の速度を目標。[26](26-pdf.md) 参照。P4、フォーム、注釈、プレゼンテーションモード、フォームの JavaScript（`pdf-js` feature）まで実装済み）
- Markdown のビュワーとエディタ（[28](28-markdown.md) 参照。ビュワーと Mermaid（`markdown` feature）、画面から遠いブロックを後回しにする `content-visibility`（[29](29-content-visibility.md)）、Obsidian のようなライブプレビューのエディタ `markdown_editor`、左にソースと右にプレビューの `markdown_split_editor` と、コードブロックの tree-sitter の色分け（[32](32-markdown-split.md)）まで実装済み）
- コードエディタ（[31](31-code-editor.md) 参照。`text_editor` が見えている行だけを作るようにし、tree-sitter で色分けする `code_editor`（`code` feature、14 言語）を実装済み。Markdown のソースは `markdown_split_editor` の左側として使っている（[32](32-markdown-split.md)））
- Wayland のシェル（`anti-webui-wayland-shell`。レイヤーサーフェス、ディスプレイごとのスレッド、ワークスペースと IPC、D-Bus の機能。[37](37-wayland-shell.md) 参照。2026-11-07 に L1（レイヤー、ディスプレイごとのスレッド、`shell_bar`）と L2（ワークスペース、ウィンドウ一覧、アイドル、クリップボード、Hyprland・niri・sway の IPC、ウィンドウのサムネイル）と L3（ネットワーク、電池、電源プロファイル、Bluetooth、メディア、通知、トレイ、logind の D-Bus の機能）と L4（PipeWire の音声、アプリと起動、プロセス、システム情報、画面ロック、例 `shell_launcher`）を作った。どれも手での確認待ち）

- WebRTC、画面キャプチャ、通知
