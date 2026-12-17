// 同じ dist/bench-pipeline.wasm を再コンパイルなしで jco + Node.js 上でも実行し、
// Component Model のランタイム可搬性を確認するためのホストスクリプトです。
import { reporter, _util } from "./generated/bench-pipeline.js";

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

async function runScenario(label, config, targetExecSamples, readDelayMs) {
  const startNs = process.hrtime.bigint();
  const [stream, statsPromise] = await reporter.start(config);

  let totalItems = 0;
  let execItems = 0;
  let nsPerIterSum = 0;

  for await (const metric of stream) {
    totalItems += 1;
    if (metric.phase === "execution") {
      execItems += 1;
      nsPerIterSum += metric.nsPerIter;
      if (readDelayMs > 0) {
        await sleep(readDelayMs);
      }
      if (execItems >= targetExecSamples) {
        break;
      }
    }
  }

  const stats = await statsPromise;
  await _util.whenIdle();
  const wallMs = Number(process.hrtime.bigint() - startNs) / 1_000_000;
  const avgWorkloadNs = execItems > 0 ? nsPerIterSum / execItems : 0;
  const runnerWaitMs = Number(stats.runnerWriteWaitNs) / 1_000_000;

  console.log(`--- ${label} ---`);
  console.log(
    `timing: wall_ms=${wallMs.toFixed(3)} runner_write_wait_ms=${runnerWaitMs.toFixed(3)} workload_avg_ns_per_iter=${avgWorkloadNs.toFixed(1)}`
  );
  console.log(
    `boundary: runner_writes=${stats.runnerWriteCalls} (partial=${stats.runnerPartialWrites}) mapper_reads=${stats.mapperReadCalls} mapper_writes=${stats.mapperWriteCalls} (partial=${stats.mapperPartialWrites}) host_items=${totalItems} undelivered=${stats.runnerUndeliveredOnClose}`
  );
}

async function main() {
  console.log("=== Node.js + jco (same bench-pipeline.wasm) ===");
  await runScenario(
    "jco write-one (2000 samples, 1 iter/sample)",
    {
      warmupIters: 50,
      itersPerSample: 1,
      writeMode: "write-one",
      runnerBatchSize: 1,
      mapperReadCap: 1,
      mapperBatchSize: 1,
    },
    2000,
    0
  );
  await runScenario(
    "jco write-all (batch=64, 2000 samples, 1 iter/sample)",
    {
      warmupIters: 50,
      itersPerSample: 1,
      writeMode: "write-all",
      runnerBatchSize: 64,
      mapperReadCap: 64,
      mapperBatchSize: 64,
    },
    2000,
    0
  );
  await runScenario(
    "jco slow consumer (batch=4, delay=20ms, target=8)",
    {
      warmupIters: 50,
      itersPerSample: 200,
      writeMode: "write-all",
      runnerBatchSize: 4,
      mapperReadCap: 4,
      mapperBatchSize: 4,
    },
    8,
    20
  );
}

await main();
