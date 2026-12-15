# WASI 0.3 stream のキャンセル・タイムアウト・ファンイン合流サンプル

このプロジェクトは、WASI 0.3 の `stream` と `future` を用いた協調キャンセル、ゲスト側タイムアウト、および 2 つの並行ストリームを 1 つへまとめるファンイン合流のサンプル実装です。ゲスト側を Rust、ホスト側を JavaScript で実装しています。

## 検証するパターン

実運用のストリーミング処理では、呼び出し側からの明示的な中断や時間制限による打ち切り、複数ソースからの合流制御が求められます。このサンプルでは次の 2 テーマを検証します。

- ホストからの協調キャンセルと `wasi:clocks/monotonic-clock@0.3.0` によるタイムアウト
- 1 対 1 所有権の下での 2 ストリームファンイン合流と終了伝播

単一実行の `start-single` では、ホストが渡す `cancel` 用 `future` による協調キャンセルと、ゲスト側の `monotonic-clock` によるタイムアウトを扱います。どちらの経路で終了した場合も `workload::teardown` を確実に実行し、完了 `future` で `ok`、`cancelled`、`timed-out`、および失敗時の `failed` を区別します。

合流実行の `start-merged` では、`bench-workload-a` と `bench-workload-b` をそれぞれのランナーで並行実行し、`bench-merger` が両方のストリームを 1 つのタグ付きストリーム `stream<tagged-metric>` へ統合します。ホストのキャンセル通知は両ランナーへ扇状に伝播し、一方のランナーが致命的エラーで失敗した場合は他方のランナーを停止して結果を伝播します。

## コンポーネント構成

全体は 5 つの Rust コンポーネントと 1 つの共有コアライブラリ、および 1 つの JS ホストで構成しています。

```text
bench-workload-a ──> bench-runner-a ──┐
                                      ├──> bench-merger ──> JS ホスト
bench-workload-b ──> bench-runner-b ──┘
```

ワークスペース内の主なファイルは次の通りです。

- [wit/world.wit](wit/world.wit)
- [wit/deps/clocks.wit](wit/deps/clocks.wit)
- [crates/workload-a/src/lib.rs](crates/workload-a/src/lib.rs)
- [crates/workload-b/src/lib.rs](crates/workload-b/src/lib.rs)
- [crates/runner-core/src/lib.rs](crates/runner-core/src/lib.rs)
- [crates/runner-a/src/lib.rs](crates/runner-a/src/lib.rs)
- [crates/runner-b/src/lib.rs](crates/runner-b/src/lib.rs)
- [crates/merger/src/lib.rs](crates/merger/src/lib.rs)
- [host/index.js](host/index.js)
- [Makefile](Makefile)

[crates/runner-core/src/lib.rs](crates/runner-core/src/lib.rs) はキャンセル `future`、`monotonic-clock::wait-for` によるタイムアウト、サンプル送信の 3 つを `futures::future::select` で競合させます。どの経路で中断した場合も `workload::teardown` を実行してからストリームを閉じ、最後に完了ステータスを書き込みます。

[crates/merger/src/lib.rs](crates/merger/src/lib.rs) は 2 つのランナーから受け取った `StreamReader` を `futures::stream::select` で並行に読み取り、送出元タグを付けて単一ストリームへ書き出します。また、WASI 0.3 の `future` も 1 対 1 所有権を持つため、ホストから受け取った 1 本のキャンセル `future` を直接 2 箇所へ渡さず、ランナーごとに新しい `future` ペアを作成して伝播させています。

## 実装上の注意点

ホストからゲストへ渡すキャンセル用 `future` の型には、ペイロードを持たない `future` ではなく `future<bool>` を採用しています。検証に使用した `@bytecodealliance/jco` 1.43.0 では、ホストからゲストへ渡す単位 `future` 引数に対して要素メタデータの `align32` に `null` が出力され、書き込み時の型検査で例外が発生するためです。`future<bool>` を用いることで、`true` を協調キャンセル、`false` をキャンセルなしでのチャネル解放として安全に区別できます。

また、`bench-workload-a` と `bench-workload-b` の同期関数内では `eprintln!` を呼ばず、ログ出力は非同期タスクを持つランナー側とマージャー側に集約しています。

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

`make` を実行すると 5 コンポーネントのビルド、コンポーネント検証、`wac plug` による合成、`jco` によるトランスパイル、Node.js での全 7 シナリオ実行を順番に行います。ホスト側の実行だけをやり直す場合は `make run`、生成物を削除する場合は `make clean` を使用します。
