//! runner からの生計測ストリームを指定された読み取り容量で受信し、
//! メトリクスへ変換した上でバッチ設定に応じて下流へ書き出す中間コンポーネントです。

use std::time::Instant;

wit_bindgen::generate!({
    path: "../../wit",
    world: "bench-mapper",
});

use exports::wasm_stream::bench_backpressure::reporter::Guest;
use wasm_stream::bench_backpressure::runner;
use wasm_stream::bench_backpressure::types::{
    BenchConfig, Measurement, Metric, PipelineStats, WriteMode,
};
use wit_bindgen::{StreamResult, StreamWriter};

#[derive(Default)]
struct WriteStats {
    write_calls: u64,
    partial_writes: u64,
    wait_ns: u64,
}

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

async fn send_batch(
    tx: &mut StreamWriter<Metric>,
    items: Vec<Metric>,
    mode: WriteMode,
    stats: &mut WriteStats,
) -> bool {
    if items.is_empty() {
        return false;
    }

    match mode {
        WriteMode::WriteOne => {
            for item in items {
                let wait_start = Instant::now();
                let unsent = tx.write_one(item).await;
                stats.wait_ns += wait_start.elapsed().as_nanos() as u64;
                stats.write_calls += 1;
                if unsent.is_some() {
                    return true;
                }
            }
            false
        }
        WriteMode::WriteAll => {
            let mut before_remaining = items.len();
            let wait_start = Instant::now();
            let (mut status, mut buf) = tx.write(items).await;
            stats.wait_ns += wait_start.elapsed().as_nanos() as u64;
            stats.write_calls += 1;

            loop {
                match status {
                    StreamResult::Complete(sent) => {
                        let rem = buf.remaining();
                        if rem == 0 {
                            return false;
                        }
                        if sent < before_remaining {
                            stats.partial_writes += 1;
                        }
                        before_remaining = rem;
                        let wait_start = Instant::now();
                        (status, buf) = tx.write_buf(buf).await;
                        stats.wait_ns += wait_start.elapsed().as_nanos() as u64;
                        stats.write_calls += 1;
                    }
                    StreamResult::Cancelled => {
                        before_remaining = buf.remaining();
                        let wait_start = Instant::now();
                        (status, buf) = tx.write_buf(buf).await;
                        stats.wait_ns += wait_start.elapsed().as_nanos() as u64;
                        stats.write_calls += 1;
                    }
                    StreamResult::Dropped => {
                        return true;
                    }
                }
            }
        }
    }
}

fn empty_stats() -> PipelineStats {
    PipelineStats {
        runner_samples_produced: 0,
        runner_samples_delivered: 0,
        runner_undelivered_on_close: 0,
        runner_write_calls: 0,
        runner_partial_writes: 0,
        runner_write_wait_ns: 0,
        mapper_read_calls: 0,
        mapper_items_read: 0,
        mapper_write_calls: 0,
        mapper_partial_writes: 0,
        mapper_write_wait_ns: 0,
    }
}

struct Component;

impl Guest for Component {
    async fn start(
        config: BenchConfig,
    ) -> (
        wit_bindgen::StreamReader<Metric>,
        wit_bindgen::FutureReader<PipelineStats>,
    ) {
        let (mut upstream, upstream_stats) = runner::start(config).await;
        let (mut tx, rx) = wit_stream::new();
        let (stats_tx, stats_rx) = wit_future::new(empty_stats);

        wit_bindgen::spawn_local(async move {
            let read_cap = config.mapper_read_cap.max(1) as usize;
            let write_batch = match config.write_mode {
                WriteMode::WriteOne => 1usize,
                WriteMode::WriteAll => config.mapper_batch_size.max(1) as usize,
            };

            let mut read_buf = Vec::with_capacity(read_cap);
            let mut out_batch = Vec::with_capacity(write_batch);
            let mut read_calls = 0u64;
            let mut items_read = 0u64;
            let mut write_stats = WriteStats::default();
            let mut downstream_closed = false;

            loop {
                read_buf.clear();
                let (status, returned_buf) = upstream.read(read_buf).await;
                read_buf = returned_buf;
                read_calls += 1;

                if !read_buf.is_empty() {
                    items_read += read_buf.len() as u64;
                    for sample in read_buf.drain(..) {
                        out_batch.push(map_measurement(sample));
                        if out_batch.len() >= write_batch {
                            let to_send =
                                std::mem::replace(&mut out_batch, Vec::with_capacity(write_batch));
                            if send_batch(&mut tx, to_send, config.write_mode, &mut write_stats)
                                .await
                            {
                                downstream_closed = true;
                                break;
                            }
                        }
                    }
                }

                if downstream_closed || matches!(status, StreamResult::Dropped) {
                    break;
                }
            }

            if !downstream_closed && !out_batch.is_empty() {
                let _ = send_batch(&mut tx, out_batch, config.write_mode, &mut write_stats).await;
            }

            // 下流ストリームを閉じて読み手側のループを終了させた上で、上流を破棄して runner を停止させます。
            drop(tx);
            drop(upstream);

            let mut stats = upstream_stats.await;
            stats.mapper_read_calls = read_calls;
            stats.mapper_items_read = items_read;
            stats.mapper_write_calls = write_stats.write_calls;
            stats.mapper_partial_writes = write_stats.partial_writes;
            stats.mapper_write_wait_ns = write_stats.wait_ns;

            let _ = stats_tx.write(stats).await;
        });

        (rx, stats_rx)
    }
}

export!(Component);
