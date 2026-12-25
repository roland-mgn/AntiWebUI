# 42. ブラウザ（WebAssembly）

同じプログラムを `wasm32-unknown-unknown` でビルドし、ページを開くだけで使えるようにする。目標はアプリケーションで、Web サイトではない（最終的な題材は Discord の代替）。対象は PC のブラウザ。スマートフォンは今は対象外で、タッチは扱わない。

## 決めたこと

| 項目 | 決定 |
|---|---|
| GPU | WebGPU、なければ WebGL 2 |
| スレッド | 使わない（共有メモリの wasm は、ページの配信に特別なヘッダーが要る） |
| ポップアップ | 窓と同じ canvas に重ねる |
| フォント | アプリが自分のサーバーに分割フォントを置き、出てきた文字の分だけ取る |
| 絵文字 | 既定はフォント。画像への差し替えはアプリが `rich_text` の `inline` や Markdown の `Emoji` で行う |
| 初回のダウンロード | 圧縮後 3 MB（フォント込み）を目安にする |

## 使い方

```rust
App::new()
    .title("Chat")
    .web_fonts("fonts/noto-sans-jp/index.css")
    .web_fonts("fonts/twemoji/twemoji.css")
    .run(app)
```

`web_fonts` はほかの OS では何もしない。`run` はブラウザではすぐ戻り、あとはページが動き続ける。時刻は `std::time::Instant` の代わりに `anti_webui::time::Instant` を使う（`std` のものはブラウザで panic する。ほかの OS では同じ型）。`img("cat.png")` のパスは、ページから見たアドレスになる。

ページを作るのは `src/anti-webui/examples/web_chat/build.sh`。cargo のビルド、`wasm-bindgen`、あれば `wasm-opt`、フォントの用意を行い、`target/web/<例>` に置く。

```sh
src/anti-webui/examples/web_chat/build.sh                         # web_chat
src/anti-webui/examples/web_chat/build.sh showcase anti-webui-md3e
python3 -m http.server -d target/web/web_chat
```

- `wasm-bindgen` は `Cargo.lock` と同じ版が要る。
- `wasm-opt` に `--all-features` を渡すと、ブラウザが読めないファイルになる。使う機能を並べる。
- 配信は `.wasm` を `application/wasm` にし、brotli か gzip で圧縮する。`http.server` は圧縮しない。
- クリップボードへの書き込みと、メニューからの貼り付けには https（または localhost）が要る。

アドレスに付けるデバッグ用の指定：`?antiwebui-backend=webgl` で WebGL 2 に固定、`?antiwebui-frame-stats=1` で `window.antiwebui_frames` に毎フレームの `[始まり, UI の ms, GPU へ送る ms, 描いた画素数, 表示したか]` をためる。

## 構成

| 場所 | 役割 |
|---|---|
| `anti-webui-web` | DOM 側。入力、IME、クリップボード、大きさ、ポップアップの位置、フォントと画像の取得、console への記録 |
| `anti-webui-app/src/web.rs` | `Ui` と描画をつなぐ。ループはブラウザのもの（`requestAnimationFrame` と `setTimeout`）で、`Runner` は使わない |
| `anti-webui-wgpu/src/web.rs` | canvas への描画 |
| `core` の `time`、`background`、`images::web`、`text::faces`、`text::words` | OS ごとの差の吸収 |

`root` は `run` の中ですぐ呼ぶ。GPU の準備とフォントの取得は、最初のレイアウトと並行に進む。

## 描画

ブラウザの canvas は前のフレームの中身を残さない。そこで窓とポップアップごとにテクスチャを持ち、ほかの OS と同じ `damage::diff` で変わったところだけをそこへ描く。最後に全部を canvas に 1 画素ずつ重ねる。何も変わらなければ canvas にも触らない。

ポップアップを別の canvas にしないのは、wgpu の WebGPU の surface が不透明しか選べず、影の外側が黒くなるため。WebGL では 2 枚目の canvas がそもそも使えない。代わりに、ポップアップはページの外へは出られない。

テクスチャごとに分けて `submit` する。レンダラーは面ごとに同じバッファへ `write_buffer` するので、まとめて送ると、先の面が後の面のデータで描かれてしまう。

大きさは `ResizeObserver` の `devicePixelContentBoxSize` から取るので、canvas の画素は画面の画素と一致する（Safari にはなく、CSS の大きさと倍率から求める）。

## フォント

ブラウザは OS のフォントの中身を渡さない。日本語フォントは丸ごとだと数 MB あるので、ブラウザ自身と同じ方法で取る：CSS の `@font-face` を読み、`unicode-range` を見て、出てきた文字に要るファイルだけを取る。Google Fonts や Fontsource の CSS がそのまま使える。

- 文字ごとに、スタイルの `font-family` の順、その後は CSS に出てきた順に、その文字を持つ書体を選ぶ。`monospace` には名前に "mono" を含むもの、絵文字には "emoji" を含むものを先に当てる。
- 届くと、待っていた文字を含む段落だけを整形し直す。待っている間、その文字は何も描かない（豆腐を出さない）。
- 最初のフレームは、要るフォントがそろうまで最大 1 秒待つ。
- WOFF2 は `wuff`（純 Rust）で、フレームの合間に展開する。WOFF 1 は読まない。
- 絵文字のフォントは COLR の版 0 かビットマップのもの。Noto Color Emoji の Web 版は COLR の版 1 で、まだ描けない。例は Twemoji を使う。
- 使えるフォントが 1 つもなければ、console にエラーを出す。

## 入力

- IME は、カーソルの位置に置いた見えない `<textarea>` で受ける。`EditContext` は Chromium にしかない。
- 再読み込み、タブの操作、印刷、拡大縮小、開発者ツールのキーはブラウザに任せる。ほかはアプリが受ける。
- Ctrl+V はブラウザの `paste` イベントから受け取るので、許可を尋ねられない。メニューの「貼り付け」は `readText` を使い、ブラウザが尋ねることがある。
- 中クリックの貼り付けは、アプリの中で選択した文字だけ。
- macOS かどうかは実行時に見て、キーの決まり（[38](38-platform-macos.md)）を合わせる。
- ページの中から始めたドラッグは、ページの中だけ。外からのファイルと文字のドロップ、画像の貼り付けは受ける（[43](43-files.md)）。

## スレッド

`core::background::spawn` は、ほかの OS では別のスレッド、ブラウザではフレームの合間に 5 ms ずつ進む列になる。画像のデコードと `task` がこれを使う。1 つの仕事の途中では止まれないので、大きな画像 1 枚のデコードはその間 UI を止める。

wgpu の `fragile-send-sync-non-atomic-wasm` を使っている。wasm のスレッドを使わない間だけ正しい。

## 辞書

parley の `complex-scripts` の辞書は圧縮後で約 1.9 MB あり、小さなアプリの半分を超える。ブラウザでは既定で外す。

- ダブルクリックなどの単語選択は、ブラウザの `Intl.Segmenter` で補う（中国語、日本語、タイ語など）。
- 日本語と中国語の行の折り返しは辞書を使わないので変わらない。
- タイ語、ラオス語、クメール語、ビルマ語の行は単語の途中でしか折り返せない場所がある。要るアプリは `dictionaries` を有効にする。

## 計測（2026-12-24、Radeon 880M、ローカル配信、ヘッドレス）

`web_chat` の圧縮後（brotli 11）の大きさ：

| 構成 | wasm |
|---|---|
| 既定（`svg`、`svg-text`） | 2.39 MB |
| `svg` だけ | 2.29 MB |
| SVG なし | 2.03 MB |

表示に取ったフォントは 838 KB（日本語の分割 17 個と Twemoji 465 KB）。合計 3.2 MB で、目安の 3 MB を少し超える。SVG なしなら 2.9 MB。md3e の showcase は 3.46 MB。

| | Chromium WebGPU | Chromium WebGL 2 |
|---|---|---|
| 最初のフレーム（フォント込み） | 約 0.2〜0.3 秒 | 約 0.3 秒 |
| 最初のフレームのシェーダーなど（showcase） | 約 60〜70 ms | 約 200 ms |
| スクロール中の UI（中央値） | 0.1 ms | 0.1 ms |
| スクロール中の GPU への送信（中央値） | 0.4 ms | 0.8 ms |
| アイドル中のフレーム | 0 | 0 |

Firefox 161（Linux）では WebGL 2 と、設定で有効にした WebGPU の両方で最初の画面が描けた。WebGL 2 では入力、貼り付け、ファイルのドロップも試した。Safari、Windows と macOS のブラウザは未確認。

## できないこと

- 窓は 1 つ。`open_window`、`spawn_window`、`spawn_ui_thread` は console にエラーを出し、開いた側には閉じたと伝わる。
- `video`、`pdf-js`、`code`（tree-sitter の C）と、それを含む `markdown` の既定の構成はビルドできない。`pdf` はビルドできるが、ワーカーのスレッドを作れないので動かない。
- ページから外へのドラッグ。
- 読み上げ（[34](34-accessibility.md) の口はあるが、DOM への橋渡しがない）。
- 閉じる前の確認（`on_close_request` は `beforeunload` につながっていない）。
- 性能のオーバーレイ（[30](30-performance-overlay.md)）。上の `antiwebui-frame-stats` を使う。
- GPU が失われたとき（ドライバーの更新など）の作り直し。ページの再読み込みが要る。
- タッチ。
