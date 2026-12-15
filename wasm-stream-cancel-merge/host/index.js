// WASI 0.3 の協調キャンセル・タイムアウト・2 ストリーム合流を検証するホストスクリプトです。
import { reporter, _util } from "./generated/bench-pipeline.js";

function formatStatus(status) {
  if (status.tag === "failed") {
    return `failed(${status.val.tag}: ${status.val.val})`;
  }
  return status.tag;
}

function logMetric(prefix, metric) {
  console.log(
    `${prefix} benchmark=${metric.benchmark} phase=${metric.phase} iter=${metric.iteration} ` +
      `elapsedMs=${metric.elapsedMs.toFixed(3)} nsPerIter=${metric.nsPerIter.toFixed(1)} ` +
      `opsPerSec=${Math.round(metric.opsPerSec)}`
  );
}

// シナリオ 1: 単一ストリームの通常完了・ホスト側キャンセル・ゲスト側タイムアウト
async function runSingleScenario(label, config, cancelAfterMs = null) {
  console.log(`\n=== ${label} ===`);
  const { promise: cancelPromise, resolve: cancelResolve } = Promise.withResolvers();
  let timer = null;
  if (cancelAfterMs !== null) {
    timer = setTimeout(() => {
      console.log(`[host:single] firing cancel future at ~${cancelAfterMs}ms`);
      cancelResolve(true);
    }, cancelAfterMs);
  }

  try {
    const [stream, done] = await reporter.startSingle(config, cancelPromise);
    let executionCount = 0;
    for await (const metric of stream) {
      logMetric("[host:single]", metric);
      if (metric.phase === "execution") {
        executionCount += 1;
      }
    }
    const status = await done;
    console.log(
      `[host:single] stream ended (executionSamples=${executionCount}), completion=${formatStatus(status)}`
    );
  } finally {
    if (timer !== null) {
      clearTimeout(timer);
    }
    cancelResolve(false);
    await _util.whenIdle();
  }
}

// シナリオ 2: 2 ストリーム合流の通常完了・キャンセル伝播・エラー伝播・早期クローズ
async function runMergedScenario(
  label,
  configA,
  configB,
  { cancelAfterMs = null, stopAfterExecution = null } = {}
) {
  console.log(`\n=== ${label} ===`);
  const { promise: cancelPromise, resolve: cancelResolve } = Promise.withResolvers();
  let timer = null;
  if (cancelAfterMs !== null) {
    timer = setTimeout(() => {
      console.log(`[host:merged] firing cancel future at ~${cancelAfterMs}ms`);
      cancelResolve(true);
    }, cancelAfterMs);
  }

  try {
    const [stream, done] = await reporter.startMerged(configA, configB, cancelPromise);
    const counts = { "workload-a": 0, "workload-b": 0 };
    let totalExecution = 0;
    for await (const item of stream) {
      logMetric(`[host:merged:${item.source}]`, item.metric);
      if (item.metric.phase === "execution") {
        counts[item.source] += 1;
        totalExecution += 1;
        if (stopAfterExecution !== null && totalExecution >= stopAfterExecution) {
          console.log(
            `[host:merged] reached ${totalExecution} execution samples, closing merged stream`
          );
          break;
        }
      }
    }
    const completion = await done;
    console.log(
      `[host:merged] stream ended (a=${counts["workload-a"]}, b=${counts["workload-b"]}), ` +
        `overall=${formatStatus(completion.overall)}, ` +
        `sourceA=${formatStatus(completion.sourceA)}, ` +
        `sourceB=${formatStatus(completion.sourceB)}`
    );
  } finally {
    if (timer !== null) {
      clearTimeout(timer);
    }
    cancelResolve(false);
    await _util.whenIdle();
  }
}

async function main() {
  // 1a. 単一ストリームの正常完了 (maxSamples = 3)
  await runSingleScenario("Scenario 1a: start-single (ok, maxSamples=3)", {
    warmupIters: 50,
    itersPerSample: 200,
    maxSamples: 3,
    sampleIntervalMs: 5n,
    timeoutMs: undefined,
    fault: "none",
  });

  // 1b. ホストからの cancel future による協調キャンセル
  await runSingleScenario(
    "Scenario 1b: start-single (host cancel after 40ms)",
    {
      warmupIters: 50,
      itersPerSample: 200,
      maxSamples: undefined,
      sampleIntervalMs: 12n,
      timeoutMs: undefined,
      fault: "none",
    },
    40
  );

  // 1c. wasi:clocks/monotonic-clock@0.3.0 によるゲスト側タイムアウト
  await runSingleScenario("Scenario 1c: start-single (guest timeout=42ms)", {
    warmupIters: 50,
    itersPerSample: 200,
    maxSamples: undefined,
    sampleIntervalMs: 12n,
    timeoutMs: 42n,
    fault: "none",
  });

  // 2a. 2 つの異なる間隔のワークロードを合流して通常完了
  await runMergedScenario(
    "Scenario 2a: start-merged (normal fan-in, mixed intervals)",
    {
      warmupIters: 50,
      itersPerSample: 200,
      maxSamples: 4,
      sampleIntervalMs: 8n,
      timeoutMs: undefined,
      fault: "none",
    },
    {
      warmupIters: 50,
      itersPerSample: 200,
      maxSamples: 3,
      sampleIntervalMs: 18n,
      timeoutMs: undefined,
      fault: "none",
    }
  );

  // 2b. 合流中のホストキャンセルを両ランナーへ伝播
  await runMergedScenario(
    "Scenario 2b: start-merged (host cancel propagation at 45ms)",
    {
      warmupIters: 50,
      itersPerSample: 200,
      maxSamples: undefined,
      sampleIntervalMs: 10n,
      timeoutMs: undefined,
      fault: "none",
    },
    {
      warmupIters: 50,
      itersPerSample: 200,
      maxSamples: undefined,
      sampleIntervalMs: 16n,
      timeoutMs: undefined,
      fault: "none",
    },
    { cancelAfterMs: 45 }
  );

  // 2c. workload-b の致命的エラー発生時に workload-a を停止し失敗を伝播
  await runMergedScenario(
    "Scenario 2c: start-merged (fatal error propagation from workload-b)",
    {
      warmupIters: 50,
      itersPerSample: 200,
      maxSamples: undefined,
      sampleIntervalMs: 10n,
      timeoutMs: undefined,
      fault: "none",
    },
    {
      warmupIters: 50,
      itersPerSample: 200,
      maxSamples: undefined,
      sampleIntervalMs: 10n,
      timeoutMs: undefined,
      fault: "fatal-mid-stream",
    }
  );

  // 2d. ホスト側の break による早期クローズで両ランナーの teardown を実行
  await runMergedScenario(
    "Scenario 2d: start-merged (downstream early close after 4 samples)",
    {
      warmupIters: 50,
      itersPerSample: 200,
      maxSamples: undefined,
      sampleIntervalMs: 10n,
      timeoutMs: undefined,
      fault: "none",
    },
    {
      warmupIters: 50,
      itersPerSample: 200,
      maxSamples: undefined,
      sampleIntervalMs: 14n,
      timeoutMs: undefined,
      fault: "none",
    },
    { stopAfterExecution: 4 }
  );
}

await main();
