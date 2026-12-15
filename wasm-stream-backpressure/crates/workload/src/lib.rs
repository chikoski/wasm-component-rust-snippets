//! ベンチマーク対象の処理と入力リソースを管理するゲストコンポーネントです。
//! 同期関数内での eprintln! は jco 等でトラップの原因になるため、メモリ操作のみを行います。

use std::hint::black_box;
use std::sync::Mutex;

wit_bindgen::generate!({
    path: "../../wit",
    world: "bench-workload",
});

static BUFFER: Mutex<Vec<u8>> = Mutex::new(Vec::new());

struct Component;

impl exports::wasm_stream::bench_backpressure::workload::Guest for Component {
    fn name() -> String {
        "fnv1a-4kb".to_string()
    }

    fn setup() {
        let mut buf = BUFFER.lock().unwrap();
        buf.clear();
        buf.extend((0..4096).map(|i| ((i * 31 + 17) & 0xff) as u8));
    }

    fn run() {
        let buf = BUFFER.lock().unwrap();
        let mut hash: u64 = 0xcbf29ce484222325;
        for &byte in buf.iter() {
            hash ^= byte as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
        black_box(hash);
    }

    fn teardown() {
        let mut buf = BUFFER.lock().unwrap();
        buf.clear();
    }
}

export!(Component);
