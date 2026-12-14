//! 3 通りのエラーハンドリングパターンを下流のホストへ中継・変換するマッパーコンポーネントです。

wit_bindgen::generate!({
    path: "../../wit",
    world: "bench-mapper",
});

use exports::wasm_stream::bench_errors::reporter::Guest;
use wasm_stream::bench_errors::runner;
use wasm_stream::bench_errors::types::{
    BenchConfig, BenchError, Measurement, Metric, SampleError,
};

fn map_measurement(sample: Measurement) -> Metric {
    let elapsed_ms = sample.elapsed_ns as f64 / 1_000_000.0;
    let iters = sample.iters.max(1) as f64;
    let ns_per_iter = sample.elapsed_ns as f64 / iters;
    let ops_per_sec = if sample.elapsed_ns == 0 {
        0.0
    } else {
        iters * 1_000_000_000.0 / sample.elapsed_ns as f64
    };

    Metric {
        benchmark: sample.benchmark,
        iteration: sample.iteration,
        phase: sample.phase,
        elapsed_ms,
        ns_per_iter,
        ops_per_sec,
    }
}

struct Component;

impl Guest for Component {
    /// シナリオ 1: runner::start_checked の起動前エラーをそのまま返し、成功時のみ変換ストリームを構築します。
    async fn start_checked(
        config: BenchConfig,
    ) -> Result<wit_bindgen::StreamReader<Metric>, BenchError> {
        let mut upstream = runner::start_checked(config).await?;
        let (mut tx, rx) = wit_stream::new();

        wit_bindgen::spawn_local(async move {
            while let Some(sample) = upstream.next().await {
                let metric = map_measurement(sample);
                if tx.write_one(metric).await.is_some() {
                    break;
                }
            }
            drop(upstream);
        });

        Ok(rx)
    }

    /// シナリオ 2: Ok だけを Metric へ変換し、Err(SampleError) はそのまま下流へ中継します。
    async fn start_per_item(
        config: BenchConfig,
    ) -> wit_bindgen::StreamReader<Result<Metric, SampleError>> {
        let mut upstream = runner::start_per_item(config).await;
        let (mut tx, rx) = wit_stream::new();

        wit_bindgen::spawn_local(async move {
            while let Some(item) = upstream.next().await {
                let mapped = item.map(map_measurement);
                if tx.write_one(mapped).await.is_some() {
                    eprintln!("[bench-mapper:per-item] downstream closed, dropping upstream stream");
                    break;
                }
            }
            drop(upstream);
        });

        rx
    }

    /// シナリオ 3: ストリームを中継し、終了後に上流の完了 future を受け取って下流へ渡します。
    async fn start_with_completion(
        config: BenchConfig,
    ) -> (
        wit_bindgen::StreamReader<Metric>,
        wit_bindgen::FutureReader<Result<(), BenchError>>,
    ) {
        let (mut upstream, upstream_done) = runner::start_with_completion(config).await;
        let (mut tx, rx) = wit_stream::new();
        let (done_tx, done_rx) = wit_future::new(|| Ok(()));

        wit_bindgen::spawn_local(async move {
            while let Some(sample) = upstream.next().await {
                let metric = map_measurement(sample);
                if tx.write_one(metric).await.is_some() {
                    eprintln!("[bench-mapper:completion] downstream closed, dropping upstream stream");
                    break;
                }
            }

            // 下流ストリームを閉じてホストの for await を抜けさせた上で、
            // 上流ストリームの破棄によって runner の終了と teardown を促し、結果を中継します。
            drop(tx);
            drop(upstream);
            let outcome = upstream_done.await;
            let _ = done_tx.write(outcome).await;
        });

        (rx, done_rx)
    }
}

export!(Component);
