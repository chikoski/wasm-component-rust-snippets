//! Wasmtime 51 の WASI 0.3 / Component Model Async ホスト実装です。
//! 読み手側のバッファ容量 (StreamConsumer の読み取り容量) と人工的な読み取り遅延を変えながら、
//! 境界横断回数、部分転送、バックプレッシャ待機時間、および workload 計測への非干渉を観測します。

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use clap::{Parser, ValueEnum};
use tokio::sync::oneshot;
use wasmtime::component::{
    Component, FutureConsumer, Lift, Linker, ResourceTable, Source, StreamConsumer, StreamResult,
    bindgen,
};
use wasmtime::{AsContextMut, Config, Engine, Store, StoreContextMut};
use wasmtime_wasi::{WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};

bindgen!({
    path: "../wit",
    world: "bench-pipeline",
});

use wasm_stream::bench_backpressure::types::{
    BenchConfig, Metric, Phase, PipelineStats, WriteMode,
};

struct HostState {
    ctx: WasiCtx,
    table: ResourceTable,
}

impl WasiView for HostState {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.ctx,
            table: &mut self.table,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliWriteMode {
    One,
    All,
}

impl From<CliWriteMode> for WriteMode {
    fn from(value: CliWriteMode) -> Self {
        match value {
            CliWriteMode::One => WriteMode::WriteOne,
            CliWriteMode::All => WriteMode::WriteAll,
        }
    }
}

#[derive(Debug, Parser)]
#[command(about = "Wasmtime 51 host for WASI 0.3 stream batching and backpressure experiments")]
struct Args {
    /// Path to the composed bench-pipeline.wasm component
    #[arg(long, default_value = "../dist/bench-pipeline.wasm")]
    component: PathBuf,

    /// Run a single custom configuration instead of the full scenario suite
    #[arg(long)]
    single: bool,

    #[arg(long, value_enum, default_value = "all")]
    write_mode: CliWriteMode,

    #[arg(long, default_value_t = 16)]
    runner_batch: u32,

    #[arg(long, default_value_t = 16)]
    mapper_read_cap: u32,

    #[arg(long, default_value_t = 16)]
    mapper_batch: u32,

    #[arg(long, default_value_t = 16)]
    host_read_cap: usize,

    #[arg(long, default_value_t = 0)]
    host_delay_ms: u64,

    #[arg(long, default_value_t = 64)]
    target_samples: u64,

    #[arg(long, default_value_t = 50)]
    warmup_iters: u32,

    #[arg(long, default_value_t = 100)]
    iters_per_sample: u32,
}

#[derive(Debug)]
struct HostStreamStats {
    read_calls: u64,
    total_items: u64,
    execution_items: u64,
    min_read_items: usize,
    max_read_items: usize,
    avg_workload_ns_per_iter: f64,
    avg_workload_ops_per_sec: f64,
    sample_preview: Vec<Metric>,
}

struct MetricStreamConsumer {
    capacity: usize,
    delay: Duration,
    target_execution_samples: u64,
    read_calls: u64,
    total_items: u64,
    execution_items: u64,
    min_read_items: Option<usize>,
    max_read_items: usize,
    ns_per_iter_sum: f64,
    ops_per_sec_sum: f64,
    sample_preview: Vec<Metric>,
    sleep: Option<Pin<Box<tokio::time::Sleep>>>,
    stats_tx: Option<oneshot::Sender<HostStreamStats>>,
}

impl MetricStreamConsumer {
    fn new(
        capacity: usize,
        delay: Duration,
        target_execution_samples: u64,
        stats_tx: oneshot::Sender<HostStreamStats>,
    ) -> Self {
        Self {
            capacity: capacity.max(1),
            delay,
            target_execution_samples: target_execution_samples.max(1),
            read_calls: 0,
            total_items: 0,
            execution_items: 0,
            min_read_items: None,
            max_read_items: 0,
            ns_per_iter_sum: 0.0,
            ops_per_sec_sum: 0.0,
            sample_preview: Vec::new(),
            sleep: None,
            stats_tx: Some(stats_tx),
        }
    }

    fn emit_stats(&mut self) {
        if let Some(tx) = self.stats_tx.take() {
            let avg_ns = if self.execution_items == 0 {
                0.0
            } else {
                self.ns_per_iter_sum / self.execution_items as f64
            };
            let avg_ops = if self.execution_items == 0 {
                0.0
            } else {
                self.ops_per_sec_sum / self.execution_items as f64
            };
            let _ = tx.send(HostStreamStats {
                read_calls: self.read_calls,
                total_items: self.total_items,
                execution_items: self.execution_items,
                min_read_items: self.min_read_items.unwrap_or(0),
                max_read_items: self.max_read_items,
                avg_workload_ns_per_iter: avg_ns,
                avg_workload_ops_per_sec: avg_ops,
                sample_preview: std::mem::take(&mut self.sample_preview),
            });
        }
    }
}

impl Drop for MetricStreamConsumer {
    fn drop(&mut self) {
        self.emit_stats();
    }
}

impl<D> StreamConsumer<D> for MetricStreamConsumer {
    type Item = Metric;

    fn poll_consume(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        mut store: StoreContextMut<D>,
        mut source: Source<'_, Self::Item>,
        finish: bool,
    ) -> Poll<wasmtime::Result<StreamResult>> {
        let remaining = source.remaining(&mut store)?;
        if self.execution_items >= self.target_execution_samples {
            self.emit_stats();
            return Poll::Ready(Ok(StreamResult::Dropped));
        }

        // 0 バイト書き込みは書き手による待機チェックのため、消費せずに Completed を返します。
        if remaining == 0 {
            return Poll::Ready(Ok(StreamResult::Completed));
        }

        // 遅延が設定されている場合は読み取り前に待機し、ランデブー転送によるバックプレッシャを発生させます。
        if !self.delay.is_zero() {
            let delay = self.delay;
            let sleep = self
                .sleep
                .get_or_insert_with(|| Box::pin(tokio::time::sleep(delay)));
            match sleep.as_mut().poll(cx) {
                Poll::Pending => {
                    if finish {
                        self.sleep = None;
                        return Poll::Ready(Ok(StreamResult::Cancelled));
                    }
                    return Poll::Pending;
                }
                Poll::Ready(()) => {
                    self.sleep = None;
                }
            }
        }

        let mut buf = Vec::with_capacity(self.capacity);
        source.read(store.as_context_mut(), &mut buf)?;
        let count = buf.len();
        self.read_calls += 1;
        self.total_items += count as u64;
        self.min_read_items = Some(match self.min_read_items {
            Some(prev) => prev.min(count),
            None => count,
        });
        self.max_read_items = self.max_read_items.max(count);

        for metric in buf {
            if self.sample_preview.len() < 4 {
                self.sample_preview.push(metric.clone());
            }
            if matches!(metric.phase, Phase::Execution) {
                self.execution_items += 1;
                self.ns_per_iter_sum += metric.ns_per_iter;
                self.ops_per_sec_sum += metric.ops_per_sec;
            }
        }

        if self.execution_items >= self.target_execution_samples {
            self.emit_stats();
            Poll::Ready(Ok(StreamResult::Dropped))
        } else {
            Poll::Ready(Ok(StreamResult::Completed))
        }
    }
}

struct OneshotFutureConsumer<T>(Option<oneshot::Sender<T>>);

impl<D, T: Lift + Send + Sync + 'static> FutureConsumer<D> for OneshotFutureConsumer<T> {
    type Item = T;

    fn poll_consume(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        mut store: StoreContextMut<D>,
        mut source: Source<'_, Self::Item>,
        finish: bool,
    ) -> Poll<wasmtime::Result<()>> {
        if finish && source.remaining(&mut store)? == 0 {
            return Poll::Ready(Ok(()));
        }
        let mut slot = None;
        source.read(store, &mut slot)?;
        if let Some(value) = slot
            && let Some(tx) = self.0.take()
        {
            let _ = tx.send(value);
        }
        Poll::Ready(Ok(()))
    }
}

struct RunScenario {
    label: String,
    config: BenchConfig,
    host_read_cap: usize,
    host_delay_ms: u64,
    target_samples: u64,
}

struct RunOutcome {
    label: String,
    wall_ms: f64,
    host: HostStreamStats,
    guest: PipelineStats,
}

async fn execute_scenario(
    engine: &Engine,
    component: &Component,
    linker: &Linker<HostState>,
    scenario: &RunScenario,
) -> anyhow::Result<RunOutcome> {
    let state = HostState {
        ctx: WasiCtxBuilder::new().inherit_stdio().build(),
        table: ResourceTable::new(),
    };
    let mut store = Store::new(engine, state);
    let instance = BenchPipeline::instantiate_async(&mut store, component, linker).await?;

    let (host_tx, host_rx) = oneshot::channel();
    let (guest_tx, guest_rx) = oneshot::channel();

    let consumer = MetricStreamConsumer::new(
        scenario.host_read_cap,
        Duration::from_millis(scenario.host_delay_ms),
        scenario.target_samples,
        host_tx,
    );
    let future_consumer = OneshotFutureConsumer(Some(guest_tx));
    let config = scenario.config;

    let wall_start = Instant::now();
    let (host_res, guest_res) = store
        .run_concurrent(async |accessor| -> anyhow::Result<_> {
            let (stream_reader, stats_future) = instance
                .wasm_stream_bench_backpressure_reporter()
                .call_start(accessor, config)
                .await?;

            accessor.with(|mut access| -> anyhow::Result<()> {
                stream_reader.pipe(access.as_context_mut(), consumer)?;
                stats_future.pipe(access.as_context_mut(), future_consumer)?;
                Ok(())
            })?;

            // run_concurrent の中で oneshot を待機し、Wasmtime のイベントループを駆動し続けます。
            Ok(tokio::join!(host_rx, guest_rx))
        })
        .await??;
    let wall_ms = wall_start.elapsed().as_secs_f64() * 1000.0;

    Ok(RunOutcome {
        label: scenario.label.clone(),
        wall_ms,
        host: host_res.context("missing host stream stats")?,
        guest: guest_res.context("missing guest pipeline stats")?,
    })
}

fn print_outcome(scenario: &RunScenario, out: &RunOutcome, show_preview: bool) {
    let runner_wait_ms = out.guest.runner_write_wait_ns as f64 / 1_000_000.0;
    let mapper_wait_ms = out.guest.mapper_write_wait_ns as f64 / 1_000_000.0;
    let total_boundary_ops = out.guest.runner_write_calls
        + out.guest.mapper_read_calls
        + out.guest.mapper_write_calls
        + out.host.read_calls;

    println!("--- {} ---", out.label);
    println!(
        "config: mode={:?} runner_batch={} mapper_read_cap={} mapper_batch={} host_read_cap={} host_delay_ms={} target_exec={}",
        scenario.config.write_mode,
        scenario.config.runner_batch_size,
        scenario.config.mapper_read_cap,
        scenario.config.mapper_batch_size,
        scenario.host_read_cap,
        scenario.host_delay_ms,
        scenario.target_samples,
    );
    println!(
        "timing: wall_ms={:.3} runner_write_wait_ms={:.3} mapper_write_wait_ms={:.3} workload_avg_ns_per_iter={:.1} workload_avg_ops_per_sec={:.0}",
        out.wall_ms,
        runner_wait_ms,
        mapper_wait_ms,
        out.host.avg_workload_ns_per_iter,
        out.host.avg_workload_ops_per_sec,
    );
    println!(
        "boundary: total_ops={} runner_writes={} (partial={}) mapper_reads={} (items={}) mapper_writes={} (partial={}) host_reads={} (items/read={}..{})",
        total_boundary_ops,
        out.guest.runner_write_calls,
        out.guest.runner_partial_writes,
        out.guest.mapper_read_calls,
        out.guest.mapper_items_read,
        out.guest.mapper_write_calls,
        out.guest.mapper_partial_writes,
        out.host.read_calls,
        out.host.min_read_items,
        out.host.max_read_items,
    );
    println!(
        "lifecycle: produced={} delivered={} host_received={} (exec={}) undelivered_on_close={}",
        out.guest.runner_samples_produced,
        out.guest.runner_samples_delivered,
        out.host.total_items,
        out.host.execution_items,
        out.guest.runner_undelivered_on_close,
    );
    if show_preview {
        for m in &out.host.sample_preview {
            println!(
                "  [sample] benchmark={} phase={:?} iter={} elapsed_ms={:.3} ns_per_iter={:.1}",
                m.benchmark, m.phase, m.iteration, m.elapsed_ms, m.ns_per_iter
            );
        }
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();

    let mut config = Config::new();
    config.wasm_component_model(true);
    config.wasm_component_model_async(true);
    let engine = Engine::new(&config)?;

    let mut linker = Linker::new(&engine);
    wasmtime_wasi::p3::add_to_linker(&mut linker)?;

    let component = Component::from_file(&engine, &args.component).map_err(|e| {
        anyhow::anyhow!(
            "failed to load component from {}: {e}",
            args.component.display()
        )
    })?;

    if args.single {
        let scenario = RunScenario {
            label: "custom".to_string(),
            config: BenchConfig {
                warmup_iters: args.warmup_iters,
                iters_per_sample: args.iters_per_sample,
                write_mode: args.write_mode.into(),
                runner_batch_size: args.runner_batch,
                mapper_read_cap: args.mapper_read_cap,
                mapper_batch_size: args.mapper_batch,
            },
            host_read_cap: args.host_read_cap,
            host_delay_ms: args.host_delay_ms,
            target_samples: args.target_samples,
        };
        let out = execute_scenario(&engine, &component, &linker, &scenario).await?;
        print_outcome(&scenario, &out, true);
        return Ok(());
    }

    let scenarios = [
        RunScenario {
            label: "1a. write-one baseline (batch=1, cap=1, delay=0ms)".to_string(),
            config: BenchConfig {
                warmup_iters: 50,
                iters_per_sample: 1,
                write_mode: WriteMode::WriteOne,
                runner_batch_size: 1,
                mapper_read_cap: 1,
                mapper_batch_size: 1,
            },
            host_read_cap: 1,
            host_delay_ms: 0,
            target_samples: 5000,
        },
        RunScenario {
            label: "1b. write-all medium batch (batch=8, cap=8, delay=0ms)".to_string(),
            config: BenchConfig {
                warmup_iters: 50,
                iters_per_sample: 1,
                write_mode: WriteMode::WriteAll,
                runner_batch_size: 8,
                mapper_read_cap: 8,
                mapper_batch_size: 8,
            },
            host_read_cap: 8,
            host_delay_ms: 0,
            target_samples: 5000,
        },
        RunScenario {
            label: "1c. write-all large batch (batch=64, cap=64, delay=0ms)".to_string(),
            config: BenchConfig {
                warmup_iters: 50,
                iters_per_sample: 1,
                write_mode: WriteMode::WriteAll,
                runner_batch_size: 64,
                mapper_read_cap: 64,
                mapper_batch_size: 64,
            },
            host_read_cap: 64,
            host_delay_ms: 0,
            target_samples: 5000,
        },
        RunScenario {
            label: "2a. partial transfers per-chunk (runner_batch=16 > mapper_cap=4, mapper_batch=4 > host_cap=1)".to_string(),
            config: BenchConfig {
                warmup_iters: 50,
                iters_per_sample: 50,
                write_mode: WriteMode::WriteAll,
                runner_batch_size: 16,
                mapper_read_cap: 4,
                mapper_batch_size: 4,
            },
            host_read_cap: 1,
            host_delay_ms: 0,
            target_samples: 64,
        },
        RunScenario {
            label: "2b. partial transfers coalesced (runner_batch=16 > mapper_cap=4, mapper_batch=16 > host_cap=6)".to_string(),
            config: BenchConfig {
                warmup_iters: 50,
                iters_per_sample: 50,
                write_mode: WriteMode::WriteAll,
                runner_batch_size: 16,
                mapper_read_cap: 4,
                mapper_batch_size: 16,
            },
            host_read_cap: 6,
            host_delay_ms: 0,
            target_samples: 64,
        },
        RunScenario {
            label: "3a. fast consumer baseline (batch=4, host_cap=2, delay=0ms)".to_string(),
            config: BenchConfig {
                warmup_iters: 50,
                iters_per_sample: 200,
                write_mode: WriteMode::WriteAll,
                runner_batch_size: 4,
                mapper_read_cap: 4,
                mapper_batch_size: 4,
            },
            host_read_cap: 2,
            host_delay_ms: 0,
            target_samples: 16,
        },
        RunScenario {
            label: "3b. slow consumer backpressure (batch=4, host_cap=2, delay=20ms)".to_string(),
            config: BenchConfig {
                warmup_iters: 50,
                iters_per_sample: 200,
                write_mode: WriteMode::WriteAll,
                runner_batch_size: 4,
                mapper_read_cap: 4,
                mapper_batch_size: 4,
            },
            host_read_cap: 2,
            host_delay_ms: 20,
            target_samples: 16,
        },
        RunScenario {
            label: "4. early close mid-batch (runner_batch=16, host_cap=4, target=5)".to_string(),
            config: BenchConfig {
                warmup_iters: 50,
                iters_per_sample: 100,
                write_mode: WriteMode::WriteAll,
                runner_batch_size: 16,
                mapper_read_cap: 16,
                mapper_batch_size: 16,
            },
            host_read_cap: 4,
            host_delay_ms: 0,
            target_samples: 5,
        },
    ];

    println!("=== Wasmtime 51 WASI 0.3 Stream Backpressure & Batch Benchmark ===");
    for (idx, scenario) in scenarios.iter().enumerate() {
        let out = execute_scenario(&engine, &component, &linker, scenario).await?;
        print_outcome(scenario, &out, idx == 0);
    }

    Ok(())
}
