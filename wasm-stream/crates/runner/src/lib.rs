//! workload を繰り返し呼び出し、生計測サンプルを stream で配信するランナーコンポーネントです。
//! setup、warmup、execution の各フェーズを順に実行し、読み手側のクローズで終了します。

use std::time::Instant;

wit_bindgen::generate!({
    path: "../../wit",
    world: "bench-runner",
});

use exports::wasm_stream::bench::runner::Guest;
use wasm_stream::bench::types::{BenchConfig, Measurement, Phase};
use wasm_stream::bench::workload;

struct Component;

impl Guest for Component {
    async fn start(config: BenchConfig) -> wit_bindgen::StreamReader<Measurement> {
        // WASI 0.3 のストリームを作成し、書き込み端 tx と読み取り端 rx を取得します。
        let (mut tx, rx) = wit_stream::new();

        // バックグラウンドの非同期タスクで計測を回しつつ、呼び出し元へは rx を即座に返します。
        wit_bindgen::spawn_local(async move {
            let benchmark = workload::name();

            // 前処理フェーズの所要時間を計測します。
            // ランデブー転送による送信待ち時間を混ぜないため、write_one の前でタイマーを確定します。
            let setup_start = Instant::now();
            workload::setup();
            let setup_ns = setup_start.elapsed().as_nanos() as u64;

            // write_one は読み手側がストリームを閉じている場合に未送信の要素を Some で返します。
            if tx
                .write_one(Measurement {
                    benchmark: benchmark.clone(),
                    iteration: 0,
                    phase: Phase::Setup,
                    iters: 1,
                    elapsed_ns: setup_ns,
                })
                .await
                .is_some()
            {
                eprintln!("[bench-runner] stream closed during setup");
                workload::teardown();
                return;
            }

            // ウォームアップフェーズとして、本計測前に指定回数だけ処理を温めます。
            if config.warmup_iters > 0 {
                let warmup_start = Instant::now();
                for _ in 0..config.warmup_iters {
                    workload::run();
                }
                let warmup_ns = warmup_start.elapsed().as_nanos() as u64;

                if tx
                    .write_one(Measurement {
                        benchmark: benchmark.clone(),
                        iteration: 0,
                        phase: Phase::Warmup,
                        iters: config.warmup_iters,
                        elapsed_ns: warmup_ns,
                    })
                    .await
                    .is_some()
                {
                    eprintln!("[bench-runner] stream closed during warmup");
                    workload::teardown();
                    return;
                }
            }

            // 1 回の処理が短すぎてタイマー分解能が不足するのを避けるため、複数回を 1 サンプルにまとめます。
            let iters = config.iters_per_sample.max(1);
            let mut iteration = 0u64;
            loop {
                // 本計測区間の開始と終了だけを測定し、ストリーム書き込み待機は計測対象外にします。
                let start = Instant::now();
                for _ in 0..iters {
                    workload::run();
                }
                let elapsed_ns = start.elapsed().as_nanos() as u64;

                let sample = Measurement {
                    benchmark: benchmark.clone(),
                    iteration,
                    phase: Phase::Execution,
                    iters,
                    elapsed_ns,
                };

                // 下流がストリームを閉じると Some が返るため、ループを抜けてリソースを解放します。
                if tx.write_one(sample).await.is_some() {
                    eprintln!(
                        "[bench-runner] stream closed by reader after {iteration} execution samples"
                    );
                    workload::teardown();
                    break;
                }
                iteration += 1;
            }
        });

        rx
    }
}

export!(Component);
