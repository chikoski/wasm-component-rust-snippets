//! WASI 0.3 の future を用いてウォームアップ通知・開始ゲート待機・最終集計を行う
//! ベンチマークランナーコンポーネントです。

use std::time::Instant;

wit_bindgen::generate!({
    path: "../../wit",
    world: "runner-component",
});

use exports::wasm_future::bench::runner::Guest;
use wasm_future::bench::types::{BenchConfig, BenchError, GateDecision, RawSummary, WarmupInfo};
use wasm_future::bench::workload;
use wit_bindgen::{FutureReader, FutureWriter};

struct Component;

fn write_default_ready() -> Result<WarmupInfo, BenchError> {
    Err(BenchError::SetupFailed(
        "ready future dropped before write".to_string(),
    ))
}

fn write_default_summary() -> Result<RawSummary, BenchError> {
    Err(BenchError::SetupFailed(
        "summary omitted by default closure after setup failure".to_string(),
    ))
}

fn validate_config(config: &BenchConfig) -> Result<(), BenchError> {
    if config.warmup_iters == 0 {
        return Err(BenchError::InvalidConfig(
            "warmup_iters must be greater than 0".to_string(),
        ));
    }
    Ok(())
}

async fn finish_with_write(
    tx: FutureWriter<Result<RawSummary, BenchError>>,
    outcome: Result<RawSummary, BenchError>,
) {
    if tx.write(outcome).await.is_err() {
        eprintln!("[bench-runner] summary reader dropped before write, discarding result");
    }
}

impl Guest for Component {
    async fn start(
        config: BenchConfig,
        gate: FutureReader<GateDecision>,
    ) -> (
        FutureReader<Result<WarmupInfo, BenchError>>,
        FutureReader<Result<RawSummary, BenchError>>,
    ) {
        let (ready_tx, ready_rx) = wit_future::new(write_default_ready);
        let (summary_tx, summary_rx) = wit_future::new(write_default_summary);

        wit_bindgen::spawn_local(async move {
            if let Err(err) = validate_config(&config) {
                let _ = ready_tx.write(Err(err.clone())).await;
                finish_with_write(summary_tx, Err(err)).await;
                drop(gate);
                return;
            }

            let setup_start = Instant::now();
            let benchmark = match workload::setup(config.fault) {
                Ok(name) => name,
                Err(err) => {
                    eprintln!("[bench-runner] setup failed, skipping explicit summary write");
                    let _ = ready_tx.write(Err(err)).await;
                    // summary_tx へ書き込まずに drop し、wit_future::new のデフォルト値クロージャを発火させます。
                    drop(summary_tx);
                    drop(gate);
                    return;
                }
            };
            let setup_ns = setup_start.elapsed().as_nanos() as u64;

            let warmup_start = Instant::now();
            for _ in 0..config.warmup_iters {
                workload::run();
            }
            let warmup_elapsed_ns = warmup_start.elapsed().as_nanos() as u64;

            let info = WarmupInfo {
                benchmark: benchmark.clone(),
                setup_ns,
                warmup_iters: config.warmup_iters,
                warmup_elapsed_ns,
            };
            if ready_tx.write(Ok(info)).await.is_err() {
                eprintln!("[bench-runner] ready reader dropped, running teardown");
                let _ = workload::teardown(config.fault);
                drop(summary_tx);
                drop(gate);
                return;
            }

            let decision = gate.await;
            match decision {
                GateDecision::Abort => {
                    eprintln!("[bench-runner] received abort from gate, running teardown");
                    let outcome = match workload::teardown(config.fault) {
                        Ok(()) => Err(BenchError::Aborted(
                            "execution aborted by host gate decision".to_string(),
                        )),
                        Err(err) => Err(err),
                    };
                    finish_with_write(summary_tx, outcome).await;
                }
                GateDecision::Proceed(iters) => {
                    let exec_start = Instant::now();
                    for _ in 0..iters {
                        workload::run();
                    }
                    let elapsed_ns = exec_start.elapsed().as_nanos() as u64;

                    let outcome = match workload::teardown(config.fault) {
                        Ok(()) => {
                            eprintln!(
                                "[bench-runner] execution finished ({iters} iters), teardown ok"
                            );
                            Ok(RawSummary {
                                benchmark,
                                iters,
                                elapsed_ns,
                            })
                        }
                        Err(err) => {
                            eprintln!("[bench-runner] teardown failed after execution");
                            Err(err)
                        }
                    };
                    finish_with_write(summary_tx, outcome).await;
                }
            }
        });

        (ready_rx, summary_rx)
    }
}

export!(Component);
