# WASI 0.3 双方向ストリームパイプラインサンプル

このプロジェクトは、WASI 0.3 の `stream` と `future` を用いてホストからゲストへ `stream<u8>` を流し込み、2 段構成のゲストパイプラインで処理しながら変換済みレコードのストリームをホストへ返す双方向ストリーミングのサンプル実装です。ゲスト側を Rust、ホスト側を JavaScript で実装しています。

## 検証する仕組みとシナリオ

ホストが `AsyncIterable` として渡す任意チャンク分割のバイト列を、ゲスト側で逐次フレーミングおよび NDJSON 解析しながら並行に結果を返します。このサンプルでは次の 4 シナリオを実行して挙動を確認します。

- 任意チャンク分割・結合の行フレーミングと正常 EOF 伝播
- ホスト側からの途中クローズによる上流プロデューサへの終了伝播
- NDJSON パースエラーの完了 `future` への伝播と上流停止
- 不正 UTF-8 バイト列検出時のステージ間エラー伝播

WASI 0.3 の `stream` はチャンク境界を保存しないため、ステージ 1 の `line-framer` がバイト境界の分割や複数行結合、末尾改行なしの EOF を吸収して 1 行ごとの `framed-line` へ切り出します。また、`stream` と `future` はどちらもランデブー転送を行うため、入力の読み取りと出力の書き込みを `wit_bindgen::spawn_local` で別タスクへ分離し、完了 `future` へ書き込む前に出力・入力ハンドルを明示的に破棄してデッドロックを防いでいます。

## コンポーネント構成

全体は 2 つの Rust コンポーネントと 1 つの JS ホストで構成しています。

```text
JS ホスト ──(stream<u8>)──> ndjson-processor ──(stream<u8>)──> line-framer
                                  ▲                               │
                                  └──(stream<framed-line>, future)┘
   │
   └──<──(stream<processed-event>, future<result<pipeline-summary, pipeline-error>>)──
```

ワークスペース内の主なファイルは次の通りです。

- [wit/world.wit](wit/world.wit)
- [crates/framer/src/lib.rs](crates/framer/src/lib.rs)
- [crates/processor/src/lib.rs](crates/processor/src/lib.rs)
- [host/index.js](host/index.js)
- [Makefile](Makefile)

[wit/world.wit](wit/world.wit) では、`framed-line`、`processed-event`、`pipeline-summary`、`pipeline-error` の共有型と、`framer` および `processor` インターフェースを定義しています。[crates/framer/src/lib.rs](crates/framer/src/lib.rs) は `stream<u8>` をチャンク単位で読み取り、UTF-8 検証と改行区切りのフレーミングを行って `stream<framed-line>` と完了 `future` を返します。

[crates/processor/src/lib.rs](crates/processor/src/lib.rs) は受け取った `stream<u8>` を `framer::frame_lines` へ中継し、得られた行ストリームから NDJSON レコードを解析してサービス別の累計件数と平均レイテンシを計算します。ループ終了時は `out_tx` の破棄、`lines` の破棄、`framer_done` の待機、`done_tx` への書き込みという順序を守り、双方向のランデブー転送を安全に完了させます。

## ビルドと実行方法

動作には `wasm32-wasip3` ターゲットを持つ Rust 1.100 以降、`wac`、`wasm-tools`、および JSPI を有効にできる Node.js が必要です。

最初に一度だけ `host` ディレクトリで依存パッケージを導入します。

```sh
cd host
npm install
```

続いてプロジェクト直下でビルドから実行までをまとめて進めます。

```sh
make
```

`make` を実行すると 2 クレートのビルド、コンポーネント検証、`wac` による合成、`jco` によるトランスパイル、Node.js での全シナリオ実行を順番に行います。ホスト側の実行だけをやり直す場合は `make run`、生成物を削除する場合は `make clean` を使用します。
