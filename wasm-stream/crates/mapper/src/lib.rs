//! runner からの生計測ストリームを metric ストリームへ map 変換する中間コンポーネントです。
//! コンポーネント合成により、計測ロジックと統計計算ロジックを疎結合に保ちます。

wit_bindgen::generate!({
    path: "../../wit",
    world: "bench-mapper",
});

use exports::wasm_stream::bench::reporter::Guest;
use wasm_stream::bench::runner;
use wasm_stream::bench::types::{BenchConfig, Measurement, Metric};

// 生の計測レコード 1 件を、単位換算済みのメトリクス 1 件へ変換します。
fn map_measurement(sample: Measurement) -> Metric {
    let elapsed_ms = sample.elapsed_ns as f64 / 1_000_000.0;
    let iters = sample.iters.max(1) as f64;
    let ns_per_iter = sample.elapsed_ns as f64 / iters;
    // 経過時間が 0 ナノ秒だった場合のゼロ除算を回避します。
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
    async fn start(config: BenchConfig) -> wit_bindgen::StreamReader<Metric> {
        // 上流コンポーネントの runner::start を呼び出して計測ストリームの読み取り端を受け取ります。
        let mut upstream = runner::start(config).await;
        // 下流のホストへ渡す新しいストリームペアを作成します。
        let (mut tx, rx) = wit_stream::new();

        wit_bindgen::spawn_local(async move {
            // 上流から 1 件ずつ受信し、Metric へ変換して下流へ書き出します。
            while let Some(sample) = upstream.next().await {
                let metric = map_measurement(sample);
                // ホスト側がストリームを閉じると Some が返るため、中継ループを終了します。
                if tx.write_one(metric).await.is_some() {
                    eprintln!("[bench-mapper] downstream closed, dropping upstream stream");
                    break;
                }
            }
            // 上流の読み取り端を明示的に破棄し、bench-runner へクローズを伝播させます。
            drop(upstream);
        });

        rx
    }
}

export!(Component);
