// wasi:http/handler@0.3.0 と stream<u8> のチャンク境界非保存・一括コピー・トレーラー連携を
// 決定的に検証する自己完結型の Node.js ドライバーです。
import { types } from "@bytecodealliance/preview3-shim/http";
import { stream } from "@bytecodealliance/preview3-shim/stream";
import { future } from "@bytecodealliance/preview3-shim/future";
import { handler, _util } from "./generated/wasm-stream-http.js";

const { Fields, Request, Response } = types;
const encoder = new TextEncoder();
const decoder = new TextDecoder();

function formatEntries(fields) {
  return fields
    .copyAll()
    .map(([k, v]) => `${k}=${decoder.decode(v)}`)
    .join(", ");
}

async function runStreamingRequest({
  label,
  method = { tag: "post" },
  path = "/transform",
  chunks = [],
  yieldBetweenChunks = false,
  summarizeBody = false,
  buildTrailers = () => ({ tag: "ok", val: null }),
}) {
  console.log(`\n=== ${label} ===`);
  const { tx: reqBodyTx, rx: reqBodyRx } = stream();
  const { tx: reqTrailersTx, rx: reqTrailersRx } = future();

  const headers = Fields.fromList([
    ["content-type", encoder.encode("text/plain; charset=utf-8")],
  ]);
  const [req] = Request.new(headers, reqBodyRx, reqTrailersRx, null);
  req.setMethod(method);
  req.setPathWithQuery(path);

  const producer = (async () => {
    try {
      for (const chunk of chunks) {
        await reqBodyTx.write(chunk);
        if (yieldBetweenChunks) {
          await new Promise((resolve) => setTimeout(resolve, 0));
        }
      }
      await reqBodyTx.close();
      await reqTrailersTx.write(buildTrailers());
    } catch (err) {
      await reqTrailersTx.write({
        tag: "err",
        val: { tag: "internal-error", val: String(err) },
      });
    }
  })();

  let res;
  try {
    res = await handler.handle(req);
  } catch (err) {
    await producer;
    const payload = err?.payload;
    if (payload) {
      console.log(
        `[host] handle rejected pre-stream: tag=${payload.tag} val=${payload.val ?? "none"}`
      );
      await _util.whenIdle();
      return;
    }
    throw err;
  }

  console.log(
    `[host] response status=${res.getStatusCode()} headers=[${formatEntries(res.getHeaders())}]`
  );

  const { rx: resAckRx } = future();
  const [respBody, respTrailers] = Response.consumeBody(res, resAckRx);

  let respChunks = 0;
  let respBytes = 0;
  let outputText = "";

  if (respBody) {
    for await (const chunk of respBody) {
      respChunks += 1;
      respBytes += chunk.byteLength;
      outputText += decoder.decode(chunk, { stream: true });
    }
    outputText += decoder.decode();
  }

  if (outputText.length > 0) {
    const lines = outputText.trimEnd().split("\n");
    if (summarizeBody && lines.length > 4) {
      console.log(`[host:body] ${lines[0]}`);
      console.log(`[host:body] ... (${lines.length - 2} lines omitted) ...`);
      console.log(`[host:body] ${lines[lines.length - 1]}`);
    } else {
      for (const line of lines) {
        console.log(`[host:body] ${line}`);
      }
    }
  }
  console.log(
    `[host] response stream stats: hostChunksSent=${chunks.length} respChunksRead=${respChunks} respBytes=${respBytes}`
  );

  const trailersOutcome = await respTrailers;
  if (trailersOutcome.tag === "ok") {
    if (trailersOutcome.val) {
      console.log(
        `[host:trailers] ok: ${formatEntries(trailersOutcome.val)}`
      );
    } else {
      console.log("[host:trailers] ok: none");
    }
  } else {
    const errPayload = trailersOutcome.val;
    console.log(
      `[host:trailers] err: tag=${errPayload.tag} message=${errPayload.val ?? "none"}`
    );
  }

  await producer;
  await _util.whenIdle();
}

async function main() {
  // Scenario 1: Split UTF-8 characters ('日', '本', '🦀') and coalesced lines across arbitrary chunk boundaries
  await runStreamingRequest({
    label: "Scenario 1: Split UTF-8 & coalesced lines across chunks",
    chunks: [
      Uint8Array.from([0x68, 0x65, 0x6c, 0x6c, 0x6f, 0x0a, 0xe6, 0x97]), // "hello\n" + first 2 bytes of '日'
      Uint8Array.from([0xa5, 0xe6, 0x9c]), // last byte of '日' + first 2 bytes of '本'
      Uint8Array.from([0xac, 0xe8, 0xaa, 0x9e, 0x0a, 0x62, 0x79, 0x65, 0x0a, 0xf0, 0x9f]), // "語\nbye\n" + first 2 bytes of '🦀'
      Uint8Array.from([0xa6, 0x80, 0x20, 0x72, 0x75, 0x73, 0x74, 0x0a]), // last 2 bytes of '🦀' + " rust\n"
    ],
    yieldBetweenChunks: true,
    buildTrailers: () => ({
      tag: "ok",
      val: Fields.fromList([
        ["x-expected-lines", encoder.encode("4")],
        ["x-request-tag", encoder.encode("split-utf8-demo")],
      ]),
    }),
  });

  // Scenario 2: Single 10 KiB contiguous buffer split across the guest's 4 KiB StreamReader buffer
  const bulkLines = Array.from({ length: 80 }, (_, i) => {
    const prefix = `item-${String(i + 1).padStart(2, "0")}:`;
    return `${prefix}${"a".repeat(127 - prefix.length)}\n`;
  }).join("");
  const bulkBuffer = encoder.encode(bulkLines);
  await runStreamingRequest({
    label: "Scenario 2: Bulk contiguous write (10 KiB) split across 4 KiB reads",
    chunks: [bulkBuffer],
    summarizeBody: true,
    buildTrailers: () => ({
      tag: "ok",
      val: Fields.fromList([
        ["x-expected-lines", encoder.encode("80")],
        ["x-request-tag", encoder.encode("bulk-10k")],
      ]),
    }),
  });

  // Scenario 3a: Mid-stream invalid UTF-8 error reported via response trailers future
  await runStreamingRequest({
    label: "Scenario 3a: Mid-stream invalid UTF-8 error propagation",
    chunks: [
      encoder.encode("valid-first-line\n"),
      Uint8Array.from([0xff, 0xfe, 0x0a]),
    ],
    yieldBetweenChunks: true,
    buildTrailers: () => ({ tag: "ok", val: null }),
  });

  // Scenario 3b: Upstream request trailer error propagation
  await runStreamingRequest({
    label: "Scenario 3b: Upstream request trailer error propagation",
    chunks: [encoder.encode("partial-payload\n")],
    yieldBetweenChunks: true,
    buildTrailers: () => ({
      tag: "err",
      val: { tag: "connection-terminated" },
    }),
  });

  // Scenario 3c: Request trailer validation mismatch (x-expected-lines != actual)
  await runStreamingRequest({
    label: "Scenario 3c: Request trailer validation failure",
    chunks: [encoder.encode("first\nsecond\n")],
    yieldBetweenChunks: true,
    buildTrailers: () => ({
      tag: "ok",
      val: Fields.fromList([["x-expected-lines", encoder.encode("99")]]),
    }),
  });

  // Scenario 3d: Pre-stream rejection via Result<Response, ErrorCode>
  await runStreamingRequest({
    label: "Scenario 3d: Pre-stream rejection (/reject)",
    path: "/reject",
    chunks: [],
  });
}

await main();
