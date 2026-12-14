# WASI 0.3 stream エラーハンドリングサンプル

このプロジェクトは、WASI 0.3 の `stream` を扱う際に発生するエラーを 3 通りの設計パターンで処理するサンプル実装です。ゲスト側を Rust、ホスト側を JavaScript で実装しています。

## 検証する 3 つのシナリオ

ストリームを返す処理では、失敗が起きるタイミングと継続可否によって設計が分かれます。このサンプルでは次の 3 パターンを同一のベンチマーク題材で比較します。

- ストリーム返却前の失敗を返すパターン
- 要素ごとの一時的な失敗を運びつつ計測を継続するパターン
- ストリーム返却後の致命的失敗と後処理失敗を分離して返すパターン

1 つ目の `start-checked` は `result<stream<T>, bench-error>` を返します。設定値の検証や同期的な `setup` の失敗をストリーム生成前に判定して返却します。

2 つ目の `start-per-item` は `stream<result<T, sample-error>>` を返します。個別の試行が一時的に失敗してもストリームを閉じず、後続のサンプル計測を継続します。

3 つ目の `start-with-completion` は `tuple<stream<T>, future<result<_, bench-error>>>` を返します。データ本体は `stream` で流し、計測途中の致命的失敗やストリーム終了後の `teardown` 失敗を `future` で伝えます。

## コンポーネント構成

全体は 3 つの Rust コンポーネントと 1 つの JS ホストで構成しています。

```text
bench-workload ──> bench-runner ──> bench-mapper ──> JS ホスト
```

ワークスペース内の主なファイルは次の通りです。

- [wit/world.wit](wit/world.wit)
- [crates/workload/src/lib.rs](crates/workload/src/lib.rs)
- [crates/runner/src/lib.rs](crates/runner/src/lib.rs)
- [crates/mapper/src/lib.rs](crates/mapper/src/lib.rs)
- [host/index.js](host/index.js)
- [Makefile](Makefile)

[wit/world.wit](wit/world.wit) では `fault-mode` による障害注入と、`runner` および `reporter` の 3 種類の関数を定義しています。[crates/workload/src/lib.rs](crates/workload/src/lib.rs) は指定された `fault-mode` に応じて `setup` 失敗、一時失敗、致命的失敗、および `teardown` 失敗を発生させます。

[crates/runner/src/lib.rs](crates/runner/src/lib.rs) は 3 つの関数を実装します。`start_with_completion` では、デッドロックを防ぐため `done_tx.write` を待つ前に書き込み端 `tx` を破棄しています。[crates/mapper/src/lib.rs](crates/mapper/src/lib.rs) は上流のストリームと完了 `future` を下流のホストへ中継します。

## 実装と検証で得た注意点

`wasm32-wasip3` ターゲットでは標準エラー出力も非同期ストリーム経由で処理されます。そのため、`async` ではない同期的な WIT 関数としてエクスポートされた `bench-workload` の中で `eprintln!` を呼ぶと、`jco` 実行時に同期タスク内でのブロック禁止エラーが発生する場合があります。このサンプルでは `bench-workload` からログ出力を省き、非同期コンポーネントである `bench-runner` と `bench-mapper` 側でログを記録しています。

また、`start_with_completion` のように `stream` と `future` を併用する場合、どちらも書き手と読み手が揃うまで待機するランデブー転送を行います。ホスト側が `for await` でストリーム末尾まで読んでから `future` を待つ構造では、ゲスト側が `tx` を閉じてから `done_tx.write` を呼ぶ順序が必須です。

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

`make` を実行すると 3 クレートのビルド、コンポーネント検証、`wac` による合成、`jco` によるトランスパイル、Node.js での全シナリオ実行を順番に行います。ホスト側の実行だけをやり直す場合は `make run`、生成物を削除する場合は `make clean` を使用します。
