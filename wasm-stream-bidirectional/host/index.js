// ホストからゲストへ stream<u8> を送り、2 段構成のゲストパイプラインから
// 変換・集計済みイベントストリームと完了 future を受け取る双方向サンプルホストです。
import { processor, _util } from "./generated/bidirectional-pipeline.js";

const encoder = new TextEncoder();

function delay(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function logEvent(prefix, event) {
  console.log(
    `${prefix} line=${event.lineNumber} seq=${event.seq} service=${event.service} ` +
      `status=${event.status} latencyMs=${event.latencyMs.toFixed(1)} ` +
      `count=${event.serviceCount} avgMs=${event.serviceAvgMs.toFixed(2)} isError=${event.isError}`
  );
}

function logOutcome(prefix, outcome) {
  if (outcome.tag === "ok") {
    const s = outcome.val;
    console.log(
      `${prefix} future resolved: ok totalLines=${s.totalLines} ` +
        `processedRecords=${s.processedRecords} errorRecords=${s.errorRecords}`
    );
  } else {
    console.log(
      `${prefix} future resolved: err tag=${outcome.val.tag} message=${outcome.val.val}`
    );
  }
}

// 任意のバイト配列を、指定サイズ列で意図的に分割・結合したチャンク列へ変換します。
function splitByPattern(bytes, sizes) {
  const chunks = [];
  let offset = 0;
  let patternIdx = 0;
  while (offset < bytes.length) {
    const size = sizes[patternIdx % sizes.length];
    const end = Math.min(offset + size, bytes.length);
    chunks.push(bytes.subarray(offset, end));
    offset = end;
    patternIdx += 1;
  }
  return chunks;
}

// シナリオ 1: チャンク境界の非保存と並行入出力、正常 EOF 伝播を確認します。
async function runNormalChunkBoundaryScenario() {
  console.log("\n=== Scenario 1: chunk-boundary framing & normal EOF ===");

  const payloadText =
    '{"seq":1,"service":"auth","status":200,"latency_ms":12.0}\n' +
    '{"seq":2,"service":"billing","status":200,"latency_ms":24.5}\r\n' +
    "\n" +
    '{"seq":3,"service":"auth","status":503,"latency_ms":42.0}\n' +
    '{"seq":4,"service":"billing","status":200,"latency_ms":15.5}\n' +
    '{"seq":5,"service":"auth","status":200,"latency_ms":18.0}';

  const rawBytes = encoder.encode(payloadText);
  // 短い分割と複数行をまたぐ結合チャンクを混在させます。
  const chunks = splitByPattern(rawBytes, [17, 9, 95, 5, 64, 11]);

  async function* byteSource() {
    let sent = 0;
    try {
      for (const chunk of chunks) {
        await delay(5);
        sent += 1;
        console.log(`[host:normal:in] yielding chunk ${sent}/${chunks.length} (${chunk.length} bytes)`);
        yield chunk;
      }
      console.log("[host:normal:in] EOF reached");
    } finally {
      console.log(`[host:normal:in] input stream closed after ${sent}/${chunks.length} chunks`);
    }
  }

  const [events, done] = await processor.processNdjson(byteSource());
  for await (const event of events) {
    logEvent("[host:normal:out]", event);
  }

  const outcome = await done;
  logOutcome("[host:normal]", outcome);
  await _util.whenIdle();
}

// シナリオ 2: ホストが途中で読み取りを打ち切ったとき、上流へのクローズが伝播することを確認します。
async function runEarlyCloseScenario() {
  console.log("\n=== Scenario 2: early downstream close propagating upstream ===");

  const totalRecords = 20;
  const targetEvents = 3;

  async function* continuousSource() {
    let sent = 0;
    try {
      for (let seq = 1; seq <= totalRecords; seq += 1) {
        await delay(10);
        const service = seq % 2 === 0 ? "billing" : "auth";
        const line = `{"seq":${seq},"service":"${service}","status":200,"latency_ms":${10 + seq}}\n`;
        sent = seq;
        console.log(`[host:early:in] yielding record ${seq}/${totalRecords}`);
        yield encoder.encode(line);
      }
    } finally {
      console.log(
        `[host:early:in] upstream generator closed via finally after ${sent}/${totalRecords} chunks`
      );
    }
  }

  const [events, done] = await processor.processNdjson(continuousSource());
  let received = 0;
  for await (const event of events) {
    logEvent("[host:early:out]", event);
    received += 1;
    if (received >= targetEvents) {
      console.log(`[host:early:out] received ${received} events, breaking loop to close stream`);
      break;
    }
  }

  const outcome = await done;
  logOutcome("[host:early]", outcome);
  await _util.whenIdle();
}

// シナリオ 3: NDJSON 構文エラー時にエラーが future へ伝播し、上流ストリームも停止することを確認します。
async function runInvalidRecordScenario() {
  console.log("\n=== Scenario 3: invalid NDJSON record propagating error ===");

  const lines = [
    '{"seq":1,"service":"auth","status":200,"latency_ms":11.0}\n',
    '{"seq":2,"service":"search","status":200,"latency_ms":30.0}\n',
    '{"seq":3,"service":"search","status":"bad","latency_ms":19.0}\n',
    '{"seq":4,"service":"auth","status":200,"latency_ms":14.0}\n',
    '{"seq":5,"service":"auth","status":200,"latency_ms":15.0}\n',
    '{"seq":6,"service":"auth","status":200,"latency_ms":16.0}\n',
  ];

  async function* sourceWithBadLine() {
    let sent = 0;
    try {
      for (const line of lines) {
        await delay(10);
        sent += 1;
        console.log(`[host:invalid-rec:in] yielding line ${sent}/${lines.length}`);
        yield encoder.encode(line);
      }
    } finally {
      console.log(
        `[host:invalid-rec:in] upstream generator closed after ${sent}/${lines.length} chunks`
      );
    }
  }

  const [events, done] = await processor.processNdjson(sourceWithBadLine());
  for await (const event of events) {
    logEvent("[host:invalid-rec:out]", event);
  }

  const outcome = await done;
  logOutcome("[host:invalid-rec]", outcome);
  await _util.whenIdle();
}

// シナリオ 4: line-framer が検出した不正 UTF-8 エラーがステージ 2 経由でホストへ届くことを確認します。
async function runInvalidUtf8Scenario() {
  console.log("\n=== Scenario 4: invalid UTF-8 byte sequence in framer ===");

  const chunks = [
    encoder.encode('{"seq":1,"service":"auth","status":200,"latency_ms":9.5}\n'),
    new Uint8Array([0x7b, 0xff, 0xfe, 0x0a]),
  ];

  async function* sourceWithBadUtf8() {
    for (const chunk of chunks) {
      await delay(5);
      yield chunk;
    }
  }

  const [events, done] = await processor.processNdjson(sourceWithBadUtf8());
  for await (const event of events) {
    logEvent("[host:invalid-utf8:out]", event);
  }

  const outcome = await done;
  logOutcome("[host:invalid-utf8]", outcome);
  await _util.whenIdle();
}

async function main() {
  await runNormalChunkBoundaryScenario();
  await runEarlyCloseScenario();
  await runInvalidRecordScenario();
  await runInvalidUtf8Scenario();
}

await main();
