# Prerequisites

- Rust 1.100.0 or later with `wasm32-wasip3` target.
- Wasmtime 46 or later (`wasmtime-cli`).

# How to build

Just build with Cargo as the following example:

```zsh
% cargo build --target wasm32-wasip3 --release
```

# How to run

- This sample assumes that a text file exists as `./src/main.rs`.
- You need to grant fs access to the built wasm file by passing `--dir` option to wasmtime.

```zsh
% wasmtime --dir=.::/ target/wasm32-wasip3/release/wasi-cli-filesystem.wasm
```