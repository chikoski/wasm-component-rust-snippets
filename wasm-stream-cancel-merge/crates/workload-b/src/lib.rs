//! DJB2 チェックサム計算を行う 2 つ目のベンチマーク対象ワークロードです。

use std::hint::black_box;
use std::sync::Mutex;

wit_bindgen::generate!({
    path: "../../wit",
    world: "bench-workload",
});

use exports::wasm_stream::bench_cancel_merge::workload::Guest;
use wasm_stream::bench_cancel_merge::types::{FaultMode, Phase, RunError};

static BUFFER: Mutex<Vec<u8>> = Mutex::new(Vec::new());
static FAULT_MODE: Mutex<FaultMode> = Mutex::new(FaultMode::None);

struct Component;

impl Guest for Component {
    fn name() -> String {
        "djb2-4kb".to_string()
    }

    fn setup(fault: FaultMode) -> Result<(), String> {
        *FAULT_MODE.lock().unwrap() = fault;

        let mut buf = BUFFER.lock().unwrap();
        buf.clear();

        if matches!(fault, FaultMode::FailSetup) {
            return Err("workload-b failed to allocate input buffer".to_string());
        }

        buf.extend((0..4096).map(|i| ((i * 19 + 7) & 0xff) as u8));
        Ok(())
    }

    fn run(phase: Phase, iteration: u64) -> Result<(), RunError> {
        let fault = *FAULT_MODE.lock().unwrap();

        if matches!(fault, FaultMode::FatalMidStream)
            && matches!(phase, Phase::Execution)
            && iteration == 2
        {
            return Err(RunError::Fatal(
                "workload-b unrecoverable state at execution iter 2".to_string(),
            ));
        }

        let buf = BUFFER.lock().unwrap();
        let mut hash: u64 = 5381;
        for &byte in buf.iter() {
            hash = hash.wrapping_mul(33).wrapping_add(byte as u64);
        }
        black_box(hash);
        Ok(())
    }

    fn teardown() -> Result<(), String> {
        let mut buf = BUFFER.lock().unwrap();
        buf.clear();

        let fault = *FAULT_MODE.lock().unwrap();
        if matches!(fault, FaultMode::FailTeardown) {
            return Err("workload-b failed to flush artifacts during teardown".to_string());
        }
        Ok(())
    }
}

export!(Component);
