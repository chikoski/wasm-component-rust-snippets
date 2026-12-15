//! workload を繰り返し呼び出し、生計測サンプルをバッチ設定に応じて stream で配信するランナーです。
//! 計測区間には workload::run のみを含め、ストリーム書き込み待ちのバックプレッシャを混ぜません。

use std::time::Instant;

wit_bindgen::generate!({
    path: "../../wit",
    world: "bench-runner",
});

use exports::wasm_stream::bench_backpressure::runner::Guest;
use wasm_stream::bench_backpressure::types::{
    BenchConfig, Measurement, Phase, PipelineStats, WriteMode,
};
use wasm_stream::bench_backpressure::workload;
use wit_bindgen::{StreamResult, StreamWriter};

#[derive(Default)]
struct WriteStats {
    write_calls: u64,
    partial_writes: u64,
    delivered: u64,
    wait_ns: u64,
}

/// 指定されたモードでバッチを書き込み、境界横断回数・部分転送・待機時間を計測します。
/// 読み手が途中でクローズした場合は未送信の要素を Some(...) で返します。
async fn send_batch(
    tx: &mut StreamWriter<Measurement>,
    items: Vec<Measurement>,
    mode: WriteMode,
    stats: &mut WriteStats,
) -> Option<Vec<Measurement>> {
    if items.is_empty() {
        return None;
    }

    match mode {
        WriteMode::WriteOne => {
            let mut iter = items.into_iter();
            while let Some(item) = iter.next() {
                let wait_start = Instant::now();
                let unsent = tx.write_one(item).await;
                stats.wait_ns += wait_start.elapsed().as_nanos() as u64;
                stats.write_calls += 1;

                if let Some(first_unsent) = unsent {
                    let mut remaining = vec![first_unsent];
                    remaining.extend(iter);
                    return Some(remaining);
                }
                stats.delivered += 1;
            }
            None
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
                        stats.delivered += sent as u64;
                        let rem = buf.remaining();
                        if rem == 0 {
                            return None;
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
                        return Some(buf.into_vec());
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
        wit_bindgen::StreamReader<Measurement>,
        wit_bindgen::FutureReader<PipelineStats>,
    ) {
        let (mut tx, rx) = wit_stream::new();
        let (stats_tx, stats_rx) = wit_future::new(empty_stats);

        wit_bindgen::spawn_local(async move {
            let benchmark = workload::name();
            let batch_limit = match config.write_mode {
                WriteMode::WriteOne => 1usize,
                WriteMode::WriteAll => config.runner_batch_size.max(1) as usize,
            };
            let iters = config.iters_per_sample.max(1);

            let mut write_stats = WriteStats::default();
            let mut samples_produced = 0u64;
            let mut undelivered_on_close = 0u64;
            let mut batch = Vec::with_capacity(batch_limit);
            let mut closed = false;

            // 前処理フェーズの実行と計測
            let setup_start = Instant::now();
            workload::setup();
            let setup_ns = setup_start.elapsed().as_nanos() as u64;
            samples_produced += 1;
            batch.push(Measurement {
                benchmark: benchmark.clone(),
                iteration: 0,
                phase: Phase::Setup,
                iters: 1,
                elapsed_ns: setup_ns,
            });
            if batch.len() >= batch_limit {
                if let Some(unsent) = send_batch(
                    &mut tx,
                    std::mem::replace(&mut batch, Vec::with_capacity(batch_limit)),
                    config.write_mode,
                    &mut write_stats,
                )
                .await
                {
                    undelivered_on_close = unsent.len() as u64;
                    closed = true;
                }
            }

            // ウォームアップフェーズの実行と計測
            if !closed && config.warmup_iters > 0 {
                let warmup_start = Instant::now();
                for _ in 0..config.warmup_iters {
                    workload::run();
                }
                let warmup_ns = warmup_start.elapsed().as_nanos() as u64;
                samples_produced += 1;
                batch.push(Measurement {
                    benchmark: benchmark.clone(),
                    iteration: 0,
                    phase: Phase::Warmup,
                    iters: config.warmup_iters,
                    elapsed_ns: warmup_ns,
                });
                if batch.len() >= batch_limit {
                    if let Some(unsent) = send_batch(
                        &mut tx,
                        std::mem::replace(&mut batch, Vec::with_capacity(batch_limit)),
                        config.write_mode,
                        &mut write_stats,
                    )
                    .await
                    {
                        undelivered_on_close = unsent.len() as u64;
                        closed = true;
                    }
                }
            }

            // 本計測ループ
            let mut iteration = 0u64;
            while !closed {
                let start = Instant::now();
                for _ in 0..iters {
                    workload::run();
                }
                let elapsed_ns = start.elapsed().as_nanos() as u64;

                samples_produced += 1;
                batch.push(Measurement {
                    benchmark: benchmark.clone(),
                    iteration,
                    phase: Phase::Execution,
                    iters,
                    elapsed_ns,
                });
                iteration += 1;

                if batch.len() >= batch_limit {
                    if let Some(unsent) = send_batch(
                        &mut tx,
                        std::mem::replace(&mut batch, Vec::with_capacity(batch_limit)),
                        config.write_mode,
                        &mut write_stats,
                    )
                    .await
                    {
                        undelivered_on_close = unsent.len() as u64;
                        closed = true;
                    }
                }
            }

            workload::teardown();

            // ランデブー転送によるデッドロックを防ぐため、stats_tx 書き込み前に tx を破棄します。
            drop(tx);
            let _ = stats_tx
                .write(PipelineStats {
                    runner_samples_produced: samples_produced,
                    runner_samples_delivered: write_stats.delivered,
                    runner_undelivered_on_close: undelivered_on_close,
                    runner_write_calls: write_stats.write_calls,
                    runner_partial_writes: write_stats.partial_writes,
                    runner_write_wait_ns: write_stats.wait_ns,
                    mapper_read_calls: 0,
                    mapper_items_read: 0,
                    mapper_write_calls: 0,
                    mapper_partial_writes: 0,
                    mapper_write_wait_ns: 0,
                })
                .await;
        });

        (rx, stats_rx)
    }
}

export!(Component);
