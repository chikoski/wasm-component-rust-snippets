//! 2 つ目のワークロードを実行するランナーコンポーネントです。

wit_bindgen::generate!({
    path: "../../wit",
    world: "bench-runner-b",
    generate_all,
});

bench_runner_core::define_runner_adapter!("bench-runner-b", runner_b);
