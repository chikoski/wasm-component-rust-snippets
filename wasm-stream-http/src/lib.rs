wit_bindgen::generate!({
    world: "wasi:http/service@0.3.0",
    generate_all,
});

use std::str;

use wit_bindgen::StreamResult;

use crate::exports::wasi::http::handler::Guest;
use crate::wasi::http::types::{ErrorCode, Headers, Method, Request, Response, Trailers};

const READ_BUF_CAPACITY: usize = 4096;

struct Component;

#[derive(Debug)]
enum FrameError {
    InvalidUtf8(&'static str),
    TrailerValidation(String),
    Upstream(ErrorCode),
}

impl FrameError {
    fn into_error_code(self) -> ErrorCode {
        match self {
            FrameError::InvalidUtf8(msg) => ErrorCode::InternalError(Some(msg.to_string())),
            FrameError::TrailerValidation(msg) => ErrorCode::InternalError(Some(msg)),
            FrameError::Upstream(code) => code,
        }
    }
}

fn format_line(line_no: u64, raw_line: &str, read_calls: u64) -> String {
    let trimmed = raw_line.strip_suffix('\r').unwrap_or(raw_line);
    format!(
        "line={line_no} bytes={} chars={} chunks_seen={read_calls} text={trimmed}\n",
        trimmed.len(),
        trimmed.chars().count()
    )
}

fn validate_and_build_trailers(
    req_trailers: Option<Trailers>,
    line_count: u64,
    read_calls: u64,
    bytes_received: u64,
    bytes_sent: u64,
) -> Result<Trailers, FrameError> {
    let mut entries = vec![
        (
            "x-lines-processed".to_string(),
            line_count.to_string().into_bytes(),
        ),
        (
            "x-chunks-observed".to_string(),
            read_calls.to_string().into_bytes(),
        ),
        (
            "x-bytes-received".to_string(),
            bytes_received.to_string().into_bytes(),
        ),
        (
            "x-bytes-sent".to_string(),
            bytes_sent.to_string().into_bytes(),
        ),
    ];

    if let Some(trailers) = req_trailers {
        if let Some(expected_raw) = trailers.get("x-expected-lines").into_iter().next() {
            let expected_str = str::from_utf8(&expected_raw).map_err(|_| {
                FrameError::TrailerValidation("x-expected-lines is not valid UTF-8".to_string())
            })?;
            let expected: u64 = expected_str.trim().parse().map_err(|_| {
                FrameError::TrailerValidation(format!(
                    "x-expected-lines is not an integer: {expected_str}"
                ))
            })?;
            if expected != line_count {
                return Err(FrameError::TrailerValidation(format!(
                    "line count mismatch: expected {expected}, processed {line_count}"
                )));
            }
            entries.push(("x-trailer-verified".to_string(), b"ok".to_vec()));
        }

        if let Some(tag_val) = trailers.get("x-request-tag").into_iter().next() {
            entries.push(("x-echo-request-tag".to_string(), tag_val));
        }
    }

    Headers::from_list(&entries).map_err(|err| {
        FrameError::TrailerValidation(format!("failed to construct response trailers: {err:?}"))
    })
}

async fn process_streaming_body(
    mut req_body_rx: wit_bindgen::StreamReader<u8>,
    req_trailers_rx: wit_bindgen::FutureReader<Result<Option<Trailers>, ErrorCode>>,
    req_res_tx: wit_bindgen::FutureWriter<Result<(), ErrorCode>>,
    mut resp_body_tx: wit_bindgen::StreamWriter<u8>,
) -> Result<Trailers, FrameError> {
    let mut read_buf = Vec::with_capacity(READ_BUF_CAPACITY);
    let mut utf8_pending = Vec::<u8>::new();
    let mut line_buf = String::new();

    let mut read_calls: u64 = 0;
    let mut bytes_received: u64 = 0;
    let mut bytes_sent: u64 = 0;
    let mut line_count: u64 = 0;
    let mut downstream_closed = false;

    loop {
        read_buf.clear();
        let (status, returned_buf) = req_body_rx.read(read_buf).await;
        read_buf = returned_buf;

        match status {
            StreamResult::Complete(n) => {
                if n == 0 {
                    continue;
                }
                read_calls += 1;
                bytes_received += n as u64;
                utf8_pending.extend_from_slice(&read_buf[..n]);

                match str::from_utf8(&utf8_pending) {
                    Ok(valid) => {
                        line_buf.push_str(valid);
                        utf8_pending.clear();
                    }
                    Err(err) => {
                        let valid_up_to = err.valid_up_to();
                        if valid_up_to > 0 {
                            let valid = str::from_utf8(&utf8_pending[..valid_up_to])
                                .expect("prefix up to valid_up_to must be valid UTF-8");
                            line_buf.push_str(valid);
                        }
                        if err.error_len().is_some() {
                            drop(req_body_rx);
                            let _ = req_res_tx.write(Err(ErrorCode::HttpRequestDenied)).await;
                            return Err(FrameError::InvalidUtf8(
                                "invalid UTF-8 byte sequence in request body",
                            ));
                        }
                        // Incomplete multi-byte UTF-8 sequence split across chunk boundary:
                        // keep the trailing 1..3 bytes in utf8_pending until the next read.
                        utf8_pending.drain(..valid_up_to);
                    }
                }

                let mut out_batch = Vec::new();
                while let Some(newline_idx) = line_buf.find('\n') {
                    let line: String = line_buf.drain(..=newline_idx).collect();
                    let raw_line = &line[..line.len() - 1];
                    line_count += 1;
                    out_batch.extend_from_slice(
                        format_line(line_count, raw_line, read_calls).as_bytes(),
                    );
                }

                if !out_batch.is_empty() {
                    let batch_len = out_batch.len() as u64;
                    let remaining = resp_body_tx.write_all(out_batch).await;
                    if !remaining.is_empty() {
                        bytes_sent += batch_len - remaining.len() as u64;
                        downstream_closed = true;
                        break;
                    }
                    bytes_sent += batch_len;
                }
            }
            StreamResult::Dropped => break,
            StreamResult::Cancelled => break,
        }
    }

    if downstream_closed {
        drop(req_body_rx);
        let _ = req_trailers_rx.await;
        let _ = req_res_tx.write(Ok(())).await;
        return validate_and_build_trailers(
            None,
            line_count,
            read_calls,
            bytes_received,
            bytes_sent,
        );
    }

    if !utf8_pending.is_empty() {
        let _ = req_trailers_rx.await;
        let _ = req_res_tx.write(Err(ErrorCode::HttpRequestDenied)).await;
        return Err(FrameError::InvalidUtf8(
            "truncated multi-byte UTF-8 sequence at end of request body",
        ));
    }

    if !line_buf.is_empty() {
        line_count += 1;
        let out = format_line(line_count, &line_buf, read_calls).into_bytes();
        let out_len = out.len() as u64;
        let remaining = resp_body_tx.write_all(out).await;
        bytes_sent += out_len - remaining.len() as u64;
    }

    // Explicitly drop the response writer before awaiting request trailers if we want,
    // or drop it right after validation. Either way, drop(resp_body_tx) MUST happen
    // before writing resp_trailers_tx to avoid rendezvous deadlock on the host.
    drop(resp_body_tx);

    let req_trailers = match req_trailers_rx.await {
        Ok(maybe_trailers) => maybe_trailers,
        Err(code) => {
            let _ = req_res_tx.write(Err(code.clone())).await;
            return Err(FrameError::Upstream(code));
        }
    };

    let resp_trailers = validate_and_build_trailers(
        req_trailers,
        line_count,
        read_calls,
        bytes_received,
        bytes_sent,
    );

    match &resp_trailers {
        Ok(_) => {
            let _ = req_res_tx.write(Ok(())).await;
        }
        Err(_) => {
            let _ = req_res_tx.write(Err(ErrorCode::HttpRequestDenied)).await;
        }
    }

    resp_trailers
}

impl Guest for Component {
    async fn handle(request: Request) -> Result<Response, ErrorCode> {
        if !matches!(request.get_method(), Method::Post) {
            return Err(ErrorCode::HttpRequestMethodInvalid);
        }

        if request.get_path_with_query().as_deref() == Some("/reject") {
            return Err(ErrorCode::HttpRequestDenied);
        }

        let resp_headers = Headers::from_list(&[
            (
                "content-type".to_string(),
                b"text/plain; charset=utf-8".to_vec(),
            ),
            (
                "x-stream-mode".to_string(),
                b"incremental-utf8-line-framer".to_vec(),
            ),
        ])
        .map_err(|_| ErrorCode::InternalError(Some("failed to build headers".to_string())))?;

        let (resp_body_tx, resp_body_rx) = wit_stream::new();
        let (resp_trailers_tx, resp_trailers_rx) = wit_future::new(|| Ok(None));
        let (response, _resp_tx_future) =
            Response::new(resp_headers, Some(resp_body_rx), resp_trailers_rx);
        response
            .set_status_code(200)
            .map_err(|_| ErrorCode::InternalError(Some("failed to set status code".to_string())))?;

        let (req_res_tx, req_res_rx) = wit_future::new(|| Ok(()));
        let (req_body_rx, req_trailers_rx) = Request::consume_body(request, req_res_rx);

        wit_bindgen::spawn_local(async move {
            let result =
                process_streaming_body(req_body_rx, req_trailers_rx, req_res_tx, resp_body_tx)
                    .await;

            match result {
                Ok(trailers) => {
                    let _ = resp_trailers_tx.write(Ok(Some(trailers))).await;
                }
                Err(err) => {
                    let _ = resp_trailers_tx.write(Err(err.into_error_code())).await;
                }
            }
        });

        Ok(response)
    }
}

export!(Component);
