# 39. Windows バックエンド

Wayland、X11、macOS でできていることを、Windows でも同じ書き味で動かす。描く仕組み（core、レンダラ、`Runner`、`Presenter`、`Pacing`）はそのまま使い、ウィンドウ、入力、提示、ポップアップ、クリップボード、IME を Win32 につなぐ。

## 方針

- **Win32 を直接使う。** `winit` などは使わない。Wayland、X11、macOS と同じく、`Session`、`Ctx`、ハンドラの形をそろえ、`app` の `Host` と `Platform` に一行ずつ足すだけでつながるようにする（[35](35-platform-x11.md)、[38](38-platform-macos.md) の「app の作り替え」）。
  - 呼び出しは `windows` クレート（0.62）を使う。wgpu の DX12 が同じ版をすでに使っているので、依存は増えない。
  - Chromium も `ui/views` の下は自前の `HWND`（`HWNDMessageHandler`）で、コモンコントロールは使わない。
- **イベントループは今の形のまま。** `GetMessage` に制御を渡し切らず、`dispatch`（溜まった入力を渡して描く）と `wait`（締め切りまで眠る）を `Thread::run` が回す。眠るのは `MsgWaitForMultipleObjectsEx` で、メッセージ、起こす合図（イベントオブジェクト）、締め切りのどれかで起きる。
- **ウィンドウはそれを作ったスレッドのもの。** Win32 のウィンドウとメッセージキューはスレッドごとなので、`spawn_window` の窓は自分のスレッドで作り、そのスレッドで回す（`OWN_THREADS = true`）。macOS のように別のスレッドへ頼みごとを回す仕組みは要らない。
- **DPI はモニターごと（Per-Monitor v2）。** プロセスの初めに `SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2)` を呼ぶ。座標はすべて物理ピクセルで受け取り、スケールは `GetDpiForWindow` から決める。
- **描画は wgpu の Surface（DX12）を DirectComposition の上に。** 最初の段階では自前のバッファを回さず、wgpu の Surface に描く（[05](05-rendering.md) のフォールバックの経路）。中身が変わらなければ描かないのは他と同じ。
- **キーの決まりは Linux と同じ。** Ctrl がショートカットの修飾キーで、単語単位の移動も Ctrl である。core の `Modifiers` はすでに macOS 以外をこの形にしている。

## バックエンドの選び方

Windows では `windows` だけを使う。`ANTIWEBUI_BACKEND` は空か `windows` のみ受け付け、他はエラーにする。Cargo の機能 `windows`（既定で有効）で外せる。`wayland`、`x11`、`macos` のクレートは Windows では中身が空になるので、`cargo check --workspace` は Windows でも通る。

## Windows でビルドが通るようにしたこと

| 場所 | 変更 |
|---|---|
| `core::platform` | dmabuf の口（`DmabufPlaneDesc`、`Host::import_timeline`）が `std::os::fd::BorrowedFd` を使っていた。Unix 以外では、値を作れない同名の型を置く。Linux の presenter しか呼ばないので、Windows でこれが作られることはない |
| `core::drag` | `text/uri-list` とパスの変換。Windows では `C:\a\b` を `file:///C:/a/b` にし、逆も行う |
| `anti-webui-video` | dmabuf への書き出しは Unix のみ。Windows ではメモリに読み戻す経路だけになる（FFmpeg の DLL の名前の扱いは今後） |

## app の作り替え

| 場所 | 変更 |
|---|---|
| `host.rs` | `host_for!(anti_webui_windows::Ctx<'_>)`。`BorrowedFd` は core のものを使う |
| `runner.rs` | `handler_for!`、`platform_for!`、`Backend::Windows`、`Link::Windows`、Windows の `choose_backend` |
| `clock.rs` | Windows は `QueryPerformanceCounter` をナノ秒にしたもの。`Instant` も同じ時計で、提示の時刻もこの時計で渡す（`presentation_clock` は `Some(0)`、`clock_ns` は時計の番号を見ない） |
| `lib.rs` | Linux と macOS に限っていたモジュールを Windows でもビルドする |
| `present.rs` | 変えない。Windows の自前のバッファは「値を持たない型」（`present/no_dmabuf.rs`）で、いつも wgpu の Surface になる |
| `wgpu` の `with_window` | Windows では DX12 のスワップチェーンを `DxgiFromVisual`（DirectComposition のビジュアル）で作る。`DxgiFromHwnd` は `Opaque` しか持たず、ポップアップの角と影が透けないためである。`WGPU_DX12_PRESENTATION_SYSTEM` があればそれに従う |
| `pacing.rs` | GPU のフェンス（sync file）の型は Unix のみ。他では値を作れない型にする |
| `runner.rs` の `run` | 全体を 8 MiB のスタックで回す（後述の「スタック」） |

## ウィンドウ

- ウィンドウクラスは 1 つ（`AntiWebUI`）。プロセスで 1 回だけ登録する。背景のブラシは持たず、`WM_ERASEBKGND` は何もしない。
- 拡張スタイルに `WS_EX_NOREDIRECTIONBITMAP` を付ける。GDI のリダイレクトの面を作らず、中身は DirectComposition のビジュアルだけになる。ポップアップが透けるのはこのためで、メインウィンドウも同じにする（Chromium も DirectComposition で描くときは同じ）。
- 大きさは論理ピクセルで渡される。開く画面の DPI で物理ピクセルにし、`AdjustWindowRectExForDpi` で枠を足して `SetWindowPos` する。位置は `CW_USEDEFAULT`（Windows の重ね方）に任せ、親（ダイアログ）があるときは親の中央にする。
- `parent`（ダイアログとモーダル）は「所有者」（`CreateWindowEx` の `hWndParent`）にする。所有されたウィンドウは常に所有者の上にあり、所有者と一緒に最小化される。`ParentLink` は `HWND` の値。
  - 所有者が別のスレッドのウィンドウだと、二つのスレッドの入力キューがつながる（`AttachThreadInput` と同じ）。これは Win32 の決まりで、避けない。
- `WM_CLOSE` は閉じずに `CloseRequested` を出す。閉じる前のハンドラを通り、`Session::close` が `DestroyWindow` する（[36](36-multi-window.md)）。
- 最大化と最小化：`ShowWindow(SW_MAXIMIZE / SW_RESTORE / SW_MINIMIZE)`。`WM_SIZE` の `SIZE_MAXIMIZED` を見て `Maximized` を出す。
- フルスクリーン：枠のない全面（ボーダーレス）にする。スタイルを `WS_POPUP` にし、ウィンドウのあるモニターの全体に `SetWindowPos` する。前のスタイルと `WINDOWPLACEMENT` を覚えておき、戻すときに使う。排他的なフルスクリーンは使わない（Chromium も同じ）。

### 窓の飾り

| `DecorationMode` | Windows |
|---|---|
| `Auto`、`Server` | システムの枠（`WS_OVERLAPPEDWINDOW`）。`Decorations::Server` を出す |
| `Client` | スタイルは `WS_OVERLAPPEDWINDOW` のまま、`WM_NCCALCSIZE` でクライアント領域を窓全体に広げる。スナップ、最大化のアニメーション、影はシステムのものが残る。`Decorations::Client` を出す |

- `Client` で最大化したときは、窓が画面の外に枠の太さだけはみ出すので、`WM_NCCALCSIZE` でその分を内側に縮める。
- `Client` のリサイズの縁：`WM_NCHITTEST` で、窓の端から枠の太さ（`GetSystemMetricsForDpi(SM_CXSIZEFRAME) + SM_CXPADDEDBORDER`）の内側を `HTLEFT` などにする。それ以外は `HTCLIENT` で、タイトルバーの部品（`title_bar`）に届く。
- `start_move`：`ReleaseCapture` のあと `WM_NCLBUTTONDOWN(HTCAPTION)` を送る。Windows が移動のループに入る（Aero Snap も効く）。
- `start_resize`：同じく `WM_NCLBUTTONDOWN(HTLEFT など)`。
- `show_window_menu`：`GetSystemMenu` を `TrackPopupMenu` で出し、選ばれたものを `WM_SYSCOMMAND` で送る。

## スタック

Windows のメインスレッドのスタックは 1 MiB で、Linux と macOS（8 MiB）より小さい。デバッグビルドでは、大きなビュー（`widgets` の例）を組むと 1 MiB を超えて落ちた（2 MiB で足りることを確かめた）。

- `App::run` は、呼ばれたスレッドのまま、8 MiB のファイバーに切り替えて全体を回す（`with_stack`、`stack.rs`）。`ConvertThreadToFiber` と `CreateFiberEx` を使う。
  - 別のスレッドに移すと、`root` が `Send` でなければならなくなる。ファイバーならスレッドは同じなので、ウィンドウ、メッセージキュー、スレッドローカルはそのまま使える。
  - パニックはファイバーの中で受け止め、元のファイバーに戻ってから投げ直す。
  - すでにファイバーのスレッド（他のライブラリが変えたもの）では、そのまま回す。
- ユーザーにリンカーの指定（`/STACK`）を求めない。
- `spawn_window` のスレッドは他の OS と同じ（Rust の既定の 2 MiB）。

## スケールとサイズ

- スケールは `Scale(dpi × 120 / 96)`。96、120、144、192 DPI（100%、125%、150%、200%）は、どれも 120 分の整数で割り切れる（120、150、180、240）。175% などもそのまま正確に表せる。
- バッファの大きさはクライアント領域の物理ピクセル（`WM_SIZE`）。R3（[01](01-pixel-model.md)）のとおり、これをそのままルートの制約にする。
- 別の DPI の画面に移ると `WM_DPICHANGED` が来る。Windows が勧める矩形（`lParam`）に `SetWindowPos` し、`Resized` を新しいスケールで出す。
- 最小化中（`SIZE_MINIMIZED`）は大きさが 0 になるが、`Resized` は出さず、描かない。戻ったら全面を描き直す（`take_exposed`）。

## イベントループ

```
loop {
    dispatch: 各ウィンドウの受け箱のイベントを渡す、タイマー、描く
    命令（開く、閉じる）
    wait: MsgWaitForMultipleObjectsEx([起こす合図], 締め切り, QS_ALLINPUT)
          → PeekMessage / TranslateMessage / DispatchMessage を溜まっている分だけ
}
```

- **受け箱：** ウィンドウプロシージャは `WindowEvent` を作って、ウィンドウの受け箱（`Rc<Shared>`、`GWLP_USERDATA` に置く）に入れるだけにする。`State` には触らない。
  - Win32 はこちらの呼び出しの途中で同じウィンドウのプロシージャを呼び返す（`SetWindowPos` の中の `WM_SIZE` など）。`State` を借りたまま呼び返されても壊れないようにするためである。macOS と同じ形。
  - その場で答えを返さなければならないもの（`WM_NCHITTEST`、`WM_NCCALCSIZE`、`WM_SETCURSOR`、`WM_GETMINMAXINFO`、IME の文字列）は、`Shared` の値だけで答える。
- **起こす：** 他のスレッド（画像のデコード、`ui_channel`、`shared_signal`、垂直同期のスレッド）は、セッションのイベントオブジェクトを `SetEvent` する。`MsgWaitForMultipleObjectsEx` が返る。メッセージを投げる（`PostThreadMessage`）より、モーダルなループの中でも消えない。
- **モーダルなループ（ライブリサイズ）：** 窓の縁や枠をドラッグしている間、`DefWindowProc` は自分のループを回し、こちらの `wait` に戻ってこない。macOS のライブリサイズと同じ問題である。
  - `wait` は `DispatchMessage` を呼んでいる間だけ、自分の `dispatch` を呼ぶ口（ポンプ）をスレッドローカルに置く。
  - `WM_ENTERSIZEMOVE` で窓にタイマー（`SetTimer`、およそ 1 フレーム）を付け、`WM_EXITSIZEMOVE` で外す。`WM_SIZE` と、ループ中の `WM_TIMER` はポンプを呼ぶ。その場で新しい大きさの絵が描かれ、アニメーションも止まらない。
  - ポンプは使っている間は外しておく。入れ子にはならない。
- **キーボードのメッセージ：** ループで `TranslateMessage` を呼び、`WM_CHAR` を作らせる。`WM_KEYDOWN` を受けたら、キューの次にある `WM_CHAR` を取り出して、そのキーの `text` にする（後述）。

## 起動

md3e の `gallery` は、プロセスを起こしてから最初のフレームが出るまで約 2.5 秒かかっていた（リリースビルド、Radeon 880M と RTX 5070 Laptop のハイブリッド構成）。大半は、使わない dGPU を起こす時間と、FXC でシェーダーをコンパイルする時間だった。いまは約 0.4 秒（キャッシュが無い初めての起動は約 1.5 秒）。

### 使う GPU

wgpu の DX12 は、アダプタを列挙するときに、DXGI が返すアダプタ全部に `D3D12CreateDevice` を呼んで機能を調べる（`wgpu-hal` の `dx12::Adapter::expose`）。D3 で眠っている dGPU もここで起こされる。`LowPower` で内蔵 GPU を選ぶのは、全部を調べたあとである。Wayland で NVIDIA の Vulkan ドライバを読ませないようにしたのと同じ問題（[06](06-platform-wayland.md) の「読み込む Vulkan ドライバ」）。

| `D3D12CreateDevice`（各 3 回） | 時間 |
|---|---|
| RTX 5070 Laptop（D3 から） | 0.72〜2.49 秒 |
| Radeon 880M | 0.10〜0.14 秒 |
| Microsoft Basic Render Driver | 7〜10 ms |

- wgpu には列挙するアダプタを絞る口が無いので、フォーク（`bea4dev/wgpu` の `adapter-filter` ブランチ、v30.0.1 から）に `Dx12BackendOptions::adapter_filter`（`Dx12AdapterFilter::All` / `Luids`）を足した。`Luids` のとき、LUID が入っていないアダプタにはデバイスを作らない。ワークスペースの `[patch.crates-io]` で、このブランチ（`https://github.com/bea4dev/wgpu`）を git で使う。コミットは Cargo.lock が決める。
- `Gpu::with_window` は、DXGI の `EnumAdapterByGpuPreference(MINIMUM_POWER)` の先頭（内蔵 GPU）の LUID だけを渡す（`anti-webui-wgpu` の `adapters.rs`）。アダプタを列挙するだけなら GPU は起きない（D3 のままなのを `DEVPKEY_Device_PowerData` で確かめた）。
  - Windows の「グラフィックの設定」でその exe を高パフォーマンスにしているとき（`HKCU\Software\Microsoft\DirectX\UserGpuPreferences` の、exe のパスの名前の値が `GpuPreference=2;`）は、`HIGH_PERFORMANCE` の先頭を使う。この経路はまだ実機で確かめていない。
  - 初めは、ウィンドウのあるモニターを出力に持つアダプタを選んでいた。ところが NVIDIA のドライバは、exe の名前がドライバのプロファイルにあるアプリ（`showcase.exe` がそうだった）を dGPU に回し、そのプロセスの DXGI にはモニターの出力が RTX 5070 側にあるように見せる。md3e の `showcase` は、そのせいで dGPU を起こして約 1.1 秒かかっていた（中身を `md3e_demo.exe` という名前で動かすと 0.44 秒、`gallery` を `showcase.exe` という名前にすると dGPU が起きた）。利用者のアプリも名前しだいで同じことになるので、モニターではなく省電力の順で選ぶ。
  - 外部モニターが dGPU につながっていても内蔵 GPU で描き、DWM がアダプタをまたいで写す。ハイブリッド構成のノートで、設定の無いアプリがふつうそうなるのと同じ。
  - DX12 で見つからなければ、次の `PRIMARY` と GL は絞らずに試す。
  - `IDXGIFactory6` が無いとき（Windows 10 1803 より前）は絞らない。
  - `ANTIWEBUI_ADAPTERS=all` か `WGPU_ADAPTER_NAME` があれば絞らない。

### シェーダーのコンパイル

DX12 の wgpu は WGSL を HLSL にし、FXC（`d3dcompiler_47.dll`）でコンパイルする。FXC は関数を全部インライン展開するので遅く、md3e のシェーダーは 1 本 80〜430 ms かかった（`slider.wgsl` が最も遅い）。md3e は 9 本を preload していて、最初のフレームの前に順にコンパイルしていたので、その間 1.25 秒止まっていた。

- preload されたシェーダーは、コアの数までのスレッドで並列にコンパイルする（[14](14-shaders.md) の「実行時の扱い」）。最初のフレームの描画は 1.25 秒から 0.44 秒になり、残りはほぼ `slider.wgsl` 1 本の時間である。
- `wgpu-hal` の DX12 はデバイスごとにコンパイル済みのシェーダーを持つので、ポップアップの `Renderer` ではコンパイルし直さない（2 つ目の `Renderer::new` は約 5 ms）。
- 時間のほとんどは FXC で、WGSL から HLSL を作るのは 1 本 1 ms 未満。`D3DCOMPILE_SKIP_OPTIMIZATION` にすると 2.5〜3 倍速くなるが、できるシェーダーが遅くなりうるので使わない。
- DXC（`dxcompiler.dll` を同梱するか、`static-dxc` で静的に組み込む）にすればさらに速くなるはずだが、同梱物が増えるので今は FXC のまま。

### シェーダーのキャッシュ

コンパイルしたシェーダーをディスクに残し、次の起動ではコンパイルしない。Chromium が GPU のシェーダーをディスクにキャッシュするのと同じ考え方で、Zed のようにビルド時にコンパイルしておく方法は、実行時に作るカスタムシェーダー（[14](14-shaders.md)）には使えない。

- wgpu の `PipelineCache` は Vulkan にしか無く、DX12 では何もしなかった。フォークで DX12 に実装した：コンパイルした DXBC（DXC なら DXIL）を、HLSL のソース、エントリポイント、ステージ、シェーダーモデル、コンパイラ、デバッグかどうかのハッシュ（128 ビット）で持つ。`get_data` で取り出し、`create_pipeline_cache` の `data` で戻す。シェーダーはアダプタによらないので、wgpu-core のヘッダのアダプタの欄は DX12 では固定にした。上限は 64 MiB。
- `anti-webui-wgpu` の `shader_cache.rs` が、`%LOCALAPPDATA%\AntiWebUI\shaders\<exe の名前>-<exe のパスのハッシュ>.bin` から読み、`Renderer` がパイプラインを作ったあと、増えていれば別のスレッドで書く（同じフォルダに書いてから `rename` で置き換える）。exe ごとに分けるのは、アプリどうしで上書きし合わないため。
- wgpu のバージョンが変わればヘッダで弾かれ、空から作り直す。読めないときも空から。
- DX12 のときだけ使う。`ANTIWEBUI_SHADER_CACHE=off` で使わない。
- `gallery` のキャッシュは約 100 KB。

### GPU を先に作る

`App::run` の最初に、別のスレッドで DX12 のインスタンス、アダプタ、デバイスを作り始める（`Gpu::start_early`、`early.rs`）。その間に、メインスレッドはウィンドウを作って表示する。`ShowWindow` は約 43 ms かかり、ほとんどは最初のフォーカスでの IME（TSF）の準備で、`DefWindowProc` の `WM_ACTIVATE` の中である。

- 選ぶアダプタは上の「使う GPU」と同じで、ウィンドウによらない。`Gpu::with_window` は、そのアダプタで Surface を作れるときに使い、作れなければ捨てて、いつもの手順で作る。
- `WGPU_BACKEND` があるときは先に作らない。別のスレッドのウィンドウ（`spawn_window`）は、いつもの手順で作る。

### 間接描画の検証

wgpu は、間接描画の引数を検証するためのコンピュートパイプラインを、デバイスを作るときに作る（`InstanceFlags::VALIDATION_INDIRECT_CALL`）。AntiWebUI は間接描画を使わないので、このフラグを外す。`request_device` が約 53 ms から約 27 ms になった。`WGPU_VALIDATION_INDIRECT_CALL` があればそれに従う。

### 計測

`gallery` のリリースビルドで、プロセスを起こしてから `DWMWA_CLOAKED` が外れる（最初のフレームが出る）までの時間（同じ exe の 2 回目以降、各 4 回）：

| | 最初のフレームが出るまで |
|---|---|
| 前 | 2.48〜2.51 秒 |
| アダプタを絞る | 1.72〜1.74 秒 |
| シェーダーを並列にコンパイル（`ANTIWEBUI_ADAPTERS=all`） | 1.67〜1.71 秒 |
| アダプタを絞り、並列にコンパイル | 0.95〜0.96 秒 |
| さらにシェーダーのキャッシュ | 0.47〜0.50 秒 |
| さらに GPU を先に作り、間接描画の検証を外す | 0.39〜0.46 秒 |
| md3e の `showcase`（省電力の GPU を選ぶようにした後） | 0.40〜0.43 秒（前は約 1.1 秒） |

- 5 ms ごとに cloak を見る PowerShell で計ったので、数十 ms の誤差がある。
- Zed（`--user-data-dir` で分けた、空のプロジェクト）と同じ方法で比べた。プロセスを起こしてから、ウィンドウの中身が単色でなくなるまで（画面を `BitBlt` で写して 31×31 点を見る、各 8 回）：Zed は 406〜422 ms（2 回目以降。ウィンドウは約 355 ms で出て、約 50 ms 後に描かれる）、`gallery` は 425〜451 ms。差は約 20〜40 ms。Zed は D3D11 で描き、シェーダーはビルド時にコンパイルしてある。
- キャッシュが無い初めての起動は約 1.5 秒（GPU を先に作る前に 1 回計った。exe も新しかったので、その約 250 ms を含む）。
- exe を初めて起動するときは、毎回約 250 ms 長い（ビルドした直後など。Defender やドライバが exe を調べる分と思われる）。
- キャッシュと GPU を先に作る前の内訳（プロセスの中の時刻）：ウィンドウを作って表示するまで約 50 ms、アダプタを絞る約 18 ms、`request_adapter` 約 128 ms（ほぼ Radeon の `D3D12CreateDevice`）、`request_device` 約 45 ms、Surface と `Renderer` 約 25 ms、最初の提示から cloak が外れるまで約 30 ms。

## 提示

- **自前のスワップチェーン（いまの既定）：** wgpu が DX12 で描くときは、`WindowRenderer` が DXGI のスワップチェーンを自分で持つ（`anti-webui-wgpu` の `dxgi.rs`）。wgpu の Surface は `Present(0, 0)` でフレームを丸ごと渡すだけで、変わった矩形を渡す口が無い。そのため DWM は、波のプログレス 1 本が動くだけでも、毎フレームウィンドウ全体を合成し直していた。
  - wgpu が submit するのと同じ `ID3D12CommandQueue` で `CreateSwapChainForComposition` を呼び、`FLIP_SEQUENTIAL`、3 枚、`PREMULTIPLIED` のアルファのスワップチェーンを作って、DirectComposition のビジュアルに付ける（最初のフレームが入ってから。下記）。DirectComposition のデバイスはスレッドに 1 つで、ウィンドウとポップアップで共有する。
  - バッファは `texture_from_raw` と `create_texture_from_hal` で wgpu のテクスチャとして包む（`COPY_DST`、最初の状態は `PRESENT`）。写したあと `transition_resources` で `PRESENT` に戻してから submit する。
  - フレームは残すテクスチャ（下記）に描き、変わったところだけをバックバッファに写す。`FLIP_SEQUENTIAL` のバッファは前に提示した中身を保つので、`GetCurrentBackBufferIndex` のバッファに最後に写したフレームから buffer age を求め、その間の変更矩形の和を写す（`DamageHistory`、Wayland と同じ）。DXGI は、変わっていない部分を前のフレームから写してはくれない（スクロール矩形を除く）。
  - `Present1(0, 0, …)` の dirty rects に、そのフレームの変更矩形を渡す。最初のフレームと、大きさが変わったフレームは全面。描く間隔はこちらの垂直同期の合図で決めるので、描きすぎない。
  - 大きさが変わってスワップチェーンを作り直すときは、`ResizeBuffers` ではなく新しいスワップチェーンを作り、ビジュアルの中身を差し替える。`ResizeBuffers` はバッファへの参照を全部放してからでないと呼べないので、GPU の仕事が終わるのを待つことになる（参照を放して GPU を待ってから呼ぶ形では、全画面にするときに落ちた）。古いスワップチェーンは、それまでに submit した仕事が終わるまで（`on_submitted_work_done`）持っておく。
  - 新しいスワップチェーンは、最初のフレームが入ってからビジュアルに付ける（`Swapchain::show`）。`Present1` のあとに空の submit をして、キューのフェンスが `Present1` より後まで進むのを待ち（最大 500 ms）、それから `SetContent` と `Commit` をする。それまでは古いスワップチェーンが見えている。最初のウィンドウとポップアップも同じで、ビジュアルは中身なしで作る。
    - 前は、作ったその場で `SetContent` と `Commit` をしてから描いていた。GPU がフレームを描き終える前に DWM が合成すると、中身の無いスワップチェーンが映り、ウィンドウが 1 フレーム丸ごと透けた。速くリサイズすると、スワップチェーンを作り直す段（256 px の境）でときどき起きていた。
    - 確かめ方：マゼンタの窓を後ろに置き、`gallery` を `SetWindowPos` で 60 px ずつ 700〜1800 px の間で伸び縮みさせ、変える前からウィンドウの中だった部分を画面から読んだ。前は 4 回中 2 回で、中央の 6 割ほどがマゼンタになった（縮めて 1024×768 に作り直す段）。直してからは 7 回とも 0 回。起動の時間は変わらない（`gallery` で 0.39〜0.40 秒）。
    - 広げたときに、新しく出た端がフレームの届くまで透けるのは別のことで、これでは変わらない。
  - DX12 でないとき、作れなかったとき、`ANTIWEBUI_PRESENT=surface` のときは wgpu の Surface を使う。`ANTIWEBUI_DEBUG_DAMAGE=1` で、どちらを使っているか（`DXGI swapchain` / `wgpu surface`）と、フレームごとの buffer age が出る。
  - 計測（md3e の `gallery`、リリースビルド、175%、Radeon 880M、120 Hz）。波のプログレスが動き続け、1 フレームの変更はウィンドウの 0.6%。GPU の使用率は WMI の `Win32_PerfFormattedData_GPUPerformanceCounters_GPUEngine` を 0.5 秒ごとに 10 回読んだ平均。スワップチェーンを作り直す時間は、ウィンドウの大きさを 40 px ずつ変えて計った：

| | wgpu の Surface | 自前のスワップチェーン |
|---|---|---|
| DWM の GPU 使用率 | 4.5〜5.6% | 0〜0.6% |
| アプリの GPU 使用率 | 3.8〜5.2% | 0〜1.0% |
| スワップチェーンを作り直す時間 | 11〜19 ms | 8〜13 ms |

  - 画面を 150 ms おきに読み、波が動いて映ることを確かめた（変わった矩形が DWM に届いている）。アプリの使用率が下がったのは、毎フレームの全面の写しが無くなったため。
- **wgpu の Surface（代わり）：** DX12 の flip model のスワップチェーンを DirectComposition のビジュアルに付けたもの（`Dx12SwapchainKind::DxgiFromVisual`）で、`PreMultiplied` のアルファを持てる。
  - 提示のモードは `Mailbox`（`Present(0, 0)`）。DWM が次の合成で最新の 1 枚を使う。
  - ポップアップの面も、それぞれの `HWND` に同じ方法で作る（`raw_handles`）。GPU は共有する。どちらの方法でも同じ。
  - **DX12 を最初に試す。** wgpu の既定（`PRIMARY`）では Vulkan が選ばれることがあり（Radeon 880M で起きた）、Vulkan の Win32 のスワップチェーンは不透明なので、ポップアップの影の部分が黒くなった。Windows では DX12、`PRIMARY`、GL の順に試す。`WGPU_BACKEND` があればそれに従う。
- **残す絵とスワップチェーンの余裕：** wgpu の Surface のスワップチェーンを作り直す（`configure`）と、GPU の仕事が全部終わるのを待つ。Radeon 880M で 1 回 25 ms かかり、ライブリサイズは 1 フレーム 30〜45 ms（20〜30 fps）になっていた。
  - フレームは、ウィンドウと同じ大きさのテクスチャ（`WindowRenderer` の `retained`）に描き、それをスワップチェーンの左上に写す（`copy_texture_to_texture`）。自前のスワップチェーンでは変わったところだけ、wgpu の Surface では全面を写す。テクスチャは大きさが変わったら作り直すが、待ちは無い。
  - スワップチェーンは 256 px 単位で大きめに取り、足りなくなったときと、512 px 以上余ったときだけ作り直す。余った部分は DirectComposition がウィンドウの外として切る（画面で確かめた）。
  - 残したテクスチャには前のフレームが入っているので、変わったところだけ描く（`render_damaged`）。表のスクロールで、描く画素が 100% から 40% になった。
  - スワップチェーンが写しを受けない（`COPY_DST` が無い）ときは、前のとおり全面を直に描く。
  - 計測（リリースビルド、1000×700 の論理サイズ、175%、Radeon 880M、120 Hz）：

| | 前 | 後 |
|---|---|---|
| ライブリサイズの 1 フレーム（p50） | 28.9 ms | 1.4 ms（作り直すときだけ約 38 ms） |
| ライブリサイズのフレームの間隔（p50） | 33.3 ms | 8.3 ms |
| 表のスクロールで描く画素 | 100% | 40% |

- **フレームの間隔：** 垂直同期のスレッド（セッションごとに 1 本）が `IDXGIOutput::WaitForVBlank` で待ち、来たらセッションを起こす。Chromium の `GpuVSyncWorker` と同じ考え方で、macOS の `CADisplayLink` と同じ役目をする。
  - 待つ出力は、セッションの最初の見えているウィンドウのあるモニター（`MonitorFromWindow` → DXGI の出力の `Monitor` と照らす）。
  - 提示したら「待ち」にし、垂直同期のスレッドを動かす。次の垂直同期が来たら「待ち」を解き、描き直しが要るならすぐ描く。
  - 入力が来て、待ちでなければ、次の垂直同期を待たずにすぐ描く。
  - 待つものが無ければ、スレッドは条件変数で眠る。止まっている間は CPU を使わない。
  - DXGI の出力が見つからないとき（リモートデスクトップなど）は `DwmFlush` で待つ。それも失敗すれば 16 ms ごと。
  - 垂直同期が来ないときのため、待ちは 100 ms で諦める。
- **画面に出た時刻：** 提示のあとの次の垂直同期の時刻（`QueryPerformanceCounter`）を画面に出た時刻とみなし、周期（モニターの `dmDisplayFrequency`）と合わせて `Pacing` に渡す。macOS と同じ近似で、DWM が 1 回遅れたときはそれだけずれる。
- **隠れているとき：** 最小化中（`IsIconic`）は描かない。戻ったら全面を描き直す。
- **最初のフレームまで隠す：** `WS_EX_NOREDIRECTIONBITMAP` のウィンドウには GDI の面が無いので、最初の提示までクライアント領域は透明になる。そのまま見せると、開くときに枠（`Client` の飾りでは影だけ）が中身なしで一瞬映る。デバッグビルドの `widgets` で約 760 ms、wgpu の Surface を作って最初のフレームを描くまでの間だった。
  - そこで、`ShowWindow` の前に `DWMWA_CLOAK` で隠し、最初の提示の後の垂直同期が来たら（`take_tick` が提示を受けたら）出す。見えている扱いなので、アクティブになり、大きさも決まり、Surface も作れる。Windows Terminal も同じことをする。
  - フレームが来ないとき（描画が失敗したなど）のため、2 秒で出す。
  - ポップアップは隠さない。透明な間は何も映らないだけで、枠が無いので目立たない。
  - 画面の画素を 5 ms ごとに読んで確かめた：隠れている間は後ろのものが映り、出たときにはもう中身（白）が映っている。

## 入力

| Win32 | `WindowEvent` |
|---|---|
| `WM_MOUSEMOVE` | `PointerMoved`。初めの 1 回で `TrackMouseEvent(TME_LEAVE)` |
| `WM_MOUSELEAVE` | `PointerLeft`。ただしポインタが自分のポップアップ（または自分のウィンドウ）に移っただけなら出さない |
| `WM_[LRM]BUTTON(DOWN/UP)`、`WM_XBUTTON*` | `PointerButton`。押したら `SetCapture`、全部離したら `ReleaseCapture`。時刻は `GetMessageTime` |
| `WM_MOUSEWHEEL`、`WM_MOUSEHWHEEL` | `Scroll`（`ScrollSource::Wheel`、`ScrollPhase::Single`）。量はノッチ（`WHEEL_DELTA` = 120 で 1）。縦は符号を反転する。座標は画面座標なので `ScreenToClient` する |
| `WM_KEYDOWN`、`WM_SYSKEYDOWN`、`WM_KEYUP`、`WM_SYSKEYUP` | `Key` |
| `WM_CHAR`（キーに続かないもの） | `Ime`（`commit`） |
| `WM_SETFOCUS`、`WM_KILLFOCUS` | `Focused` |
| `WM_CLOSE` | `CloseRequested` |

- ポップアップの上のポインタの座標は、ポップアップの原点（ウィンドウ座標）を足して、ウィンドウ座標にする。Wayland と同じく、core にはどの面の上かを渡さない。
- 精度の高いタッチパッドは DirectManipulation で受ける（次の節）。DirectManipulation が無いときや、受け取られなかった指は、`WM_MOUSEWHEEL` の小さな量（ノッチの端数）として来て、`Wheel` として扱う。

### タッチパッド

`WM_MOUSEWHEEL` だけだと、精度の高いタッチパッドのスクロールが滑らかにならない。

- Windows が `WM_MOUSEWHEEL` を送る間隔は、画面のリフレッシュとは関係なく、揃っていない。フレームごとの量がばらつき、来ないフレームもある。スクロールバーをつかむ操作（`WM_MOUSEMOVE`）は滑らかなのに、タッチパッドだけ遅く見えるのはこのため。
- 指が触れた・離れたが分からず（`ScrollPhase::Single`）、Windows の慣性も指の動きと区別できない。
- ピンチは Ctrl 付きのホイールになる。

そこで Chromium と同じく DirectManipulation を使う（`manipulation.rs`）。

- ウィンドウごとに `IDirectManipulationManager` とビューポートを作る。ビューポートは描かない（1000×1000）。設定は平行移動（X、Y、慣性、レール）と拡大縮小。`MANUALUPDATE` にして、こちらが頼んだときだけ変換を進める。
- 指が置かれると `DM_POINTERHITTEST` が来る。ポインタの種類が `PT_TOUCHPAD` なら `SetContact` でビューポートに渡し、ウィンドウはその指の `WM_MOUSEWHEEL` を受けなくなる。
- ビューポートが動いている間（`RUNNING`、`INERTIA`）は、垂直同期のスレッドに毎回の垂直同期を頼み、そのたびに `IDirectManipulationUpdateManager::Update` で 1 回だけ変換を進める。指が置かれてから `RUNNING` になるまでの間も、最大 30 回は進める。こうして、フレームごとに 1 回、時刻の揃った量が来る。
- 内容の変換（平行移動と倍率）の差を、物理ピクセルの `Scroll`（`ScrollSource::Touchpad`）か `Pinch` にする。ジェスチャーがどちらになるかは最初の動きで決める（倍率が変われば `Pinch`）。

| ビューポート | `WindowEvent` |
|---|---|
| `RUNNING` になって最初の動き | `Scroll`（`Began`）または `Pinch`（`Began`） |
| `RUNNING` の間の動き | `Scroll`（`Moved`）または `Pinch`（`Moved`） |
| `RUNNING` → `INERTIA` | `Scroll`（`Lifted { fling: false }`）。慣性は Windows が計算する。ピンチは `Ended` |
| `INERTIA` の間の動き | `Scroll`（`Momentum`） |
| `INERTIA` → `RUNNING`（指が戻った） | `Scroll`（`Held`）。慣性が止まり、次の動きが新しい `Began` になる |
| → `READY` | `Scroll`（`MomentumEnded`。慣性なしで離したときは先に `Lifted`）、ピンチは `Ended` |

- `READY` になったら、変換を `ZoomToRect` で元に戻し、次のジェスチャーが単位行列から始まるようにする。戻す間の変換の知らせは無視する。
- 座標は `GetCursorPos`、時刻は `GetTickCount`（`GetMessageTime` と同じ時計）。
- COM はウィンドウのあるスレッドごとに `CoInitializeEx(COINIT_APARTMENTTHREADED)` で始める。DirectManipulation が作れなければ、ホイールのままにする。
- 状態の移り変わりから出来事への変換は、単体テストで確かめている。実際のタッチパッドの指は合成できない（`CreateSyntheticPointerDevice` はタッチとペンだけ）ので、E2E テストではビューポートが作られることだけを見ている。

### キーボード

- `key`：`VK_*` から決まるもの（Enter、矢印、F1–F24、修飾キーなど）は `NamedKey`。それ以外は、Ctrl と Alt を除いた状態（Shift と CapsLock は効かせる）で `ToUnicodeEx` を呼んだ文字。キーボードの状態を変えない（デッドキーを壊さない）フラグ `0x4` を付ける。
- `text`：`TranslateMessage` が作った `WM_CHAR` を、`WM_KEYDOWN` の処理の中で `PeekMessage(PM_REMOVE)` して集める。UTF-16 のサロゲートの組もここでつなぐ。制御文字は捨てる。`WM_DEADCHAR` は文字にしない。
- AltGr（右 Alt）は Windows では Ctrl+Alt として届く。その組で文字が打たれたときは、`ctrl` と `alt` を外して渡す（`types_text` が真になる）。
- `WM_SYSKEYDOWN` は `DefWindowProc` に渡さない。Alt を離したときにメニューバーのモードに入り、次のキーを取られるからである。ただし Alt+F4 と Alt+Space は `DefWindowProc` に渡し、窓を閉じる、システムメニューを出す、が効くようにする。`WM_SYSCHAR` は捨てる（ビープを鳴らさない）。
- 繰り返しは `lParam` の 30 ビット目。
- IME が受けたキーは `VK_PROCESSKEY` で来る。これは core に渡さない。

## IME

IMM32 を使う（TSF は今後）。Chromium も長く IMM32 で、TSF に移ったのは最近である。

| IMM32 | core |
|---|---|
| `WM_IME_SETCONTEXT` | `ISC_SHOWUICOMPOSITIONWINDOW` を外して `DefWindowProc` へ。未確定文字列はこちらでインラインに描く |
| `WM_IME_STARTCOMPOSITION` | 何もしない（`DefWindowProc` に渡さず、既定の入力窓を出さない） |
| `WM_IME_COMPOSITION` の `GCS_RESULTSTR` | `Ime { commit }` |
| `WM_IME_COMPOSITION` の `GCS_COMPSTR` | `Ime { preedit: (文字列, 範囲) }`。範囲は変換中の文節（`GCS_COMPATTR` の `ATTR_TARGET_CONVERTED` / `ATTR_TARGET_NOTCONVERTED`）、無ければカーソル（`GCS_CURSORPOS`）。UTF-16 の位置をバイトにする |
| `WM_IME_ENDCOMPOSITION` | `Ime { preedit: None }` |

- `set_ime(Some(state))`：窓に既定の入力コンテキストを付け（`ImmAssociateContextEx(IACE_DEFAULT)`）、候補の窓の位置を `ImmSetCandidateWindow(CFS_EXCLUDE)` でカーソルの矩形にし、`ImmSetCompositionWindow(CFS_POINT)` も合わせる。日本語の IME はこれで候補が文字の下に出る。
- `set_ime(None)`：未確定の文字列があれば `ImmNotifyIME(NI_COMPOSITIONSTR, CPS_CANCEL)` で消し、入力コンテキストを外す（`ImmAssociateContextEx(NULL, 0)`）。テキスト入力以外で IME が文字を取らない。
- `surrounding` を使う再変換（`IMR_RECONVERTSTRING`）は今後。

## カーソル

`WM_SETCURSOR` で、クライアント領域（`HTCLIENT`）なら core の指定した形を `SetCursor` する。それ以外は `DefWindowProc` に任せ、リサイズの縁の形などはシステムのものになる。

| `CursorIcon` | Windows |
|---|---|
| `Default`、`Copy` | `IDC_ARROW`（コピーの形は無い） |
| `Pointer`、`Grab` | `IDC_HAND` |
| `Text` | `IDC_IBEAM` |
| `NotAllowed` | `IDC_NO` |
| `Grabbing`、`Move` | `IDC_SIZEALL` |
| `EwResize`、`NsResize` | `IDC_SIZEWE`、`IDC_SIZENS` |
| `Crosshair` | `IDC_CROSS` |
| `None` | `SetCursor(NULL)` |

## ポップアップ

Windows にもポップアップの役割は無い。X11 と同じく、自分で置き場所を決めるトップレベルのウィンドウで作る。

| 種類 | Windows | 外をクリックすると | 入力 |
|---|---|---|---|
| `Menu` | `WS_POPUP`、`WS_EX_NOACTIVATE \| WS_EX_TOOLWINDOW \| WS_EX_NOREDIRECTIONBITMAP`。所有者はメインウィンドウ（入れ子なら親のポップアップ） | 閉じる | 受ける |
| `Tooltip` | 同じ窓で、`WM_NCHITTEST` に `HTTRANSPARENT` を返す（クリックが下の自分のウィンドウに抜ける） | 閉じない | 素通り |
| `Bubble` | `Menu` と同じ窓。ウィンドウが動いたら置き直す | 閉じない | 受ける |

- ポップアップはアクティブにならない（`WS_EX_NOACTIVATE`、`WM_MOUSEACTIVATE` に `MA_NOACTIVATE`）。キーボードはメインウィンドウに残り、core はそこからメニューを操作する。Chromium のメニューも同じ形である。
- **置き場所：** X11 と同じく `place_popup` で決める。範囲はアンカーの中心を含むモニターの作業領域（`MonitorFromPoint` と `GetMonitorInfo` の `rcWork`）。ウィンドウ座標との変換は `ClientToScreen`。往復を待たないので、`PopupConfigured` はすぐに出る。
- **閉じる経路：**

| 経路 | 見つけ方 |
|---|---|
| 他のアプリをクリック、Alt+Tab | メインウィンドウの `WM_ACTIVATE(WA_INACTIVE)`。`Menu` を閉じる |
| タイトルバーなど自分の窓の枠を押す | `WM_NCLBUTTONDOWN`。`Menu` を閉じる |
| 自分のウィンドウの中を押す、Escape、別のメニュー | Wayland と同じ（core が閉じる） |
| メインウィンドウが動いた | `WM_MOVE`。`Menu` と `Tooltip` を閉じ、`Bubble` は置き直す |

### ポップアップの窓を使い回す

ポップアップの窓に wgpu の Surface を作ると、1 回約 55 ms かかる（Radeon 880M、リリースビルド）。内訳は、スワップチェーンと DirectComposition を作る `configure` が約 50 ms、`Renderer::new` が約 5 ms。GPU は空いていて、待っているのは wgpu-hal の中である。メニューを開くたびにこれがかかり、md3e のメニューは開くまで約 120 ms 止まっていた。

自前のスワップチェーンでも、ポップアップの窓と面は同じように使い回す。面を前もって作る時間は、どちらの方法でも約 11 ms だった（`gallery` が何も描いていないとき、512×512）。

- **閉じた窓を取っておく：** 閉じたポップアップの窓は壊さず、隠して（`SW_HIDE`）取っておく。次のポップアップはその窓を使う（`WindowData::reuse`、所有者は `GWLP_HWNDPARENT` で付け替える）。presenter の側も、閉じたポップアップの Surface を窓ごとに取っておき（`Presenter::spares`）、同じ窓の新しいポップアップにそのまま使う。取っておく数は、同時に開いていたポップアップの数まで。メインウィンドウを閉じるときに全部壊す（Surface が先）。
- **最初のフレームまで見せない：** ポップアップの窓は、最初のフレームを提示してから（`committed`）、`SetWindowPos(HWND_TOP, SWP_SHOWWINDOW)` で見せる。使い回した窓には前のポップアップの絵が残っているので、先に見せるとそれが一瞬映る。新しい窓でも、透明な間が無くなる。`HWND_TOP` は、取っておいた窓が同じ所有者の他の窓の下にあることがあるため。
- **前もって 1 つ作る：** 最初のメニューも待たないように、メインウィンドウの最初のフレームの後（次のフレーム、何も変わらなければ 300 ms 後）に、隠した窓を 1 つ作り、その上に 512×512 の Surface を作っておく（`Host::spare_popup_window`、`Presenter::prepare_spare`）。512 px あれば、たいていのメニューはスワップチェーンを作り直さずに済む。ウィンドウが映るのを遅らせないよう、最初のフレームでは作らない。

md3e の `menu`（301×292 px、175%）を開いてから画面に出るまで（リリースビルド、合成のクリックで 5 回）：

| | 前 | 後 |
|---|---|---|
| 最初 | 119 ms | 40〜74 ms |
| 2 回目から | 約 120 ms | 7〜18 ms |

最初に残るのは、ポップアップの `Renderer` の最初の描画（約 19 ms。グリフやアイコンのキャッシュが空）と、core がメニューを初めて組み立てる分である。`Renderer` をウィンドウの間で共有すれば前者は無くなるが、今後とする。

## クリップボード

- `CF_UNICODETEXT` で読み書きする。書くときは `\n` を `\r\n` にし、読むときは戻す。
- 開くのは `OpenClipboard(hwnd)`。他のアプリが開いていれば、少し待って数回やり直す。
- 受ける要素があるときは、ファイル（`CF_HDROP`）と画像（登録形式の `PNG`、なければ `CF_DIB` を PNG に直す）も読む（[43](43-files.md)）。
- Windows に primary selection は無い。`ClipboardKind::Primary` の書き込みは捨て、読み出しには答えない（macOS と同じ）。

## 複数ウィンドウ

- 1 つのスレッドのセッションが、そのスレッドで作った全部のウィンドウを持つ。`spawn_window` は新しいスレッドで `Session::join` し、そのスレッドでウィンドウを作って回す。
- 起こす合図（イベントオブジェクト）と垂直同期のスレッドはセッションごと。
- `ParentLink` は `HWND`。別のスレッドのウィンドウの所有者にもなれる（上の「入力キューがつながる」に注意）。

## ドラッグ＆ドロップ

アプリの中の DnD は core だけで動く（`supports_drag` が偽）。

外からは、ファイルのドロップだけを `WM_DROPFILES` で受ける。落としたときに初めて届くので、重なっている間の表示は出ない。`DragEntered` と `DragDropped` を続けて出し、core からは普通のドロップに見える。

今後は OLE の DnD にする。

- 受ける側：`RegisterDragDrop` で `IDropTarget` を登録する。`DragEnter` / `DragOver` / `DragLeave` / `Drop` を `DragEntered` などにし、`IDataObject` の形式（`CF_UNICODETEXT` は `text/plain;charset=utf-8`、`CF_HDROP` は `text/uri-list`）を MIME の名前に直す。
- 渡す側：`DoDragDrop` はモーダルなループなので、ライブリサイズと同じくポンプで描き続ける。

## Chromium との比較

| | Chromium | AntiWebUI |
|---|---|---|
| ウィンドウ | 自前の `HWND`（`HWNDMessageHandler`） | 自前の `HWND` |
| 描画 | DirectComposition と DXGI のスワップチェーン、`Present1` の dirty rects | 同じ（スワップチェーンは自前、描くのは wgpu）。代わりに wgpu の Surface |
| 垂直同期 | `D3DKMTWaitForVerticalBlankEvent` のスレッド | `IDXGIOutput::WaitForVBlank` のスレッド |
| IME | TSF（以前は IMM32） | IMM32 |
| ポップアップ | アクティブにならないトップレベルの窓 | 同じ |
| タッチパッド | DirectManipulation | DirectManipulation（無ければ `WM_MOUSEWHEEL`） |

## 段階

| 段階 | 内容 | 状態 |
|---|---|---|
| W1 | ウィンドウ、イベントループ、ライブリサイズ、DPI、マウス、キーボード、カーソル、wgpu の Surface、垂直同期、スタック | 2026-11-08 に作った |
| W2 | IME（IMM32）、クリップボード、ポップアップ、フルスクリーン、最大化、CSD、複数ウィンドウ | 2026-11-08 に作った |
| W3 | タッチパッド（DirectManipulation：スクロール、慣性、ピンチ） | 2026-11-08 に作った |
| W4 | OLE の DnD | 今後（ファイルのドロップは `WM_DROPFILES` で受ける。未実行） |
| W5 | 自前のスワップチェーンと `Present1` の dirty rects | 2026-11-11 に作った |
| W6 | TSF、再変換 | 今後 |

### 確かめたこと（2026-11-08、Windows 11、175% の画面）

`cargo test -p anti-webui-app --test windows`（23 項目、すべて通る）：

- ウィンドウが、最初のフレームまで隠れたあと出ている（`DWMWA_CLOAKED`）。
- クライアント領域が論理サイズ × スケール（400×300 → 700×525）で、core がその論理サイズでレイアウトする。
- クリック、右クリック、ホイール（下にスクロール）。
- ウィンドウが DirectManipulation のビューポートを持つ（タッチパッドの指そのものは合成できない）。
- キーが `TranslateMessage` の文字を打つ、Backspace、キーに続かない文字（`WM_CHAR`）、Ctrl+A。
- ポップアップが自分のウィンドウになり、その上のクリックが届き、外のクリックで閉じる。
- 画面の画素（`GetPixel`）で、ポップアップが映り、影の外側に後ろのウィンドウが透けている。Vulkan を選ばせると、影の外側が黒（`(0, 0, 0)`）になってこの項目が落ちる。
- リサイズでレイアウトし直す（175% で割り切れない大きさは、近い整数の物理ピクセルになる）。
- 最大化、フルスクリーン（画面を覆う）と、そこからの戻り。
- `open_window` と `spawn_window`（別のスレッドのウィンドウ）が開き、閉じる。
- 閉じるボタン（`WM_CLOSE`）が閉じる前のハンドラを通る。

`widgets`、`showcase`、`multi_window`、`svg` の例が、175% の画面で描かれることも見た（`ANTIWEBUI_DUMP_FRAME`）。

### まだ確かめていないこと

- 実際の IME（Microsoft IME など）での未確定文字列と候補の窓の位置。合成のメッセージでは、IMM32 の入力コンテキストを動かせない。
- 手での操作：ライブリサイズ中の描画（ポンプ）、`Client` の飾りの縁でのリサイズ、モニターをまたいだときの `WM_DPICHANGED`、ポップアップの影の透け方、他のアプリのクリックでメニューが閉じること。
- 垂直同期のスレッドが、リフレッシュレートの違う複数のモニターでどう振る舞うか。
- 実際のタッチパッドでの DirectManipulation：スクロールの向き、1 回のジェスチャーで長く動かしたとき、慣性、ピンチ。

## やらないこと

- 排他的なフルスクリーン。
- GDI や Direct2D での描画。
- Windows 7 と 8（Per-Monitor v2 は Windows 10 1703 から）。

## 確かめ方

```sh
cargo test -p anti-webui-app --test windows
cargo test -p anti-webui-windows
cargo run -p anti-webui --example showcase
cargo run -p anti-webui --example widgets
cargo run -p anti-webui --example multi_window
# ダメージの出方と buffer age を見る（ANTIWEBUI_PRESENT=surface で wgpu の Surface と比べる）
ANTIWEBUI_DEBUG_DAMAGE=1 cargo run -p anti-webui --example widgets
# GPU を絞らずに起動して比べる（dGPU が起きて、最初のフレームが遅れる）
ANTIWEBUI_ADAPTERS=all cargo run --release -p anti-webui-md3e --example gallery
# シェーダーのキャッシュを使わずに起動して比べる
ANTIWEBUI_SHADER_CACHE=off cargo run --release -p anti-webui-md3e --example gallery
```

wgpu のフォークは `https://github.com/bea4dev/wgpu` の `adapter-filter` ブランチ。フォークを手元で変えながら試すときは、`[patch.crates-io]` の各行を一時的に `path = "../wgpu/<クレート>"` にする。フォークを push したあとは `cargo update -p wgpu-hal` などで Cargo.lock のコミットを進める。

手で確かめること：125% と 150% の画面で枠線がにじまないこと、モニターをまたいだときに大きさが合うこと、ライブリサイズ中に絵がついてくること、日本語 IME（Microsoft IME）で未確定文字列がインラインに出て候補の窓が文字の下に出ること、メニューが他のアプリのクリックで閉じること。
