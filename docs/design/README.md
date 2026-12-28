# AntiWebUI 設計ドキュメント

AntiWebUI は WebView に頼らず、wgpu による自前描画とネイティブ言語で UI を組むための軽量フレームワークです。

| # | ドキュメント | 内容 |
|---|---|---|
| 00 | [overview](00-overview.md) | 目標・クレート構成・リンク方式・多言語バインディング方針 |
| 01 | [pixel-model](01-pixel-model.md) | 物理整数ピクセルモデル（fractional scaling の扱い） |
| 02 | [reactivity-and-view](02-reactivity-and-view.md) | SolidJS 風リアクティブシステムとビュー構築 API |
| 03 | [layout](03-layout.md) | 自前 Flex レイアウトと整数分配アルゴリズム |
| 04 | [text](04-text.md) | テキスト整形・ドキュメント横断選択・編集・IME |
| 05 | [rendering](05-rendering.md) | wgpu レンダラ |
| 06 | [platform-wayland](06-platform-wayland.md) | Wayland バックエンド |
| 07 | [roadmap](07-roadmap.md) | マイルストーン |
| 08 | [scrolling-and-settings](08-scrolling-and-settings.md) | 慣性スクロールと全体設定 |
| 09 | [shadows-stacking-popups](09-shadows-stacking-popups.md) | 影、z_index、ポップアップ（xdg_popup / wl_subsurface） |
| 10 | [frame-pacing](10-frame-pacing.md) | フレームの先行（トリプルバッファリング）とフレーム計測 |
| 11 | [gpu-fill](11-gpu-fill.md) | GPU の塗りの効率（単色の経路と箱の分割、Chromium との比較） |
| 12 | [transform](12-transform.md) | transform と合成レイヤー（カスタムシェーダーへの備えを含む） |
| 13 | [animation](13-animation.md) | `transition`、`animated`、`Spring`、`enter` / `exit`、リアクティブの計算量 |
| 14 | [shaders](14-shaders.md) | カスタムシェーダー（`fill`、`overlay`） |
| 15 | [md3e](15-md3e.md) | Material 3 Expressive の部品（`anti_webui_md3e`） |
| 16 | [filters](16-filters.md) | `filter`、ブラー、backdrop、入力を読むシェーダー |
| 17 | [font-axes](17-font-axes.md) | 可変フォントの軸の指定とアニメーション |
| 18 | [icons](18-icons.md) | Material Symbols のアイコンと、その同梱方法 |
| 19 | [buttons](19-buttons.md) | トグル、アイコンボタン、FAB、ボタングループ |
| 20 | [md3e-components](20-md3e-components.md) | MD3E の残りの部品、`portal`、タイマー、ショーケース |
| 21 | [widgets](21-widgets.md) | 標準の部品の一式、`Sheet`、テーマ、CSS との対応、見えている行だけ作るリスト |
| 22 | [images](22-images.md) | `img` と `background-image`、形式、ワーカーでのデコード、表示の大きさに合わせたメモリ、Chrome との比較 |
| 23 | [drag-and-drop](23-drag-and-drop.md) | つかみ（`on_grab`）、型付きのアプリ内 DnD、`wl_data_device` の OS DnD、並べ替え、選択した文字のドラッグ |
| 24 | [video](24-video.md) | `video` 要素、実行時に読む FFmpeg とライセンス、ゼロコピーの取り込み、音声、フレームの割り振り、Chromium との比較 |
| 25 | [svg](25-svg.md) | パス描画の方式、`svg` と形のノード、SVG ファイルの読み込み（Mermaid の `foreignObject` を含む）、Chromium との画素と速度の比較 |
| 26 | [pdf](26-pdf.md) | PDF ビュワー、`hayro` の評価と PDF.js との比較、優先度つきのワーカー、全体の絵と部分の絵、フォント解決、文字の抽出と選択 |
| 27 | [fullscreen](27-fullscreen.md) | ウィンドウと要素のフルスクリーン |
| 28 | [markdown](28-markdown.md) | `rich_text`（段落の中の `span` とノード）、`text_editor`、Markdown のビュワーとライブプレビューのエディタ、Mermaid（`merman`）、SVG の `<text>` の取り出し、Chromium との比較 |
| 29 | [content-visibility](29-content-visibility.md) | 画面から遠い要素の中身を飛ばす（CSS の `content-visibility`）、文字を整形しない見積もり、スクロールのずれの直し |
| 30 | [performance-overlay](30-performance-overlay.md) | fps、CPU と GPU の時間、遅延、先行描画の状態を右上に出すデバッグ用のオーバーレイ |
| 31 | [code-editor](31-code-editor.md) | ノードを軽くする、`text_editor` の見えている行だけ作る仕組み、tree-sitter の色分け、`code_editor`、ほかのエディタとの比較 |
| 32 | [markdown-split](32-markdown-split.md) | 左にソース、右にプレビューの `markdown_split_editor`、左右のスクロールの同期、コードブロックの tree-sitter の色分け、ほかのエディタとの比較 |
| 33 | [customization](33-customization.md) | フォークせずに部品を変える段階（テーマ、外側、部品ごと、見た目を丸ごと）、動きと見た目の分離（`x_with`、`styled_x`）、`Binding`、部品を作る道具、MD3E の載せ直し、公開範囲 |
| 34 | [accessibility](34-accessibility.md) | 読み上げの口：`.access`（役割、呼び名、状態）、`snapshot`、`watch`、`perform`、標準の部品と MD3E の役割。プラットフォームへの橋渡しは別のクレートに任せる |
| 35 | [platform-x11](35-platform-x11.md) | X11 バックエンド：実行時の選び方、app の `Host` への作り替え、XInput 2、DRI3 と Present での部分描画と明示的同期、ポップアップ、セレクション、XDND、XIM |
| 36 | [multi-window](36-multi-window.md) | サブウィンドウ：同じスレッドの `open_window` と専用のスレッドの `spawn_window`、ウィンドウごとの状態の入れ替え、`shared_signal`、閉じる前のハンドラ、モーダル、SSD と CSD の取り決め、ウィンドウ操作と CSD の縁、`title_bar` |
| 37 | [wayland-shell](37-wayland-shell.md) | Wayland のシェル（`anti-webui-wayland-shell`）：レイヤーサーフェス、ディスプレイごとのスレッド（`for_each_output`）、`Task`、汎用ワークスペースと Hyprland・niri・sway の IPC、NetworkManager などの D-Bus の機能、PipeWire、通知、トレイ、画面ロック。X11 は対象外 |
| 38 | [platform-macos](38-platform-macos.md) | macOS バックエンド：AppKit を直接使う、`nextEventMatchingMask` で回すループとライブリサイズ、`IOSurface` での部分描画と `CADisplayLink`、`NSTextInputClient` の IME、子の窓のポップアップ、OS との DnD、`spawn_window` の窓を別スレッドで描く、macOS のキーの決まり（`Modifiers::primary` など）、合成イベントでの端から端までのテスト |
| 39 | [platform-windows](39-platform-windows.md) | Windows バックエンド：Win32 を直接使う、`MsgWaitForMultipleObjectsEx` で回すループとモーダルなループの中のポンプ、Per-Monitor v2 の DPI、DirectComposition の上の DX12 のスワップチェーン、`WaitForVBlank` のスレッド、IMM32 の IME、アクティブにならないポップアップ、ファイバーでの 8 MiB のスタック、合成メッセージでの端から端までのテスト |
| 40 | [math](40-math.md) | 数式（LaTeX）：ライブラリの比較と RaTeX、core の `drawing`（em 単位のグリフ、矩形、パス）とインラインボックスのベースライン、`anti-webui-math` の `math`、文中の式の折り返し、通しの式番号と `leqno`、`\label` と `\eqref`、Markdown の `$`、`$$`、` ```math ` とエディタ、Chromium の KaTeX との比較 |
| 41 | [gpu-canvas](41-gpu-canvas.md) | `gpu_canvas`：利用者が wgpu で描く箱、core と renderer の分担、変更矩形と描くタイミング、専用の encoder と error scope、device が変わったとき、色空間、device の limits、何が描いているかを知る `gpu_info` |
| 42 | [platform-web](42-platform-web.md) | ブラウザ（WebAssembly）：1 枚の canvas への重ね合わせと部分描画、WebGPU と WebGL 2、必要な分だけ取る Web フォント、見えない `textarea` の IME、クリップボード、スレッドの代わり、辞書、サイズの内訳、ページの作り方、できないこと |
| 43 | [files](43-files.md) | ファイルの受け取り：貼り付けとドロップを 1 つの `on_files` で。パスのないブラウザでも同じ `ReceivedFile`、クリップボードの形式を選ぶ順、環境ごとの違い |
| 44 | [liquid-glass](44-liquid-glass.md) | コンポジタが描くガラス、ウィンドウの上の面 |

## 用語

| 用語 | 意味 |
|---|---|
| 論理ピクセル (logical px) | ユーザーがスタイルに書く単位。`f32` |
| 物理ピクセル (physical px) | バッファ上の実ピクセル。レイアウト結果は `i32` |
| スケール | `n / 120`（Wayland `wp_fractional_scale_v1` と同じ表現）。`Scale(n)` |
| ノード | 保持型 UI ツリーの要素（DOM ノード相当） |
| オーナー | リアクティブ計算・ノードの寿命を管理するスコープ |
