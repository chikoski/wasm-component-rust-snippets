//! bench-runner が返す生計測の future を単位換算済みのレポート future へ変換し、
//! ウォームアップのみ取得時の読み手破棄も実演する中間コンポーネントです。

wit_bindgen::generate!({
    path: "../../wit",
    world: "reporter-component",
});

use exports::wasm_future::bench::reporter::Guest;
use wasm_future::bench::runner;
use wasm_future::bench::types::{
    BenchConfig, BenchError, GateDecision, MetricSummary, RawSummary, WarmupInfo, WarmupReport,
};
use wit_bindgen::FutureReader;

struct Component;

fn default_warmup_report() -> Result<WarmupReport, BenchError> {
    Err(BenchError::SetupFailed(
        "warmup report future dropped before write".to_string(),
    ))
}

fn default_metric_summary() -> Result<MetricSummary, BenchError> {
    Err(BenchError::SetupFailed(
        "metric summary future dropped before write".to_string(),
    ))
}

fn to_warmup_report(info: WarmupInfo) -> WarmupReport {
    WarmupReport {
        benchmark: info.benchmark,
        setup_ms: info.setup_ns as f64 / 1_000_000.0,
        warmup_iters: info.warmup_iters,
        warmup_elapsed_ms: info.warmup_elapsed_ns as f64 / 1_000_000.0,
    }
}

fn to_metric_summary(raw: RawSummary) -> MetricSummary {
    let elapsed_ms = raw.elapsed_ns as f64 / 1_000_000.0;
    let ns_per_iter = if raw.iters > 0 {
        raw.elapsed_ns as f64 / raw.iters as f64
    } else {
        0.0
    };
    let ops_per_sec = if raw.elapsed_ns > 0 {
        raw.iters as f64 / (raw.elapsed_ns as f64 / 1_000_000_000.0)
    } else {
        0.0
    };

    MetricSummary {
        benchmark: raw.benchmark,
        iters: raw.iters,
        elapsed_ms,
        ns_per_iter,
        ops_per_sec,
    }
}

impl Guest for Component {
    async fn start(
        config: BenchConfig,
        gate: FutureReader<GateDecision>,
    ) -> (
        FutureReader<Result<WarmupReport, BenchError>>,
        FutureReader<Result<MetricSummary, BenchError>>,
    ) {
        let (upstream_ready, upstream_summary) = runner::start(config, gate).await;
        let (ready_tx, ready_rx) = wit_future::new(default_warmup_report);
        let (summary_tx, summary_rx) = wit_future::new(default_metric_summary);

        wit_bindgen::spawn_local(async move {
            // 先に ready を中継してホストへ渡し、ホストが gate を解決してから summary を待てるようにします。
            let ready = upstream_ready.await.map(to_warmup_report);
            let _ = ready_tx.write(ready).await;

            let summary = upstream_summary.await.map(to_metric_summary);
            let _ = summary_tx.write(summary).await;
        });

        (ready_rx, summary_rx)
    }

    async fn start_warmup_only(
        config: BenchConfig,
        gate: FutureReader<GateDecision>,
    ) -> FutureReader<Result<WarmupReport, BenchError>> {
        let (upstream_ready, upstream_summary) = runner::start(config, gate).await;
        eprintln!("[bench-reporter] warmup-only mode: dropping upstream summary reader");
        drop(upstream_summary);

        let (ready_tx, ready_rx) = wit_future::new(default_warmup_report);
        wit_bindgen::spawn_local(async move {
            let ready = upstream_ready.await.map(to_warmup_report);
            let _ = ready_tx.write(ready).await;
        });

        ready_rx
    }
}

export!(Component);
