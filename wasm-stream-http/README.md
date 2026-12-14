# WASI 0.3 `stream<u8>` と `wasi:http/handler@0.3.0` のストリーミングサンプル

このプロジェクトは、WASI 0.3 の `stream<u8>` を `wasi:http/handler@0.3.0` と組み合わせて扱うサンプル実装です。`wasi:http/service@0.3.0` ワールドを実装した Rust ゲストと、Node.js 上の決定的なドライバーで構成しています。

## 学習対象とする要素

このサンプルでは、HTTP ボディのバイトストリーム処理で重要になる次の要素を扱います。

- チャンク境界を保存しない `stream<u8>` の振る舞い
- 連続バッファへの一括コピーによる転送
- チャンクをまたぐ UTF-8 マルチバイト文字と行の逐次フレーミング
- `Request::consume_body` と `Response::new` におけるトレーラーとエラーの伝播

`stream<u8>` は要素ごとの判別タグを持たないため、Component Model の Canonical ABI で連続メモリ領域への一括読み書きを行えます。一方で送信側の書き込み単位は受信側へ保存されません。受信側は任意のサイズで分割または結合されたチャンクを前提に、UTF-8 境界と行境界を自前で復元する必要があります。

## ファイル構成

ワークスペース内の主要なファイルは次の通りです。

- [wit/wasi_http@0.3.0.wit](wit/wasi_http@0.3.0.wit)
- [src/lib.rs](src/lib.rs)
- [host/index.js](host/index.js)
- [host/package.json](host/package.json)
- [Makefile](Makefile)

[wit/wasi_http@0.3.0.wit](wit/wasi_http@0.3.0.wit) は `wasi-http/hello-world-http/wit` と同じ `wasi:http@0.3.0` の標準定義です。[src/lib.rs](src/lib.rs) は `Request::consume_body` から取得した `stream<u8>` を 4096 バイトの `Vec<u8>` で繰り返し読み取り、UTF-8 の未完了バイト列と行バッファを保持しながら逐次変換結果を `Response::new` へ書き出します。[host/index.js](host/index.js) は HTTP サーバーを起動せず、`@bytecodealliance/preview3-shim` の `Request` と `Response` を直接組み立てて `handler.handle` を呼び出します。

## 検証するシナリオ

[host/index.js](host/index.js) は次の 6 通りのリクエストを順に実行して終了します。

- 分割された UTF-8 と結合された行を含むチャンク列の変換
- 10 KiB の単一書き込みに対する 4 KiB 単位での分割読み取り
- ストリーム途中の不正な UTF-8 バイト列によるエラー伝播
- リクエスト側トレーラー `future` からのエラー伝播
- リクエスト側トレーラー `x-expected-lines` の検証失敗
- ボディ読み取り前のリクエスト拒否

正常系ではレスポンスボディを最後まで読み切った後にレスポンス側トレーラーの `future` を待ち合わせ、処理行数やゲスト側で観測したチャンク数を確認します。異常系ではゲスト側がレスポンスボディの書き込み端を閉じた後にトレーラー `future` へ `Err` を書き込み、ランデブー転送のデッドロックを防ぎながらホスト側へ失敗を伝えます。

## ビルドと実行方法

動作には `wasm32-wasip3` ターゲットを持つ Rust、`wasm-tools`、および JSPI を有効にできる Node.js が必要です。最初に一度だけ `host` ディレクトリで依存パッケージをインストールします。

```sh
cd host
npm install
```

以降はワークスペース直下で [Makefile](Makefile) を使ってビルドから実行までをまとめて確認できます。

```sh
make
```

個別のターゲットとして `make build`、`make transpile`、`make run`、`make clean` を定義しています。`make run` は `--experimental-wasm-jspi` 付きで `host/index.js` を実行します。
