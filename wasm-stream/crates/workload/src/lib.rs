//! ベンチマーク対象の処理と入力リソースを管理するゲストコンポーネントです。
//! 計測ループとは分離し、対象処理のライフサイクルだけを実装します。

use std::hint::black_box;
use std::sync::Mutex;

wit_bindgen::generate!({
    path: "../../wit",
    world: "bench-workload",
});

// 計測対象の入力データとして保持する共有バッファです。
// setup で確保および初期化し、teardown で解放するベンチマーク用リソースです。
static BUFFER: Mutex<Vec<u8>> = Mutex::new(Vec::new());

struct Component;

impl exports::wasm_stream::bench::workload::Guest for Component {
    // 計測結果の識別子となるベンチマーク名を返します。
    fn name() -> String {
        "fnv1a-4kb".to_string()
    }

    // 計測前に 4096 バイトの決定的な入力データを構築します。
    // 初期化コストを本計測に混ぜないため、run とは別関数として切り出しています。
    fn setup() {
        let mut buf = BUFFER.lock().unwrap();
        buf.clear();
        buf.extend((0..4096).map(|i| ((i * 31 + 17) & 0xff) as u8));
    }

    // 計測対象の本体処理を 1 回分実行します。
    // 確保済みの BUFFER に対して 64 ビット FNV-1a ハッシュを計算します。
    fn run() {
        let buf = BUFFER.lock().unwrap();
        let mut hash: u64 = 0xcbf29ce484222325;
        for &byte in buf.iter() {
            hash ^= byte as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
        // 戻り値を使わない計算がコンパイラの最適化で消去されるのを防ぎます。
        black_box(hash);
    }

    // ホスト側からのストリームクローズ検知後に呼ばれる後処理です。
    // 確保した入力リソースを解放し、解放完了を標準エラーへ記録します。
    fn teardown() {
        let mut buf = BUFFER.lock().unwrap();
        buf.clear();
        eprintln!("[workload] teardown called");
    }
}

export!(Component);
