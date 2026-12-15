//! 障害注入モードに応じて setup と teardown の成否を切り替える
//! ベンチマーク対象のワークロードコンポーネントです。

use std::hint::black_box;
use std::sync::Mutex;

wit_bindgen::generate!({
    path: "../../wit",
    world: "workload-component",
});

use exports::wasm_future::bench::workload::Guest;
use wasm_future::bench::types::{BenchError, FaultMode};

static BUFFER: Mutex<Vec<u8>> = Mutex::new(Vec::new());
static FAULT_MODE: Mutex<FaultMode> = Mutex::new(FaultMode::None);

struct Component;

impl Guest for Component {
    fn setup(fault: FaultMode) -> Result<String, BenchError> {
        *FAULT_MODE.lock().unwrap() = fault;

        let mut buf = BUFFER.lock().unwrap();
        buf.clear();

        if matches!(fault, FaultMode::FailSetup) {
            return Err(BenchError::SetupFailed(
                "failed to allocate input buffer".to_string(),
            ));
        }

        buf.extend((0..4096).map(|i| ((i * 31 + 17) & 0xff) as u8));
        Ok("fnv1a-4kb".to_string())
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

    fn teardown(fault: FaultMode) -> Result<(), BenchError> {
        let mut buf = BUFFER.lock().unwrap();
        buf.clear();

        let effective = match fault {
            FaultMode::None => *FAULT_MODE.lock().unwrap(),
            other => other,
        };
        if matches!(effective, FaultMode::FailTeardown) {
            return Err(BenchError::TeardownFailed(
                "failed to flush benchmark artifacts during teardown".to_string(),
            ));
        }
        Ok(())
    }
}

export!(Component);
