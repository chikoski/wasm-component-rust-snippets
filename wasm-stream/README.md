# WASI 0.3 stream ベンチマークサンプル

このプロジェクトは、WASI 0.3 で導入された Component Model の `stream` 型を基礎から学ぶためのサンプル実装です。ゲスト側を Rust、ホスト側を JavaScript で実装しています。

## 学習対象とする4つの要素

このサンプルでは、ストリーム処理の基本となる次の4つの要素を扱います。

- ゲスト側でのストリーム作成
- ホスト側でのストリーム受け取り
- ホストからゲスト側のストリームクローズ
- コンポーネント合成による `map` 処理

ゲストは計測ループをバックグラウンドタスクとして動かし、`stream` の読み取り端を即座に返します。ホストはそのストリームを非同期イテレータとして順次受け取ります。

ゲストの計測ループには終了回数の上限を設けていません。ホストが目標件数に達した時点で読み取りを打ち切り、ストリームを閉じることでゲストの処理を止めます。また、生データの計測と単位換算の集計を別コンポーネントへ分離し、合成によってパイプラインを構成します。

## 全体のコンポーネント構成とデータの流れ

全体は3つの Rust コンポーネントと1つの JS ホストで構成しています。

```text
bench-workload ──> bench-runner ──> bench-mapper ──> JS ホスト
   workload         stream<measurement>  stream<metric>   AsyncIterable
```

各コンポーネントの定義と実装は、ワークスペース内の以下のファイルに分かれています。

- [wit/world.wit](wit/world.wit)
- [crates/workload/src/lib.rs](crates/workload/src/lib.rs)
- [crates/runner/src/lib.rs](crates/runner/src/lib.rs)
- [crates/mapper/src/lib.rs](crates/mapper/src/lib.rs)
- [host/index.js](host/index.js)
- [Makefile](Makefile)

[wit/world.wit](wit/world.wit) は Sightglass の計測モデルを参考にインターフェースとワールドを定義します。[crates/workload/src/lib.rs](crates/workload/src/lib.rs) は計測対象の処理だけを実装します。[crates/runner/src/lib.rs](crates/runner/src/lib.rs) は対象処理を反復実行して生計測を流し、[crates/mapper/src/lib.rs](crates/mapper/src/lib.rs) がそれをメトリクスへ変換します。最後に [host/index.js](host/index.js) が `jco` で変換したモジュールを読み込んで実行します。

## ベンチマークに関するリソースの役割と意味

このサンプルでは、WIT の `resource` 型を明示的には定義していません。その代わりに、ベンチマーク対象の入力データ、計測フェーズ、時間計測用のタイマー、そしてストリームハンドルという各リソースを `workload` のライフサイクル関数と WASI 0.3 の `stream` の所有権モデルで管理しています。

### WIT 上の型とインターフェース

インターフェース設計では、データ型、対象処理、計測ランナー、集計レポーターの4つを分離しています。

- `types` インターフェース
- `workload` インターフェース
- `runner` インターフェース
- `reporter` インターフェース

`types` には `phase`、`bench-config`、`measurement`、`metric` を定義しています。`phase` は前処理の `setup`、ウォームアップの `warmup`、本計測の `execution` を区別し、ホストが初期化コストと定常状態の計測値を混同しないようにします。`bench-config` にはウォームアップ回数とサンプル単位の反復回数だけを持たせ、上限サンプル数を省くことで終了権をホスト側へ委ねています。

`measurement` は1回の処理ではなく `iters` 回まとめた合計時間 `elapsed-ns` を運びます。1回あたりの処理が数マイクロ秒以下の場合、個別計測ではタイマー分解能が不足しやすいためです。`metric` はそれをミリ秒や1秒あたりの処理回数へ換算したレコードであり、コンポーネント合成の境界で型が変わる意味を明確にします。

`workload` は Sightglass に倣って `name`、`setup`、`run`、`teardown` を分離しています。計測対象の本体と、メモリ確保や解放といった周辺リソース管理を切り離す設計です。`runner` と `reporter` はともに `async func` として `stream` を返し、生データの生成役と `map` 変換役の契約を表します。

### bench-workload が管理する入力バッファリソース

[crates/workload/src/lib.rs](crates/workload/src/lib.rs) は、共有バッファ `BUFFER` をベンチマーク対象のリソースとして保持します。`setup` で 4096 バイトの入力データを生成して確保し、`run` はそのデータを参照して 64 ビットの FNV-1a ハッシュを計算します。

`run` の最後では `std::hint::black_box` を呼び出しています。戻り値を返さない計算はコンパイラの最適化によって丸ごと削除されることがあります。`black_box` を挟むことで、計測したい計算ループが確実に実行されるようにします。

`teardown` はホスト側がストリームを閉じた後に呼ばれる解放フックです。確保していた `BUFFER` を空にし、後処理が実際に動いたことを示すログを標準エラーへ出力します。実務のベンチマークでは一時ファイルや確保メモリの破棄に相当します。

### bench-runner が管理するストリームと時間計測リソース

[crates/runner/src/lib.rs](crates/runner/src/lib.rs) では、`wit_stream::new` によってストリームの書き込み端 `tx` と読み取り端 `rx` のペアを生成します。`spawn_local` 上で非同期タスクを起動して `tx` を渡し、呼び出し元には `rx` を即座に返します。WASI 0.3 の `stream` は1対1の所有権を持つチャネルであり、`tx` と `rx` の生存期間によって通信状態が決まります。

時間計測には `std::time::Instant` を使用し、計測区間には `workload::run` の反復ループだけを含めています。WASI 0.3 の `stream` は書き手と読み手の準備が揃ってから受け渡すランデブー転送を行います。もし `tx.write_one` の待機時間まで計測すると、ホスト側の受信遅延がゲストの処理時間へ混入します。そのため、書き込み前にタイマーを確定させて計測対象を純粋な計算時間に絞っています。

`tx.write_one` は読み手側がストリームを閉じた場合に未送信要素を `Some` として返します。`bench-runner` はこの戻り値によってホストや下流のクローズを検知し、即座に計測ループを抜けて `workload::teardown` を呼び出します。

### bench-mapper が橋渡しする上流と下流のストリーム

[crates/mapper/src/lib.rs](crates/mapper/src/lib.rs) は `runner::start` から上流の読み取り端 `upstream` を受け取り、新しく作った下流ストリームへ変換後の `Metric` を流します。この構成により、計測ループの実装に一切手を加えずに集計ロジックや出力形式だけを差し替えられます。

下流への `tx.write_one` が `Some` を返した場合、ホスト側が読み取りを終了したと判断して変換ループを抜けます。ループを抜けた直後に `drop(upstream)` を実行すると、上流ストリームの読み取り端ハンドルが破棄されます。その破棄がランタイムを通じて `bench-runner` 側へ伝わり、上流の計測停止と `teardown` の実行へと連鎖します。

### JS ホスト側の読み取り制御と完了待機

[host/index.js](host/index.js) では、`jco` が生成した `AsyncIterable` インターフェースを通してストリームを読み取ります。`execution` フェーズのサンプルを5件受信した時点で `for await` ループから `break` します。JavaScript の `for await` はループ脱出時にイテレータの `return` を自動的に呼び出し、WASI 0.3 ストリームの読み取り端をクローズします。

ループを抜けた後は `await _util.whenIdle()` を呼び出して待機します。ホストがストリームを閉じてから、ゲスト側の `bench-mapper` と `bench-runner` が後処理を終えて `workload::teardown` を実行するまでには非同期の遷移が必要です。この待機を入れることで、後処理のログ出力とリソース解放が完了してからプロセスが終了します。

## ビルドと実行方法

ビルドから実行までの前提環境と手順を整理します。動作には `wasm32-wasip3` ターゲットを持つ Rust 1.100 以降、`wac`、`wasm-tools`、および JSPI を有効にできる Node.js が必要です。

最初に一度だけ `host` ディレクトリで JavaScript 側の依存パッケージを導入します。

```sh
cd host
npm install
```

以降はワークスペース直下で [Makefile](Makefile) を使って一括実行できます。

```sh
make
```

`make` を引数なしで実行すると、Rust 3クレートのビルド、コンポーネント検証、`wac` による合成、`jco` によるトランスパイル、Node.js での実行を順に進めます。ホスト側の実行だけをやり直す場合は `make run`、生成物を削除する場合は `make clean` を使用します。

## 現時点の制約と今後の拡張

このサンプルは正常系のストリーム転送とホストからの途中クローズに範囲を絞っています。そのため、処理途中のエラー通知やキャンセル処理は含まれていません。別記事でこれらを扱う際は、`start` 関数の戻り値を `stream` と完了結果用の `future` のタプルへ拡張します。

また、`wasm32-wasip3` ターゲットではゲストの標準エラー出力自体が `wasi:cli/stderr@0.3.0` の `stream<u8>` を介して非同期に書き出されます。そのため、ホスト側の `console.log` による標準出力とゲスト側の `eprintln` による標準エラー出力の表示順が一部前後する場合があります。
