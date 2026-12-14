// 3 通りの WASI 0.3 ストリームエラーハンドリングを順次実行して
// ホスト側でのハンドリング挙動を確認するサンプルホストです。
import { reporter, _util } from "./generated/bench-pipeline.js";

const TARGET_EXECUTION_SAMPLES = 5;

function logMetric(prefix, metric) {
  console.log(
    `${prefix} benchmark=${metric.benchmark} phase=${metric.phase} iter=${metric.iteration} ` +
      `elapsedMs=${metric.elapsedMs.toFixed(3)} nsPerIter=${metric.nsPerIter.toFixed(1)} ` +
      `opsPerSec=${Math.round(metric.opsPerSec)}`
  );
}

// シナリオ 1: result<stream<metric>, bench-error>
// ストリームを返す前の設定検証や setup 失敗を try / catch で捕捉します。
async function runCheckedScenario(label, config) {
  console.log(`\n=== ${label} ===`);
  try {
    const stream = await reporter.startChecked(config);
    for await (const metric of stream) {
      logMetric("[host:checked]", metric);
      if (metric.phase === "execution" && metric.iteration >= 2n) {
        break;
      }
    }
  } catch (err) {
    // jco は result の err を payload プロパティ付きの Error として送出します。
    const payload = err?.payload;
    if (payload) {
      console.log(`[host:checked] caught pre-stream error: tag=${payload.tag} message=${payload.val}`);
    } else {
      throw err;
    }
  }
  await _util.whenIdle();
}

// シナリオ 2: stream<result<metric, sample-error>>
// 要素ごとの tag を見て Ok だけを集計し、一時的失敗を観測しつつ計測を継続します。
async function runPerItemScenario() {
  console.log("\n=== Scenario 2: start-per-item (transient-sample-error) ===");
  const stream = await reporter.startPerItem({
    warmupIters: 50,
    itersPerSample: 200,
    fault: "transient-sample-error",
  });

  let okCount = 0;
  let errCount = 0;

  for await (const item of stream) {
    if (item.tag === "err") {
      errCount += 1;
      console.log(
        `[host:per-item] sample error phase=${item.val.phase} iter=${item.val.iteration} message=${item.val.message}`
      );
      continue;
    }

    const metric = item.val;
    logMetric("[host:per-item]", metric);

    if (metric.phase === "execution") {
      okCount += 1;
      if (okCount >= TARGET_EXECUTION_SAMPLES) {
        console.log(
          `[host:per-item] collected ${okCount} execution samples (${errCount} errors), closing stream`
        );
        break;
      }
    }
  }

  await _util.whenIdle();
}

// シナリオ 3: tuple<stream<metric>, future<result<_, bench-error>>>
// ストリーム読み取り終了後に future を await し、正常終了・途中致命的失敗・後処理失敗を判定します。
async function runWithCompletionScenario(label, fault) {
  console.log(`\n=== ${label} ===`);
  const [stream, done] = await reporter.startWithCompletion({
    warmupIters: 50,
    itersPerSample: 200,
    fault,
  });

  let executionCount = 0;
  for await (const metric of stream) {
    logMetric("[host:completion]", metric);
    if (metric.phase === "execution") {
      executionCount += 1;
      if (executionCount >= TARGET_EXECUTION_SAMPLES) {
        console.log(
          `[host:completion] received ${executionCount} execution samples, closing stream`
        );
        break;
      }
    }
  }

  // for await を抜けてストリームを閉じた後に完了 future を待ち合わせます。
  const outcome = await done;
  if (outcome.tag === "ok") {
    console.log("[host:completion] future resolved: ok");
  } else {
    console.log(
      `[host:completion] future resolved: err tag=${outcome.val.tag} message=${outcome.val.val}`
    );
  }

  await _util.whenIdle();
}

async function main() {
  await runCheckedScenario("Scenario 1a: start-checked (invalid-config)", {
    warmupIters: 50,
    itersPerSample: 0,
    fault: "none",
  });

  await runCheckedScenario("Scenario 1b: start-checked (fail-setup)", {
    warmupIters: 50,
    itersPerSample: 200,
    fault: "fail-setup",
  });

  await runPerItemScenario();

  await runWithCompletionScenario("Scenario 3a: start-with-completion (none)", "none");
  await runWithCompletionScenario(
    "Scenario 3b: start-with-completion (fatal-mid-stream)",
    "fatal-mid-stream"
  );
  await runWithCompletionScenario(
    "Scenario 3c: start-with-completion (fail-teardown)",
    "fail-teardown"
  );
}

await main();
