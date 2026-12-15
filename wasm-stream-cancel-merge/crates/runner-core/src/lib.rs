//! キャンセル・タイムアウト・teardown 制御を共有するランナー用コアモジュールです。

use futures::future::{Either, FusedFuture, FutureExt};
use std::future::Future;
use std::pin::{pin, Pin};
use std::time::Instant;

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum CorePhase {
    Setup,
    Warmup,
    Execution,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum CoreFaultMode {
    None,
    FailSetup,
    FatalMidStream,
    FailTeardown,
}

#[derive(Clone, Debug)]
pub struct CoreConfig {
    pub warmup_iters: u32,
    pub iters_per_sample: u32,
    pub max_samples: Option<u32>,
    pub sample_interval_ms: u64,
    pub timeout_ms: Option<u64>,
    pub fault: CoreFaultMode,
}

#[derive(Clone, Debug)]
pub struct CoreMeasurement {
    pub benchmark: String,
    pub iteration: u64,
    pub phase: CorePhase,
    pub iters: u32,
    pub elapsed_ns: u64,
}

#[derive(Clone, Debug)]
pub enum CoreBenchError {
    InvalidConfig(String),
    SetupFailed(String),
    FatalRun(String),
    TeardownFailed(String),
}

#[derive(Clone, Debug)]
pub enum CoreCompletionStatus {
    Ok,
    Cancelled,
    TimedOut,
    Failed(CoreBenchError),
}

/// 各ランナーコンポーネントが実装するワークロード・時計・ストリーム出力の抽象です。
pub trait RunnerEnv {
    fn label(&self) -> &'static str;
    fn workload_name(&self) -> String;
    fn setup(&self, fault: CoreFaultMode) -> Result<(), String>;
    fn run(&self, phase: CorePhase, iteration: u64) -> Result<(), String>;
    fn teardown(&self) -> Result<(), String>;
    fn wait_for_ns(&self, ns: u64) -> Pin<Box<dyn Future<Output = ()>>>;
    fn write_sample(&mut self, sample: CoreMeasurement) -> Pin<Box<dyn Future<Output = bool> + '_>>;
}

#[derive(Copy, Clone, Debug)]
enum StopSignal {
    Cancelled,
    TimedOut,
}

async fn race_stop<F>(
    op: F,
    cancel_fut: &mut Pin<&mut impl FusedFuture<Output = ()>>,
    timeout_fut: &mut Pin<&mut impl FusedFuture<Output = ()>>,
) -> Result<F::Output, StopSignal>
where
    F: Future + Unpin,
{
    let stop_fut = futures::future::select(cancel_fut.as_mut(), timeout_fut.as_mut());
    let mut op_fut = pin!(op);
    match futures::future::select(stop_fut, op_fut.as_mut()).await {
        Either::Left((Either::Left(((), _)), _)) => Err(StopSignal::Cancelled),
        Either::Left((Either::Right(((), _)), _)) => Err(StopSignal::TimedOut),
        Either::Right((val, _)) => Ok(val),
    }
}

async fn write_sample_checked<E: RunnerEnv>(
    env: &mut E,
    sample: CoreMeasurement,
    cancel_fut: &mut Pin<&mut impl FusedFuture<Output = ()>>,
    timeout_fut: &mut Pin<&mut impl FusedFuture<Output = ()>>,
    context: &str,
    completed_samples: u64,
) -> Result<(), CoreCompletionStatus> {
    let write_res = race_stop(pin!(env.write_sample(sample)), cancel_fut, timeout_fut).await;
    match write_res {
        Ok(true) => Ok(()),
        Ok(false) => {
            eprintln!("[{}] stream closed by reader {context}", env.label());
            Err(finish_teardown(env, CoreCompletionStatus::Ok))
        }
        Err(sig) => Err(finish_with_stop(env, sig, completed_samples)),
    }
}

fn measure_run_batch<E: RunnerEnv>(
    env: &E,
    benchmark: &str,
    phase: CorePhase,
    iteration: u64,
    iters: u32,
) -> Result<CoreMeasurement, String> {
    let start = Instant::now();
    for _ in 0..iters {
        env.run(phase, iteration)?;
    }
    let elapsed_ns = start.elapsed().as_nanos() as u64;

    Ok(CoreMeasurement {
        benchmark: benchmark.to_string(),
        iteration,
        phase,
        iters,
        elapsed_ns,
    })
}

fn finish_teardown<E: RunnerEnv>(env: &E, status: CoreCompletionStatus) -> CoreCompletionStatus {
    match env.teardown() {
        Ok(()) => {
            eprintln!("[{}] workload teardown ok", env.label());
            status
        }
        Err(msg) => {
            eprintln!("[{}] workload teardown failed: {msg}", env.label());
            CoreCompletionStatus::Failed(CoreBenchError::TeardownFailed(msg))
        }
    }
}

fn finish_with_stop<E: RunnerEnv>(
    env: &E,
    signal: StopSignal,
    execution_samples: u64,
) -> CoreCompletionStatus {
    let (reason_label, status) = match signal {
        StopSignal::Cancelled => ("cancelled by host", CoreCompletionStatus::Cancelled),
        StopSignal::TimedOut => ("timed out on monotonic-clock", CoreCompletionStatus::TimedOut),
    };
    eprintln!(
        "[{}] {reason_label} after {execution_samples} execution samples",
        env.label()
    );
    finish_teardown(env, status)
}

/// キャンセルシグナルとゲスト側タイムアウトを監視しながら計測ループを実行します。
pub async fn run_benchmark<E: RunnerEnv>(
    mut env: E,
    config: CoreConfig,
    cancel: impl Future<Output = bool>,
) -> CoreCompletionStatus {
    if config.iters_per_sample == 0 {
        return CoreCompletionStatus::Failed(CoreBenchError::InvalidConfig(
            "iters_per_sample must be greater than 0".to_string(),
        ));
    }

    let benchmark = env.workload_name();
    let setup_start = Instant::now();
    if let Err(msg) = env.setup(config.fault) {
        return CoreCompletionStatus::Failed(CoreBenchError::SetupFailed(msg));
    }
    let setup_sample = CoreMeasurement {
        benchmark: benchmark.clone(),
        iteration: 0,
        phase: CorePhase::Setup,
        iters: 1,
        elapsed_ns: setup_start.elapsed().as_nanos() as u64,
    };

    let cancel_signal = async move {
        if !cancel.await {
            futures::future::pending::<()>().await;
        }
    };
    let mut cancel_fut = pin!(cancel_signal.fuse());
    let timeout_raw = match config.timeout_ms {
        Some(ms) => Either::Left(env.wait_for_ns(ms.saturating_mul(1_000_000))),
        None => Either::Right(futures::future::pending::<()>()),
    };
    let mut timeout_fut = pin!(timeout_raw.fuse());

    if let Err(status) = write_sample_checked(
        &mut env,
        setup_sample,
        &mut cancel_fut,
        &mut timeout_fut,
        "after setup",
        0,
    )
    .await
    {
        return status;
    }

    if config.warmup_iters > 0 {
        let warmup = match measure_run_batch(
            &env,
            &benchmark,
            CorePhase::Warmup,
            0,
            config.warmup_iters,
        ) {
            Ok(sample) => sample,
            Err(msg) => {
                let _ = env.teardown();
                return CoreCompletionStatus::Failed(CoreBenchError::FatalRun(msg));
            }
        };

        if let Err(status) = write_sample_checked(
            &mut env,
            warmup,
            &mut cancel_fut,
            &mut timeout_fut,
            "after warmup",
            0,
        )
        .await
        {
            return status;
        }
    }

    let mut iteration = 0u64;
    loop {
        if let Some(limit) = config.max_samples {
            if iteration >= u64::from(limit) {
                eprintln!(
                    "[{}] reached max_samples ({limit}), running teardown",
                    env.label()
                );
                return finish_teardown(&env, CoreCompletionStatus::Ok);
            }
        }

        let sample = match measure_run_batch(
            &env,
            &benchmark,
            CorePhase::Execution,
            iteration,
            config.iters_per_sample,
        ) {
            Ok(sample) => sample,
            Err(msg) => {
                eprintln!("[{}] fatal error at iter {iteration}: {msg}", env.label());
                let _ = env.teardown();
                return CoreCompletionStatus::Failed(CoreBenchError::FatalRun(msg));
            }
        };

        let context = format!("after {iteration} execution samples");
        if let Err(status) = write_sample_checked(
            &mut env,
            sample,
            &mut cancel_fut,
            &mut timeout_fut,
            &context,
            iteration + 1,
        )
        .await
        {
            return status;
        }

        iteration += 1;
        if let Some(limit) = config.max_samples {
            if iteration >= u64::from(limit) {
                eprintln!(
                    "[{}] reached max_samples ({limit}), running teardown",
                    env.label()
                );
                return finish_teardown(&env, CoreCompletionStatus::Ok);
            }
        }

        if config.sample_interval_ms > 0 {
            let sleep_res = race_stop(
                pin!(env.wait_for_ns(config.sample_interval_ms.saturating_mul(1_000_000))),
                &mut cancel_fut,
                &mut timeout_fut,
            )
            .await;
            if let Err(sig) = sleep_res {
                return finish_with_stop(&env, sig, iteration);
            }
        }
    }
}

/// 生成された WIT バインディング型と runner-core を接続するアダプタを定義します。
#[macro_export]
macro_rules! define_runner_adapter {
    ($label:literal, $export_iface:ident) => {
        use std::future::{Future, IntoFuture};
        use std::pin::Pin;
        use exports::wasm_stream::bench_cancel_merge::$export_iface::Guest;
        use wasi::clocks::monotonic_clock;
        use wasm_stream::bench_cancel_merge::types::{
            BenchConfig, BenchError, CompletionStatus, FaultMode, Measurement, Phase, RunError,
        };
        use wasm_stream::bench_cancel_merge::workload;

        fn to_core_fault(fault: FaultMode) -> $crate::CoreFaultMode {
            match fault {
                FaultMode::None => $crate::CoreFaultMode::None,
                FaultMode::FailSetup => $crate::CoreFaultMode::FailSetup,
                FaultMode::FatalMidStream => $crate::CoreFaultMode::FatalMidStream,
                FaultMode::FailTeardown => $crate::CoreFaultMode::FailTeardown,
            }
        }

        fn to_wit_fault(fault: $crate::CoreFaultMode) -> FaultMode {
            match fault {
                $crate::CoreFaultMode::None => FaultMode::None,
                $crate::CoreFaultMode::FailSetup => FaultMode::FailSetup,
                $crate::CoreFaultMode::FatalMidStream => FaultMode::FatalMidStream,
                $crate::CoreFaultMode::FailTeardown => FaultMode::FailTeardown,
            }
        }

        fn to_wit_phase(phase: $crate::CorePhase) -> Phase {
            match phase {
                $crate::CorePhase::Setup => Phase::Setup,
                $crate::CorePhase::Warmup => Phase::Warmup,
                $crate::CorePhase::Execution => Phase::Execution,
            }
        }

        fn to_core_config(config: &BenchConfig) -> $crate::CoreConfig {
            $crate::CoreConfig {
                warmup_iters: config.warmup_iters,
                iters_per_sample: config.iters_per_sample,
                max_samples: config.max_samples,
                sample_interval_ms: config.sample_interval_ms,
                timeout_ms: config.timeout_ms,
                fault: to_core_fault(config.fault),
            }
        }

        fn to_wit_measurement(sample: $crate::CoreMeasurement) -> Measurement {
            Measurement {
                benchmark: sample.benchmark,
                iteration: sample.iteration,
                phase: to_wit_phase(sample.phase),
                iters: sample.iters,
                elapsed_ns: sample.elapsed_ns,
            }
        }

        fn to_wit_status(status: $crate::CoreCompletionStatus) -> CompletionStatus {
            match status {
                $crate::CoreCompletionStatus::Ok => CompletionStatus::Ok,
                $crate::CoreCompletionStatus::Cancelled => CompletionStatus::Cancelled,
                $crate::CoreCompletionStatus::TimedOut => CompletionStatus::TimedOut,
                $crate::CoreCompletionStatus::Failed(err) => {
                    let wit_err = match err {
                        $crate::CoreBenchError::InvalidConfig(m) => BenchError::InvalidConfig(m),
                        $crate::CoreBenchError::SetupFailed(m) => BenchError::SetupFailed(m),
                        $crate::CoreBenchError::FatalRun(m) => BenchError::FatalRun(m),
                        $crate::CoreBenchError::TeardownFailed(m) => BenchError::TeardownFailed(m),
                    };
                    CompletionStatus::Failed(wit_err)
                }
            }
        }

        struct WitRunnerEnv {
            tx: wit_bindgen::StreamWriter<Measurement>,
        }

        impl $crate::RunnerEnv for WitRunnerEnv {
            fn label(&self) -> &'static str {
                $label
            }

            fn workload_name(&self) -> String {
                workload::name()
            }

            fn setup(&self, fault: $crate::CoreFaultMode) -> Result<(), String> {
                workload::setup(to_wit_fault(fault))
            }

            fn run(&self, phase: $crate::CorePhase, iteration: u64) -> Result<(), String> {
                workload::run(to_wit_phase(phase), iteration).map_err(|err| match err {
                    RunError::Fatal(msg) => msg,
                })
            }

            fn teardown(&self) -> Result<(), String> {
                workload::teardown()
            }

            fn wait_for_ns(&self, ns: u64) -> Pin<Box<dyn Future<Output = ()>>> {
                Box::pin(monotonic_clock::wait_for(ns))
            }

            fn write_sample(
                &mut self,
                sample: $crate::CoreMeasurement,
            ) -> Pin<Box<dyn Future<Output = bool> + '_>> {
                Box::pin(async move { self.tx.write_one(to_wit_measurement(sample)).await.is_none() })
            }
        }

        struct Component;

        impl Guest for Component {
            async fn start(
                config: BenchConfig,
                cancel: wit_bindgen::FutureReader<bool>,
            ) -> (
                wit_bindgen::StreamReader<Measurement>,
                wit_bindgen::FutureReader<CompletionStatus>,
            ) {
                let (tx, rx) = wit_stream::new();
                let (done_tx, done_rx) = wit_future::new(|| CompletionStatus::Ok);
                let core_config = to_core_config(&config);

                wit_bindgen::spawn_local(async move {
                    let status = $crate::run_benchmark(
                        WitRunnerEnv { tx },
                        core_config,
                        cancel.into_future(),
                    )
                    .await;
                    let _ = done_tx.write(to_wit_status(status)).await;
                });

                (rx, done_rx)
            }
        }

        export!(Component);
    };
}
