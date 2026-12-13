// 合成済み Wasm コンポーネントからメトリクスストリームを受信し、
// 目標サンプル数に達した時点でホスト側からストリームを閉じるサンプルホストです。
import { reporter, _util } from "./generated/bench-pipeline.js";

// 本計測フェーズで取得する目標サンプル数です。
const TARGET_EXECUTION_SAMPLES = 5;

async function main() {
  // ウォームアップ回数と 1 サンプルあたりの反復回数を指定して計測ストリームを開始します。
  // 上限サンプル数はゲストへ渡さず、ホスト側の読み取り打ち切りで終了を制御します。
  const stream = await reporter.start({
    warmupIters: 50,
    itersPerSample: 200,
  });

  let executionSamples = 0;

  // WASI 0.3 の stream は jco により JS の AsyncIterable として公開されます。
  for await (const metric of stream) {
    console.log(
      `[host] benchmark=${metric.benchmark} phase=${metric.phase} iter=${metric.iteration} ` +
        `elapsedMs=${metric.elapsedMs.toFixed(3)} nsPerIter=${metric.nsPerIter.toFixed(1)} ` +
        `opsPerSec=${Math.round(metric.opsPerSec)}`
    );

    if (metric.phase === "execution") {
      executionSamples += 1;
      if (executionSamples >= TARGET_EXECUTION_SAMPLES) {
        console.log(
          `[host] received ${executionSamples} execution samples, closing stream`
        );
        // for await から break で抜けると AsyncIterator の return が呼ばれ、ストリームがクローズされます。
        break;
      }
    }
  }

  // ストリームクローズ後にゲスト側のバックグラウンドタスクと teardown 完了を待ち合わせます。
  await _util.whenIdle();
  console.log("[host] finished");
}

await main();
