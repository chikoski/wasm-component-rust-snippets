//! 任意に分割・結合されたバイト列ストリームを行単位へフレーミングするステージ 1 コンポーネントです。

wit_bindgen::generate!({
    path: "../../wit",
    world: "line-framer",
});

use exports::wasm_stream::bidirectional::framer::Guest;
use wasm_stream::bidirectional::types::{FramedLine, PipelineError};
use wit_bindgen::StreamResult;

struct Component;

/// 改行を除いた 1 行分のバイト列を UTF-8 テキストへ変換し、空行は None として除外します。
fn decode_line(mut bytes: Vec<u8>, line_number: u64) -> Result<Option<FramedLine>, PipelineError> {
    if bytes.last() == Some(&b'\r') {
        bytes.pop();
    }

    let text = String::from_utf8(bytes).map_err(|err| {
        PipelineError::InvalidUtf8(format!(
            "line {line_number}: invalid UTF-8 sequence at byte {}",
            err.utf8_error().valid_up_to()
        ))
    })?;

    if text.trim().is_empty() {
        return Ok(None);
    }

    Ok(Some(FramedLine { line_number, text }))
}

impl Guest for Component {
    /// stream<u8> をバックグラウンドタスクで読み取り、改行ごとに FramedLine を送出します。
    async fn frame_lines(
        mut input: wit_bindgen::StreamReader<u8>,
    ) -> (
        wit_bindgen::StreamReader<FramedLine>,
        wit_bindgen::FutureReader<Result<u64, PipelineError>>,
    ) {
        let (mut line_tx, line_rx) = wit_stream::new();
        let (done_tx, done_rx) = wit_future::new(|| Ok(0));

        wit_bindgen::spawn_local(async move {
            let outcome: Result<u64, PipelineError> = async {
                let mut pending: Vec<u8> = Vec::new();
                let mut line_number: u64 = 0;

                loop {
                    let (status, chunk) = input.read(Vec::with_capacity(64)).await;
                    pending.extend_from_slice(&chunk);

                    while let Some(pos) = pending.iter().position(|&b| b == b'\n') {
                        let mut raw: Vec<u8> = pending.drain(..=pos).collect();
                        raw.pop();
                        line_number += 1;

                        if let Some(framed) = decode_line(raw, line_number)? {
                            if line_tx.write_one(framed).await.is_some() {
                                eprintln!(
                                    "[line-framer] downstream closed at line {line_number}, dropping upstream byte stream"
                                );
                                return Ok(line_number);
                            }
                        }
                    }

                    if matches!(status, StreamResult::Dropped) {
                        if !pending.is_empty() {
                            line_number += 1;
                            if let Some(framed) =
                                decode_line(core::mem::take(&mut pending), line_number)?
                            {
                                if line_tx.write_one(framed).await.is_some() {
                                    eprintln!(
                                        "[line-framer] downstream closed at EOF line {line_number}, dropping upstream byte stream"
                                    );
                                }
                            }
                        }
                        break;
                    }
                }

                Ok(line_number)
            }
            .await;

            // ランデブー転送でのデッドロックを防ぐため、完了 future へ書き込む前に
            // 下流への書き込み端と上流の読み取り端を明示的に破棄します。
            drop(line_tx);
            drop(input);
            let _ = done_tx.write(outcome).await;
        });

        (line_rx, done_rx)
    }
}

export!(Component);
