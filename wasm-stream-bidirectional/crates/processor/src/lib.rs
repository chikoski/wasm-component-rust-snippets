//! フレーミングされた行ストリームを NDJSON として解釈し、
//! サービス別集計を付与したイベントストリームを返すステージ 2 コンポーネントです。

use std::collections::BTreeMap;

wit_bindgen::generate!({
    path: "../../wit",
    world: "ndjson-processor",
});

use exports::wasm_stream::bidirectional::processor::Guest;
use wasm_stream::bidirectional::framer;
use wasm_stream::bidirectional::types::{PipelineError, PipelineSummary, ProcessedEvent};

struct Component;

struct NdjsonRecord {
    seq: u64,
    service: String,
    status: u16,
    latency_ms: f64,
}

enum JsonValue {
    String(String),
    Number(String),
    Other,
}

fn parse_json_string(bytes: &[u8], idx: &mut usize) -> Result<String, String> {
    if bytes.get(*idx) != Some(&b'"') {
        return Err("expected opening quote".to_string());
    }
    *idx += 1;
    let mut out = String::new();
    while *idx < bytes.len() {
        let b = bytes[*idx];
        *idx += 1;
        match b {
            b'"' => return Ok(out),
            b'\\' => {
                let esc = *bytes
                    .get(*idx)
                    .ok_or_else(|| "unterminated escape sequence".to_string())?;
                *idx += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    _ => return Err(format!("unsupported escape \\{}", esc as char)),
                }
            }
            _ => {
                let rest = std::str::from_utf8(&bytes[*idx - 1..])
                    .map_err(|_| "invalid UTF-8 inside string".to_string())?;
                let ch = rest.chars().next().unwrap();
                *idx += ch.len_utf8() - 1;
                out.push(ch);
            }
        }
    }
    Err("unterminated JSON string".to_string())
}

fn skip_ws(bytes: &[u8], idx: &mut usize) {
    while *idx < bytes.len() && bytes[*idx].is_ascii_whitespace() {
        *idx += 1;
    }
}

fn parse_json_value(bytes: &[u8], idx: &mut usize) -> Result<JsonValue, String> {
    skip_ws(bytes, idx);
    let first = *bytes
        .get(*idx)
        .ok_or_else(|| "unexpected end of JSON value".to_string())?;
    if first == b'"' {
        return Ok(JsonValue::String(parse_json_string(bytes, idx)?));
    }
    let start = *idx;
    while *idx < bytes.len() && !matches!(bytes[*idx], b',' | b'}' | b' ' | b'\t' | b'\r' | b'\n')
    {
        *idx += 1;
    }
    let raw = std::str::from_utf8(&bytes[start..*idx]).map_err(|_| "invalid token".to_string())?;
    if raw.is_empty() {
        return Err("empty JSON value".to_string());
    }
    if matches!(
        raw.as_bytes()[0],
        b'-' | b'0'..=b'9'
    ) {
        Ok(JsonValue::Number(raw.to_string()))
    } else if matches!(raw, "true" | "false" | "null") {
        Ok(JsonValue::Other)
    } else {
        Err(format!("unexpected JSON token '{raw}'"))
    }
}

/// 1 行のフラットな NDJSON オブジェクトから必須フィールドを抽出します。
fn parse_ndjson_line(line: &str, line_number: u64) -> Result<NdjsonRecord, PipelineError> {
    let err = |msg: String| PipelineError::InvalidRecord(format!("line {line_number}: {msg}"));
    let bytes = line.trim().as_bytes();
    let mut idx = 0;

    if bytes.get(idx) != Some(&b'{') {
        return Err(err("expected JSON object starting with '{'".to_string()));
    }
    idx += 1;
    skip_ws(bytes, &mut idx);

    let mut seq: Option<u64> = None;
    let mut service: Option<String> = None;
    let mut status: Option<u16> = None;
    let mut latency_ms: Option<f64> = None;

    if bytes.get(idx) != Some(&b'}') {
        loop {
            skip_ws(bytes, &mut idx);
            let key = parse_json_string(bytes, &mut idx).map_err(err)?;
            skip_ws(bytes, &mut idx);
            if bytes.get(idx) != Some(&b':') {
                return Err(err(format!("expected ':' after key '{key}'")));
            }
            idx += 1;
            let val = parse_json_value(bytes, &mut idx).map_err(err)?;

            match key.as_str() {
                "seq" => {
                    let JsonValue::Number(raw) = val else {
                        return Err(err("'seq' must be an unsigned integer".to_string()));
                    };
                    seq = Some(
                        raw.parse::<u64>()
                            .map_err(|_| err(format!("invalid 'seq' value '{raw}'")))?,
                    );
                }
                "service" => {
                    let JsonValue::String(s) = val else {
                        return Err(err("'service' must be a string".to_string()));
                    };
                    if s.is_empty() {
                        return Err(err("'service' must not be empty".to_string()));
                    }
                    service = Some(s);
                }
                "status" => {
                    let JsonValue::Number(raw) = val else {
                        return Err(err("'status' must be an integer".to_string()));
                    };
                    status = Some(
                        raw.parse::<u16>()
                            .map_err(|_| err(format!("invalid 'status' value '{raw}'")))?,
                    );
                }
                "latency_ms" => {
                    let JsonValue::Number(raw) = val else {
                        return Err(err("'latency_ms' must be a number".to_string()));
                    };
                    let parsed = raw
                        .parse::<f64>()
                        .map_err(|_| err(format!("invalid 'latency_ms' value '{raw}'")))?;
                    if !parsed.is_finite() || parsed < 0.0 {
                        return Err(err("'latency_ms' must be non-negative".to_string()));
                    }
                    latency_ms = Some(parsed);
                }
                _ => {}
            }

            skip_ws(bytes, &mut idx);
            match bytes.get(idx) {
                Some(&b',') => idx += 1,
                Some(&b'}') => break,
                _ => return Err(err("expected ',' or '}' in JSON object".to_string())),
            }
        }
    }

    idx += 1;
    skip_ws(bytes, &mut idx);
    if idx != bytes.len() {
        return Err(err("trailing characters after JSON object".to_string()));
    }

    Ok(NdjsonRecord {
        seq: seq.ok_or_else(|| err("missing required field 'seq'".to_string()))?,
        service: service.ok_or_else(|| err("missing required field 'service'".to_string()))?,
        status: status.ok_or_else(|| err("missing required field 'status'".to_string()))?,
        latency_ms: latency_ms
            .ok_or_else(|| err("missing required field 'latency_ms'".to_string()))?,
    })
}

impl Guest for Component {
    /// 入力バイトストリームを framer へ渡し、行ストリームと出力ストリームを並行に処理します。
    async fn process_ndjson(
        input: wit_bindgen::StreamReader<u8>,
    ) -> (
        wit_bindgen::StreamReader<ProcessedEvent>,
        wit_bindgen::FutureReader<Result<PipelineSummary, PipelineError>>,
    ) {
        let (mut lines, framer_done) = framer::frame_lines(input).await;
        let (mut out_tx, out_rx) = wit_stream::new();
        let (done_tx, done_rx) = wit_future::new(|| {
            Ok(PipelineSummary {
                total_lines: 0,
                processed_records: 0,
                error_records: 0,
            })
        });

        wit_bindgen::spawn_local(async move {
            let mut stats: BTreeMap<String, (u64, f64)> = BTreeMap::new();
            let mut processed_records: u64 = 0;
            let mut error_records: u64 = 0;
            let mut processor_err: Option<PipelineError> = None;

            while let Some(line) = lines.next().await {
                let record = match parse_ndjson_line(&line.text, line.line_number) {
                    Ok(rec) => rec,
                    Err(err) => {
                        eprintln!(
                            "[ndjson-processor] invalid record at line {}, aborting pipeline",
                            line.line_number
                        );
                        processor_err = Some(err);
                        break;
                    }
                };

                let entry = stats.entry(record.service.clone()).or_insert((0, 0.0));
                entry.0 += 1;
                entry.1 += record.latency_ms;
                let service_count = entry.0;
                let service_avg_ms = entry.1 / service_count as f64;
                let is_error = record.status >= 500;

                let event = ProcessedEvent {
                    line_number: line.line_number,
                    seq: record.seq,
                    service: record.service,
                    status: record.status,
                    latency_ms: record.latency_ms,
                    service_count,
                    service_avg_ms,
                    is_error,
                };

                if out_tx.write_one(event).await.is_some() {
                    eprintln!(
                        "[ndjson-processor] downstream closed after {processed_records} records, dropping framed-line stream"
                    );
                    break;
                }

                processed_records += 1;
                if is_error {
                    error_records += 1;
                }
            }

            // 下流ストリームを閉じてホスト側の読み取りを完了させた上で、
            // 上流の行ストリームを破棄して framer の停止と完了通知を待ち合わせます。
            drop(out_tx);
            drop(lines);
            let framer_outcome = framer_done.await;

            let final_outcome = match (processor_err, framer_outcome) {
                (Some(err), _) => Err(err),
                (None, Err(err)) => Err(err),
                (None, Ok(total_lines)) => Ok(PipelineSummary {
                    total_lines,
                    processed_records,
                    error_records,
                }),
            };

            let _ = done_tx.write(final_outcome).await;
        });

        (out_rx, done_rx)
    }
}

export!(Component);
