// WASI 0.3 の future を用いたフェーズ分離・ゲート制御・デフォルト値・読み手破棄を検証するホストです。
import { reporter, _util } from "./generated/bench-pipeline.js";

function formatError(err) {
  return `tag=${err.tag} message=${err.val}`;
}

async function runScenario(label, config, { maxWarmupMs, executionIters }) {
  console.log(`\n=== ${label} ===`);
  const { promise: gatePromise, resolve: resolveGate } = Promise.withResolvers();

  try {
    const [readyPromise, summaryPromise] = await reporter.start(config, gatePromise);

    const ready = await readyPromise;
    if (ready.tag === "err") {
      console.log(`[host] ready failed: ${formatError(ready.val)}`);
      resolveGate({ tag: "abort" });
      const summary = await summaryPromise;
      if (summary.tag === "err") {
        console.log(`[host] summary resolved: err ${formatError(summary.val)}`);
      }
      return;
    }

    const warmup = ready.val;
    console.log(
      `[host] ready: benchmark=${warmup.benchmark} setupMs=${warmup.setupMs.toFixed(3)} ` +
        `warmupIters=${warmup.warmupIters} warmupMs=${warmup.warmupElapsedMs.toFixed(3)}`
    );

    if (warmup.warmupElapsedMs > maxWarmupMs) {
      console.log(
        `[host] warmupMs (${warmup.warmupElapsedMs.toFixed(3)}) > threshold (${maxWarmupMs}), sending abort`
      );
      resolveGate({ tag: "abort" });
    } else {
      console.log(`[host] warmup ok, sending proceed(iters=${executionIters})`);
      resolveGate({ tag: "proceed", val: executionIters });
    }

    const summary = await summaryPromise;
    if (summary.tag === "err") {
      console.log(`[host] summary resolved: err ${formatError(summary.val)}`);
      return;
    }

    const m = summary.val;
    console.log(
      `[host] summary: benchmark=${m.benchmark} iters=${m.iters} ` +
        `elapsedMs=${m.elapsedMs.toFixed(3)} nsPerIter=${m.nsPerIter.toFixed(1)} ` +
        `opsPerSec=${Math.round(m.opsPerSec)}`
    );
  } finally {
    resolveGate({ tag: "abort" });
    await _util.whenIdle();
  }
}

async function runWarmupOnlyScenario(label, config, executionIters) {
  console.log(`\n=== ${label} ===`);
  const { promise: gatePromise, resolve: resolveGate } = Promise.withResolvers();

  try {
    const readyPromise = await reporter.startWarmupOnly(config, gatePromise);
    const ready = await readyPromise;
    if (ready.tag === "err") {
      console.log(`[host] ready failed: ${formatError(ready.val)}`);
      return;
    }

    const warmup = ready.val;
    console.log(
      `[host] ready (warmup-only): benchmark=${warmup.benchmark} ` +
        `warmupIters=${warmup.warmupIters} warmupMs=${warmup.warmupElapsedMs.toFixed(3)}`
    );
    console.log(`[host] sending proceed(iters=${executionIters}) after reporter dropped summary reader`);
    resolveGate({ tag: "proceed", val: executionIters });
  } finally {
    resolveGate({ tag: "abort" });
    await _util.whenIdle();
  }
}

await runScenario(
  "Scenario 1: normal flow (ready -> proceed -> summary)",
  { warmupIters: 50, fault: "none" },
  { maxWarmupMs: 1000, executionIters: 500 }
);

await runScenario(
  "Scenario 2: host aborts via gate future (ready -> abort -> teardown)",
  { warmupIters: 50, fault: "none" },
  { maxWarmupMs: 0, executionIters: 500 }
);

await runScenario(
  "Scenario 3: setup failure triggers summary default closure",
  { warmupIters: 50, fault: "fail-setup" },
  { maxWarmupMs: 1000, executionIters: 500 }
);

await runWarmupOnlyScenario(
  "Scenario 4: reporter drops summary reader (runner detects FutureWriteError)",
  { warmupIters: 50, fault: "none" },
  200
);

await runScenario(
  "Scenario 5: teardown failure reported through summary future",
  { warmupIters: 50, fault: "fail-teardown" },
  { maxWarmupMs: 1000, executionIters: 200 }
);
