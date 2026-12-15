# wasm-future

WASI 0.3 の `future` を単独の制御プリミティブとして学ぶためのサンプルです。

`bench-workload`、`bench-runner`、`bench-reporter` の 3 つの Rust コンポーネントを `wac plug` で合成し、`jco` でトランスパイルして Node.js ホストから実行します。

## 検証シナリオ

- **Scenario 1**: `setup` と `warmup` の完了を `ready` の `future` で受け取り、ホストが `gate` の `future` へ `proceed` を書き込んで本計測の `summary` を受け取ります。
- **Scenario 2**: ウォームアップ時間に応じてホストが `gate` へ `abort` を送り、ゲストが本計測を省略して `teardown` を実行します。
- **Scenario 3**: `setup` 失敗時に `bench-runner` が `summary_tx` を書き込まずに破棄し、`wit_future::new` のデフォルト値クロージャが値を補う挙動を確認します。
- **Scenario 4**: `reporter.startWarmupOnly` で `bench-reporter` が上流の `summary` 読み取り端を破棄し、`bench-runner` が `FutureWriteError` として検知する挙動を確認します。
- **Scenario 5**: 本計測後の `teardown` 失敗が `summary` の `future` 経由でホストへ届くことを確認します。

## 実行方法

```bash
cd host && npm install
cd ..
make all
```
