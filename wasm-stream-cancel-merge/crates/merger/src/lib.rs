//! 単一実行の中継と 2 ストリーム合流を行うマージャーコンポーネントです。

use futures::future::{Either, FusedFuture, FutureExt};
use futures::stream::StreamExt;
use std::future::IntoFuture;
use std::pin::pin;

wit_bindgen::generate!({
    path: "../../wit",
    world: "bench-merger",
    generate_all,
});

use exports::wasm_stream::bench_cancel_merge::reporter::Guest;
use wasm_stream::bench_cancel_merge::types::{
    BenchConfig, CompletionStatus, Measurement, MergeCompletion, Metric, StreamSource, TaggedMetric,
};
use wasm_stream::bench_cancel_merge::{runner_a, runner_b};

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

enum MergeEvent {
    Sample(StreamSource, Measurement),
    Ended(StreamSource),
}

fn trigger_cancel(tx: &mut Option<wit_bindgen::FutureWriter<bool>>) {
    if let Some(writer) = tx.take() {
        wit_bindgen::spawn_local(async move {
            let _ = writer.write(true).await;
        });
    }
}

async fn finalize_ended_source(
    done_opt: &mut Option<wit_bindgen::FutureReader<CompletionStatus>>,
    status_slot: &mut Option<CompletionStatus>,
    sibling_cancel: &mut Option<wit_bindgen::FutureWriter<bool>>,
    source_name: &str,
) {
    if let Some(done) = done_opt.take() {
        let status = done.await;
        if matches!(status, CompletionStatus::Failed(_)) {
            eprintln!("[bench-merger:merged] {source_name} failed, cancelling sibling runner");
            trigger_cancel(sibling_cancel);
        }
        *status_slot = Some(status);
    }
}

fn compute_overall_status(
    source_a: &CompletionStatus,
    source_b: &CompletionStatus,
    cancel_triggered: bool,
) -> CompletionStatus {
    if let CompletionStatus::Failed(err) = source_a {
        return CompletionStatus::Failed(err.clone());
    }
    if let CompletionStatus::Failed(err) = source_b {
        return CompletionStatus::Failed(err.clone());
    }
    if cancel_triggered
        || matches!(source_a, CompletionStatus::Cancelled)
        || matches!(source_b, CompletionStatus::Cancelled)
    {
        return CompletionStatus::Cancelled;
    }
    if matches!(source_a, CompletionStatus::TimedOut)
        || matches!(source_b, CompletionStatus::TimedOut)
    {
        return CompletionStatus::TimedOut;
    }
    CompletionStatus::Ok
}

struct Component;

impl Guest for Component {
    /// 単一ワークロードの計測ストリームを metric へ変換し、完了ステータス future を中継します。
    async fn start_single(
        config: BenchConfig,
        cancel: wit_bindgen::FutureReader<bool>,
    ) -> (
        wit_bindgen::StreamReader<Metric>,
        wit_bindgen::FutureReader<CompletionStatus>,
    ) {
        let (mut upstream, upstream_done) = runner_a::start(config, cancel).await;
        let (mut tx, rx) = wit_stream::new();
        let (done_tx, done_rx) = wit_future::new(|| CompletionStatus::Ok);

        wit_bindgen::spawn_local(async move {
            while let Some(sample) = upstream.next().await {
                let metric = map_measurement(sample);
                if tx.write_one(metric).await.is_some() {
                    eprintln!("[bench-merger:single] downstream closed, dropping upstream");
                    break;
                }
            }

            // 下流の読み取りループを完了させた上で上流を破棄し、完了ステータスを中継します。
            drop(tx);
            drop(upstream);
            let status = upstream_done.await;
            let _ = done_tx.write(status).await;
        });

        (rx, done_rx)
    }

    /// 2 つのランナーから届く stream を 1 つへ合流し、終了・エラー・キャンセルを伝播します。
    async fn start_merged(
        config_a: BenchConfig,
        config_b: BenchConfig,
        cancel: wit_bindgen::FutureReader<bool>,
    ) -> (
        wit_bindgen::StreamReader<TaggedMetric>,
        wit_bindgen::FutureReader<MergeCompletion>,
    ) {
        let (cancel_a_tx, cancel_a_rx) = wit_future::new(|| false);
        let (cancel_b_tx, cancel_b_rx) = wit_future::new(|| false);
        let (mut out_tx, out_rx) = wit_stream::new();
        let (done_tx, done_rx) = wit_future::new(|| MergeCompletion {
            overall: CompletionStatus::Ok,
            source_a: CompletionStatus::Ok,
            source_b: CompletionStatus::Ok,
        });

        wit_bindgen::spawn_local(async move {
            let ((rx_a, done_a), (rx_b, done_b)) = futures::future::join(
                runner_a::start(config_a, cancel_a_rx),
                runner_b::start(config_b, cancel_b_rx),
            )
            .await;

            // WASI 0.3 の 1 対 1 所有権の下で各 StreamReader を所有し、
            // futures::stream::select で単一の合流ストリームへまとめます。
            let stream_a = rx_a
                .into_stream()
                .map(|m| MergeEvent::Sample(StreamSource::WorkloadA, m))
                .chain(futures::stream::once(async {
                    MergeEvent::Ended(StreamSource::WorkloadA)
                }));
            let stream_b = rx_b
                .into_stream()
                .map(|m| MergeEvent::Sample(StreamSource::WorkloadB, m))
                .chain(futures::stream::once(async {
                    MergeEvent::Ended(StreamSource::WorkloadB)
                }));

            let mut merged = Some(Box::pin(futures::stream::select(stream_a, stream_b)));
            let mut cancel_a_tx = Some(cancel_a_tx);
            let mut cancel_b_tx = Some(cancel_b_tx);
            let mut done_a_opt = Some(done_a);
            let mut done_b_opt = Some(done_b);
            let mut status_a: Option<CompletionStatus> = None;
            let mut status_b: Option<CompletionStatus> = None;
            let mut cancel_triggered = false;
            let cancel_signal = async move {
                if !cancel.into_future().await {
                    futures::future::pending::<()>().await;
                }
            };
            let mut cancel_fut = pin!(cancel_signal.fuse());

            while let Some(merged_stream) = merged.as_mut() {
                let next_event = if cancel_fut.is_terminated() {
                    merged_stream.next().await
                } else {
                    let mut next_fut = pin!(merged_stream.next());
                    match futures::future::select(cancel_fut.as_mut(), next_fut.as_mut()).await {
                        Either::Left(((), _)) => {
                            eprintln!(
                                "[bench-merger:merged] host cancel received, propagating to runners"
                            );
                            cancel_triggered = true;
                            trigger_cancel(&mut cancel_a_tx);
                            trigger_cancel(&mut cancel_b_tx);
                            continue;
                        }
                        Either::Right((event, _)) => event,
                    }
                };

                let Some(event) = next_event else {
                    break;
                };

                match event {
                    MergeEvent::Sample(source, sample) => {
                        let tagged = TaggedMetric {
                            source,
                            metric: map_measurement(sample),
                        };
                        if out_tx.write_one(tagged).await.is_some() {
                            eprintln!(
                                "[bench-merger:merged] downstream closed, dropping upstream streams"
                            );
                            break;
                        }
                    }
                    MergeEvent::Ended(StreamSource::WorkloadA) => {
                        finalize_ended_source(
                            &mut done_a_opt,
                            &mut status_a,
                            &mut cancel_b_tx,
                            "workload-a",
                        )
                        .await;
                    }
                    MergeEvent::Ended(StreamSource::WorkloadB) => {
                        finalize_ended_source(
                            &mut done_b_opt,
                            &mut status_b,
                            &mut cancel_a_tx,
                            "workload-b",
                        )
                        .await;
                    }
                }
            }

            // 下流ストリームと上流ストリームの両方を閉じてから各ランナーの完了 future を待ちます。
            drop(out_tx);
            drop(merged.take());

            if let Some(done_a) = done_a_opt.take() {
                status_a = Some(done_a.await);
            }
            if let Some(done_b) = done_b_opt.take() {
                status_b = Some(done_b.await);
            }

            let source_a = status_a.unwrap_or(CompletionStatus::Ok);
            let source_b = status_b.unwrap_or(CompletionStatus::Ok);
            let overall = compute_overall_status(&source_a, &source_b, cancel_triggered);

            let _ = done_tx
                .write(MergeCompletion {
                    overall,
                    source_a,
                    source_b,
                })
                .await;
        });

        (out_rx, done_rx)
    }
}

export!(Component);
