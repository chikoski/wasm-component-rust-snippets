wit_bindgen::generate!({
    world: "wasi:http/service@0.3.0",
    generate_all,
});

use crate::exports::wasi::http::handler::Guest;
use crate::wasi::http::types::{ErrorCode, Headers, Request, Response};

struct Component;

impl Guest for Component {
    async fn handle(_request: Request) -> Result<Response, ErrorCode> {
        let headers =
            Headers::from_list(&[("Content-Type".to_string(), b"text/html".to_vec())]).unwrap();

        let (mut body_tx, body_rx) = wit_stream::new();
        let (trailers_tx, trailers_rx) = wit_future::new(|| Ok(None));
        let (response, _future_result) = Response::new(headers, Some(body_rx), trailers_rx);
        response.set_status_code(200).unwrap();
        drop(trailers_tx);

        wit_bindgen::spawn_local(async move {
            let remaining = body_tx.write_all(b"Hello, world!".to_vec()).await;
            assert!(remaining.is_empty());
        });

        Ok(response)
    }
}

export!(Component);
