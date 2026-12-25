# 43. ファイルの受け取り（貼り付けとドロップ）

外から来るファイルを、来かたと動く環境によらず 1 つのハンドラで受ける。チャットの添付、画像ビュワー、アップロードなどで使い回せるように、部品ではなく core の要素のメソッドにした。

```rust
div()
    .on_files(move |files: &[ReceivedFile], from: &FilesFrom| {
        for file in files {
            let name = file.name().to_owned();
            file.read().then(move |bytes| upload(&name, bytes));
        }
    })
    .drag_over(|s| s.bg(theme().accent_muted))
    .child(text_field(draft))
```

使用例は `src/anti-webui/examples/web_chat/main.rs`。

## API

| | 内容 |
|---|---|
| `.on_files(f)` | 貼り付けとドロップの両方を受ける |
| `FilesFrom` | `Paste` か `Drop(DropEvent)`。片方だけ使いたいときは、ここで分ける |
| `ReceivedFile::name()`、`mime()`、`is_image()` | 読まずに分かること。種類が分からなければ `application/octet-stream` |
| `size()` | 読む前に大きさを確かめる。フォルダと、無いファイルは `None` |
| `path()` | OS のファイルのときだけ。ブラウザとコピーした画像では `None` |
| `read()` | `Task<Result<Arc<[u8]>, String>>`。UI を止めずに全部読む |
| `img(file)` | 画像としてそのまま表示できる |
| `ReceivedFile::from_path`、`from_bytes` | アプリやテストが自分で作る。ファイル選択など、ほかの来かたにも同じ型を使える |

- 重なっているときの見た目は、DnD と同じ `drag_over` と `on_drag_hover` で付ける（[23](23-drag-and-drop.md)）。
- パスが要るデスクトップ専用のアプリには、今までの `on_drop_files` が残る。ブラウザでは何も来ない。

## 誰が受けるか

- **貼り付け：** フォーカスのある要素から祖先へ辿り、最初に `on_files` を持つ要素。入力欄の外側に付ければ、入力欄にフォーカスがあっても受けられる。
- **フォーカスがないとき：** ルートから辿って最初に見つかる要素。画面全体で受けたければ、一番外側に付ける。
- **ドロップ：** ポインタの下から祖先へ辿る。入力欄は文字のドロップを受けるが、ファイルには名前の文字列も付いてくるので、外側に `on_files` があればそちらを優先する。
- 動作は常に `Copy`。元のファイルは動かない。
- `on_files` がどこにもなければ、貼り付けの動作は今までと同じ（文字だけを読む）。

## 何を読むか

クリップボードには、同じものがいくつもの形式で載っている。`PasteReader` が次の順に試す。

| 順 | 形式 | 理由 |
|---|---|---|
| 1 | OS のファイル（`text/uri-list` の `file://`） | ファイラは名前の文字列も一緒に載せる |
| 2 | 文字 | 表計算などは、文字と一緒にその画像も載せる |
| 3 | 画像（PNG を優先） | スクリーンショット、ブラウザの「画像をコピー」 |

コピーした画像は `image.png` という名前のファイルになる。

ブラウザのページから引き出した画像は、`text/uri-list` に画像のアドレスが入っているだけでファイルではない。`text/html` か `text/x-moz-url` が一緒にあればページから来たとみなし、画像そのもの（`image/*` か、Chromium の `application/octet-stream;name="…"`）を受ける。リンクはファイルとして扱わない。

## 環境ごとの違い

| | 貼り付け | ドロップ |
|---|---|---|
| Wayland | 別スレッドで、形式を 1 つずつ読む | `wl_data_device`（既存） |
| X11 | `TARGETS` を聞いてから 1 つずつ `ConvertSelection` | XDND（既存） |
| macOS | `NSPasteboard`。TIFF しかない画像は PNG に直す | 既存。受ける画像の種類を増やした |
| Windows | `CF_HDROP`、文字、`PNG`、`CF_DIB`（PNG に直す） | `WM_DROPFILES`。重なっている間は分からず、落としたときに初めて届く |
| ブラウザ | `paste` イベントの `files` | `dragover`、`drop` イベント |

core とのやり取りは、`PlatformRequest::PasteFiles` に `WindowEvent::PasteFiles`（文字だったときは `Paste`）で答える。

### ブラウザ

- ページはファイルのパスを知ることができず、もらえるのは読むための `File` である。`ReceivedFile` がそれを持ち、`read()` で初めて読む。
- `img(file)` は `blob:` のアドレスを使う。アドレスは、ファイルの最後の複製がなくなったときに返す。`img` 自身も複製を 1 つ持つので、表示している間に切れることはない。
- 何も受けない場所に落としても、ページがそのファイルに置き換わらないようにする。
- フォルダは読めないので除く。
- 表計算の画像かどうかは、文字があり、ファイルが `image.png` という画像 1 つだけのときに、そうとみなす。

## 確認したこと（2026-12-24）

- core の動作：`anti-webui-core/tests/files.rs` と `files.rs` の単体テスト。
- Wayland は模擬コンポジタ、X11 は Xvfb で、貼り付けの要求の順序と中身。
- Chromium（WebGPU と WebGL 2）と Firefox 161（WebGL 2）、どちらも Linux のヘッドレス：画像とテキストのドロップ、画像の貼り付け、フォーカスのない貼り付け、表示、`read()`。Firefox のドロップは合成したイベント。Chromium ではフォルダの除外、文字と画像が両方あるとき、文字のドロップも見た。

## 確認していないこと

- 実機での操作（ファイラ、スクリーンショット、ブラウザから引き出した画像）。Chromium の `application/octet-stream;name=` の形式は、記憶に基づいていて実物では見ていない。
- macOS と Windows は型の検査だけで、動かしていない（`CF_DIB` を PNG に直すところは、同じ処理を Linux で試した）。
- Safari。

## 今回やらないこと

- ファイル選択のダイアログ。
- メニューの「貼り付け」からファイルを受け取る API。
- 画像をクリップボードに書くこと。
- フォルダの中身をたどること。
- 大きなファイルを少しずつ読むこと（`read()` は全部をメモリに載せる）。
- Windows の、重なっている間の表示（OLE の DnD。[39](39-platform-windows.md)）。
