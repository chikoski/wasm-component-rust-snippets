//! 3 通りの WASI 0.3 ストリームエラーハンドリングを実装するランナーコンポーネントです。
//! 1. start-checked: ストリーム返却前の設定検証と初期化失敗を result で返す
//! 2. start-per-item: 要素単位の成否を stream<result<...>> で運び、一時失敗では継続する
//! 3. start-with-completion: stream と future<result<_, bench-error>> を分離し、起動後や後処理の失敗を伝える

use std::time::Instant;

wit_bindgen::generate!({
    path: "../../wit",
    world: "bench-runner",
});

use exports::wasm_stream::bench_errors::runner::Guest;
use wasm_stream::bench_errors::types::{
    BenchConfig, BenchError, Measurement, Phase, RunError, SampleError,
};
use wasm_stream::bench_errors::workload;

struct Component;

fn validate_config(config: &BenchConfig) -> Result<(), BenchError> {
    if config.iters_per_sample == 0 {
        return Err(BenchError::InvalidConfig(
            "iters_per_sample must be greater than 0".to_string(),
        ));
    }
    Ok(())
}

fn measure_setup(config: &BenchConfig) -> Result<Measurement, BenchError> {
    let benchmark = workload::name();
    let start = Instant::now();
    workload::setup(config.fault).map_err(BenchError::SetupFailed)?;
    let elapsed_ns = start.elapsed().as_nanos() as u64;

    Ok(Measurement {
        benchmark,
        iteration: 0,
        phase: Phase::Setup,
        iters: 1,
        elapsed_ns,
    })
}

fn measure_run_batch(
    benchmark: &str,
    phase: Phase,
    iteration: u64,
    iters: u32,
) -> Result<Measurement, RunError> {
    let start = Instant::now();
    for _ in 0..iters {
        workload::run(phase, iteration)?;
    }
    let elapsed_ns = start.elapsed().as_nanos() as u64;

    Ok(Measurement {
        benchmark: benchmark.to_string(),
        iteration,
        phase,
        iters,
        elapsed_ns,
    })
}

impl Guest for Component {
    /// シナリオ 1: ストリーム返却前に設定検証と setup を実行し、失敗時は Err(BenchError) を返します。
    async fn start_checked(
        config: BenchConfig,
    ) -> Result<wit_bindgen::StreamReader<Measurement>, BenchError> {
        validate_config(&config)?;
        let setup_sample = measure_setup(&config)?;

        let (mut tx, rx) = wit_stream::new();
        wit_bindgen::spawn_local(async move {
            let benchmark = setup_sample.benchmark.clone();

            if tx.write_one(setup_sample).await.is_some() {
                let _ = workload::teardown();
                return;
            }

            if config.warmup_iters > 0 {
                match measure_run_batch(&benchmark, Phase::Warmup, 0, config.warmup_iters) {
                    Ok(sample) => {
                        if tx.write_one(sample).await.is_some() {
                            let _ = workload::teardown();
                            return;
                        }
                    }
                    Err(err) => {
                        eprintln!("[bench-runner:checked] warmup failed after stream started: {err:?}");
                        let _ = workload::teardown();
                        return;
                    }
                }
            }

            let mut iteration = 0u64;
            loop {
                match measure_run_batch(&benchmark, Phase::Execution, iteration, config.iters_per_sample) {
                    Ok(sample) => {
                        if tx.write_one(sample).await.is_some() {
                            let _ = workload::teardown();
                            break;
                        }
                        iteration += 1;
                    }
                    Err(err) => {
                        // ストリーム返却後の失敗は result<stream<T>, E> の戻り値へ戻せないため、
                        // ここでは標準エラーへ記録してストリームを閉じることしかできません。
                        eprintln!("[bench-runner:checked] run failed after stream started: {err:?}");
                        let _ = workload::teardown();
                        break;
                    }
                }
            }
        });

        Ok(rx)
    }

    /// シナリオ 2: 個別サンプルの成否を stream<result<measurement, sample-error>> として送出します。
    async fn start_per_item(
        config: BenchConfig,
    ) -> wit_bindgen::StreamReader<Result<Measurement, SampleError>> {
        let (mut tx, rx) = wit_stream::new();

        wit_bindgen::spawn_local(async move {
            if let Err(BenchError::InvalidConfig(msg)) = validate_config(&config) {
                let _ = tx
                    .write_one(Err(SampleError {
                        iteration: 0,
                        phase: Phase::Setup,
                        message: msg,
                    }))
                    .await;
                return;
            }

            let setup_sample = match measure_setup(&config) {
                Ok(sample) => sample,
                Err(BenchError::SetupFailed(msg)) => {
                    let _ = tx
                        .write_one(Err(SampleError {
                            iteration: 0,
                            phase: Phase::Setup,
                            message: msg,
                        }))
                        .await;
                    return;
                }
                Err(_) => unreachable!(),
            };

            let benchmark = setup_sample.benchmark.clone();
            if tx.write_one(Ok(setup_sample)).await.is_some() {
                let _ = workload::teardown();
                return;
            }

            if config.warmup_iters > 0 {
                let item = match measure_run_batch(&benchmark, Phase::Warmup, 0, config.warmup_iters) {
                    Ok(sample) => Ok(sample),
                    Err(RunError::Transient(msg)) => Err(SampleError {
                        iteration: 0,
                        phase: Phase::Warmup,
                        message: msg,
                    }),
                    Err(RunError::Fatal(msg)) => {
                        let _ = tx
                            .write_one(Err(SampleError {
                                iteration: 0,
                                phase: Phase::Warmup,
                                message: msg,
                            }))
                            .await;
                        let _ = workload::teardown();
                        return;
                    }
                };
                if tx.write_one(item).await.is_some() {
                    let _ = workload::teardown();
                    return;
                }
            }

            let mut iteration = 0u64;
            loop {
                match measure_run_batch(&benchmark, Phase::Execution, iteration, config.iters_per_sample) {
                    Ok(sample) => {
                        if tx.write_one(Ok(sample)).await.is_some() {
                            let _ = workload::teardown();
                            eprintln!("[bench-runner:per-item] stream closed by reader, teardown ok");
                            break;
                        }
                    }
                    Err(RunError::Transient(msg)) => {
                        eprintln!(
                            "[bench-runner:per-item] transient error at iter {iteration}, continuing"
                        );
                        if tx
                            .write_one(Err(SampleError {
                                iteration,
                                phase: Phase::Execution,
                                message: msg,
                            }))
                            .await
                            .is_some()
                        {
                            let _ = workload::teardown();
                            break;
                        }
                    }
                    Err(RunError::Fatal(msg)) => {
                        let _ = tx
                            .write_one(Err(SampleError {
                                iteration,
                                phase: Phase::Execution,
                                message: msg,
                            }))
                            .await;
                        let _ = workload::teardown();
                        break;
                    }
                }
                iteration += 1;
            }
        });

        rx
    }

    /// シナリオ 3: データ用 stream と完了結果用 future<result<_, bench-error>> を分離して返します。
    async fn start_with_completion(
        config: BenchConfig,
    ) -> (
        wit_bindgen::StreamReader<Measurement>,
        wit_bindgen::FutureReader<Result<(), BenchError>>,
    ) {
        let (mut tx, rx) = wit_stream::new();
        let (done_tx, done_rx) = wit_future::new(|| Ok(()));

        wit_bindgen::spawn_local(async move {
            let outcome: Result<(), BenchError> = async {
                validate_config(&config)?;
                let setup_sample = measure_setup(&config)?;
                let benchmark = setup_sample.benchmark.clone();

                if tx.write_one(setup_sample).await.is_some() {
                    return workload::teardown().map_err(BenchError::TeardownFailed);
                }

                if config.warmup_iters > 0 {
                    let warmup = match measure_run_batch(&benchmark, Phase::Warmup, 0, config.warmup_iters) {
                        Ok(sample) => sample,
                        Err(RunError::Transient(msg)) | Err(RunError::Fatal(msg)) => {
                            let _ = workload::teardown();
                            return Err(BenchError::FatalRun(msg));
                        }
                    };
                    if tx.write_one(warmup).await.is_some() {
                        return workload::teardown().map_err(BenchError::TeardownFailed);
                    }
                }

                let mut iteration = 0u64;
                loop {
                    let sample = match measure_run_batch(
                        &benchmark,
                        Phase::Execution,
                        iteration,
                        config.iters_per_sample,
                    ) {
                        Ok(sample) => sample,
                        Err(RunError::Transient(msg)) | Err(RunError::Fatal(msg)) => {
                            eprintln!(
                                "[bench-runner:completion] fatal error at iter {iteration}, closing stream"
                            );
                            let _ = workload::teardown();
                            return Err(BenchError::FatalRun(msg));
                        }
                    };

                    if tx.write_one(sample).await.is_some() {
                        eprintln!(
                            "[bench-runner:completion] stream closed by reader after {iteration} execution samples"
                        );
                        let res = workload::teardown().map_err(BenchError::TeardownFailed);
                        match &res {
                            Ok(()) => eprintln!("[bench-runner:completion] workload teardown ok"),
                            Err(BenchError::TeardownFailed(msg)) => {
                                eprintln!("[bench-runner:completion] workload teardown failed: {msg}");
                            }
                            Err(_) => {}
                        }
                        return res;
                    }
                    iteration += 1;
                }
            }
            .await;

            // stream と future はどちらもランデブー転送のため、done_tx へ書き込む前に
            // 必ず tx を破棄して下流の読み取りループを完了させます。
            drop(tx);
            let _ = done_tx.write(outcome).await;
        });

        (rx, done_rx)
    }
}

export!(Component);
