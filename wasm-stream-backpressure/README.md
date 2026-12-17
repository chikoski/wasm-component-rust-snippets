# WASI 0.3 stream バックプレッシャ・バッチサイズ検証サンプル

このプロジェクトは、WASI 0.3 の `stream` におけるバッチ書き込み、読み手側のバッファ容量、部分転送、および遅い読み手からのバックプレッシャ伝播を検証するサンプル実装です。ゲストコンポーネントは Rust で実装し、合成済みコンポーネントを Wasmtime 51 の Rust ホストと `jco` を用いた Node.js ホストの双方でそのまま実行します。

## 検証する項目

パイプラインの各境界における転送効率とバックプレッシャの挙動を観測するため、以下の項目を比較します。

- `write_one` と `write_all` の境界横断コスト比較
- 書き手バッチサイズ超過時の部分転送と残余再開
- 遅い読み手によるバックプレッシャ伝播と計測区間の非干渉
- バッチ途中でのストリームクローズと後処理の実行
- 同一 `.wasm` コンポーネントの複数ランタイム実行

`bench-runner` と `bench-mapper` は、設定された `write-mode` とバッチサイズに応じて `tx.write_one` または `tx.write` と `tx.write_buf` のループを使い分けます。Wasmtime 51 ホスト側は `StreamConsumer` のバッファ容量と読み取り前遅延を切り替え、境界横断回数や部分転送回数、書き込み待機時間を記録します。

## コンポーネント構成

全体は 3 つの Rust ゲストコンポーネントを `wac plug` で合成したパイプラインと、2 種類のホストで構成しています。

```text
bench-workload ──> bench-runner ──> bench-mapper ──> Wasmtime 51 ホスト / JS ホスト
```

ワークスペース内の主なファイルは次の通りです。

- [wit/world.wit](wit/world.wit)
- [crates/workload/src/lib.rs](crates/workload/src/lib.rs)
- [crates/runner/src/lib.rs](crates/runner/src/lib.rs)
- [crates/mapper/src/lib.rs](crates/mapper/src/lib.rs)
- [host-rust/src/main.rs](host-rust/src/main.rs)
- [host/index.js](host/index.js)
- [Makefile](Makefile)

[wit/world.wit](wit/world.wit) では `write-mode`、`bench-config`、`pipeline-stats` を定義し、`runner` と `reporter` の `start` がストリームと統計情報用 `future` のタプルを返すようにしています。[crates/runner/src/lib.rs](crates/runner/src/lib.rs) では `workload::run` の時間計測区間からストリーム書き込みの待機を分離し、バックプレッシャが発生しても対象処理の計測値が汚染されない構造にしています。

[host-rust/src/main.rs](host-rust/src/main.rs) は Wasmtime 51 の `StreamConsumer` と `FutureConsumer` を実装し、`Vec::with_capacity` で指定容量の読み取りと `tokio::time::sleep` による人工的な読み取り遅延を与えます。[host/index.js](host/index.js) は、同じ `dist/bench-pipeline.wasm` を `jco` でトランスパイルして Node.js 上で実行します。

## ビルドと実行方法

動作には `wasm32-wasip3` ターゲットを持つ Rust 1.100 以降、`wac`、`wasm-tools` が必要です。JavaScript ホストも実行する場合は、JSPI を有効にできる Node.js と `npm` を用意してください。

プロジェクト直下でゲストのビルド、コンポーネント検証、`wac` 合成、および Wasmtime 51 ホストの実行をまとめて行うには次のコマンドを実行します。

```sh
make
```

Wasmtime 51 ホストへ任意のパラメータを渡して単発実行する場合は、`host-rust` 配下で `--single` オプションを指定します。

```sh
cd host-rust
cargo run --release -- --single --write-mode all --runner-batch 16 --mapper-read-cap 4 --mapper-batch 16 --host-read-cap 6 --host-delay-ms 10 --target-samples 32
```

同じ `dist/bench-pipeline.wasm` を再コンパイルせずに Node.js 上で実行する場合は、`host` ディレクトリで依存関係を導入してから `transpile` と `run-js` を実行します。

```sh
cd host && npm install && cd ..
make transpile run-js
```

ビルド成果物とトランスパイル生成物を削除する場合は `make clean` を使用します。
