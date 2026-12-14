# wasm-component-rust-snippets

このリポジトリは、WebAssembly Component Model と WASI を Rust で扱うためのサンプルコード集です。各ディレクトリは独立したテーマに対応しています。多くのサンプルは WASI 0.3 を対象とした `wasm32-wasip3` ターゲット向けに構成しています。スレッドや低レベル ABI を扱う一部サンプルは `wasm32-wasip1-threads` または `wasm32-unknown-unknown` を使用します。

## ディレクトリ構成

リポジトリ直下には、機能や目的ごとに 10 個のサンプルディレクトリがあります。

- `canonical-abi`
- `component-composition`
- `grep-wasm`
- `threads`
- `wasi-cli`
- `wasi-http`
- `wasm-stream`
- `wasmtime-examples`
- `wit-examples`
- `wit-resources`

`canonical-abi` には、メモリレイアウトや ABI の挙動を確認する Rust コードと WAT ファイルが含まれます。`wasm32-unknown-unknown` ターゲットでのビルドとユニットテストに対応しています。

`component-composition` は、複数のコンポーネントを結合して 1 つの CLI アプリケーションを構成する例です。計算、文字列整形、分数演算、リソース管理の各コンポーネントを `wac plug` で合成します。合成手順は Deno スクリプトの `component-composition/scripts/build.ts` にまとめています。

`grep-wasm` は、フィルタ処理とホスト側 CLI を組み合わせるサンプルです。`filter-id` と `grep-cli` がゲスト側コンポーネントを担当します。`grep-cli-dynamic-linking` は、Wasmtime を使って動的にコンポーネントを連結するネイティブホストです。

`threads` は、WebAssembly スレッドの実装と実行を扱うディレクトリです。`hello-threads` は `wasm32-wasip1-threads` ターゲットでビルドするゲストモジュールです。`wasi-threads-runtime` は、Wasmtime と `wasmtime-wasi-threads` を用いてスレッド対応モジュールを実行するネイティブホストです。

`wasi-cli` は、WASI のコマンドラインアプリケーションを示すサンプル群です。`hello-wasi-cli` は標準出力へ文字列を出力します。`wasi-cli-filesystem` はファイルシステムの読み書きを扱う例です。

`wasi-http` は、WASI 0.3 の `wasi:http/service` を利用した HTTP ハンドラのサンプルです。`hello-world-http` がコンポーネント本体を提供します。`hello-world-http-docker` には Spin 向けの定義ファイルとコンテナ定義が含まれます。

`wasm-stream` は、WASI 0.3 で導入された Component Model の `stream` 型を扱うベンチマークサンプルです。`crates` 配下の `workload`、`runner`、`mapper` の 3 つのクレートを `wac plug` でパイプラインに合成します。JavaScript 側のホストは `jco` でトランスパイルしたコンポーネントを Node.js 上で実行します。

`wasmtime-examples` は、ホストアプリケーションからコンポーネントを呼び出す例です。`wasmtime-reactor-component` は Wasmtime の `bindgen!` マクロを用いてリアクタコンポーネントをネイティブ側から呼び出します。

`wit-examples` は、WIT の有無による違いを比較するサンプルです。`fraction-with-wit` は WIT を定義して `wasm32-wasip3` コンポーネントとしてビルドします。`fraction-without-wit` は WIT を使わずに `wasm32-unknown-unknown` でビルドします。TypeScript ホストからの利用例も含まれます。

`wit-resources` は、WIT の `resource` 型を定義して状態を持つオブジェクトを公開する例です。`counter` クレートはカウンタリソースを実装しています。ユニットテストとコンポーネントビルドの両方に対応しています。

## 前提ツールチェーン

各サンプルのビルド、検証、実行には以下のツールチェーンが必要です。すべてを一度に導入する必要はありません。対象サンプルのターゲットや実行環境に合わせて準備してください。

- Rust 1.100.0 以降
- `wasm32-wasip3`
- `wasm32-wasip1-threads`
- `wasm32-unknown-unknown`
- Wasmtime 46 以降
- `wasm-tools`
- `wac-cli`
- `wkg`
- `@bytecodealliance/jco`
- `@bytecodealliance/preview3-shim`
- Spin
- Deno

Rust ツールチェーンは 1.100.0 以降を使用します。ターゲットとして `wasm32-wasip3`、`wasm32-wasip1-threads`、`wasm32-unknown-unknown` を `rustup target add` で追加してください。

Wasmtime は WASI 0.3 に対応した 46 以降を使用します。コンポーネントの検証には `wasm-tools` を使用します。コンポーネントの合成には `wac-cli` が提供する `wac` コマンドを使用します。WIT パッケージの取得や解決には `wkg` を使用します。

JavaScript ホストで `wasm-stream` を実行する場合は、WASI 0.3 対応版の `@bytecodealliance/jco` および `@bytecodealliance/preview3-shim` が必要です。これらは `wasm-stream/host/package.json` に定義しています。HTTP サンプルを Spin で実行する場合は、WASI 0.3 対応版の Spin が必要です。`component-composition` の合成スクリプトを実行する場合は Deno を用意してください。

## 基本のビルドと検証コマンド

最初に、必要な Rust ターゲットを追加します。

```sh
rustup target add wasm32-wasip3 wasm32-wasip1-threads wasm32-unknown-unknown
```

WASI 0.3 コンポーネントをビルドする場合は、各クレートのディレクトリで `wasm32-wasip3` を指定します。生成した `.wasm` ファイルは `wasm-tools validate --features all` で検証します。以下は `wasi-cli/hello-wasi-cli` の例です。

```sh
cargo build --manifest-path wasi-cli/hello-wasi-cli/Cargo.toml --target wasm32-wasip3 --release
wasm-tools validate --features all wasi-cli/hello-wasi-cli/target/wasm32-wasip3/release/hello-wasi-cli.wasm
```

`component-composition` では、全 5 クレートをビルドした後に合成スクリプトを実行します。

```sh
deno run -A component-composition/scripts/build.ts
```

`wasm-stream` では、`Makefile` の `compose` ターゲットでビルド、検証、合成を順番に実行します。

```sh
make -C wasm-stream compose
```

スレッドサンプルの `threads/hello-threads` は `wasm32-wasip1-threads` でビルドします。

```sh
cargo build --manifest-path threads/hello-threads/Cargo.toml --target wasm32-wasip1-threads --release
```

低レベル ABI サンプルの `canonical-abi` や `wit-examples/fraction-without-wit` は `wasm32-unknown-unknown` でビルドします。

```sh
cargo build --manifest-path canonical-abi/Cargo.toml --target wasm32-unknown-unknown --release
cargo build --manifest-path wit-examples/fraction-without-wit/Cargo.toml --target wasm32-unknown-unknown --release
```

ネイティブホストやユニットテストを含むクレートは、通常の `cargo build` および `cargo test` で確認できます。

```sh
cargo build --manifest-path grep-wasm/grep-cli-dynamic-linking/Cargo.toml
cargo test --manifest-path canonical-abi/Cargo.toml
cargo test --manifest-path wit-examples/fraction-without-wit/Cargo.toml
cargo test --manifest-path wit-resources/counter/counter/Cargo.toml
```
