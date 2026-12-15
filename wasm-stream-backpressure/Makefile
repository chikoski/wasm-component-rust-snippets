# WASI 0.3 ストリームのバックプレッシャ・バッチサイズ検証プロジェクト用 Makefile です。
TARGET := wasm32-wasip3
RELEASE_DIR := target/$(TARGET)/release
DIST_DIR := dist
HOST_RUST_DIR := host-rust
HOST_JS_DIR := host
JCO := ./node_modules/.bin/jco
NODE_FLAGS := --experimental-wasm-jspi

.PHONY: all build compose run transpile run-js clean

# ゲストコンポーネントのビルド、合成、Wasmtime 51 ホストでの実行を行います。
all: build compose run

# Rust ゲストの 3 コンポーネントを wasm32-wasip3 でビルドし、検証します。
build:
	cargo build --target $(TARGET) --release
	mkdir -p $(DIST_DIR)
	cp $(RELEASE_DIR)/bench_workload.wasm $(DIST_DIR)/bench-workload.wasm
	cp $(RELEASE_DIR)/bench_runner.wasm $(DIST_DIR)/bench-runner.wasm
	cp $(RELEASE_DIR)/bench_mapper.wasm $(DIST_DIR)/bench-mapper.wasm
	wasm-tools validate --features all $(DIST_DIR)/bench-workload.wasm
	wasm-tools validate --features all $(DIST_DIR)/bench-runner.wasm
	wasm-tools validate --features all $(DIST_DIR)/bench-mapper.wasm

# wac plug で 3 つのコンポーネントを合成して 1 つのパイプラインコンポーネントを生成します。
compose: build
	wac plug --plug $(DIST_DIR)/bench-workload.wasm $(DIST_DIR)/bench-runner.wasm -o $(DIST_DIR)/bench-runner-composed.wasm
	wac plug --plug $(DIST_DIR)/bench-runner-composed.wasm $(DIST_DIR)/bench-mapper.wasm -o $(DIST_DIR)/bench-pipeline.wasm
	wasm-tools validate --features all $(DIST_DIR)/bench-pipeline.wasm

# Wasmtime 51 の Rust ホストを実行します。
run: compose
	cd $(HOST_RUST_DIR) && cargo run --release

# 同じ bench-pipeline.wasm を jco で JS モジュールへトランスパイルします。
transpile: compose
	@if [ ! -x "$(HOST_JS_DIR)/node_modules/.bin/jco" ]; then \
		echo "jco not found in $(HOST_JS_DIR)/node_modules. Run 'cd $(HOST_JS_DIR) && npm install' first."; \
		exit 1; \
	fi
	rm -rf $(HOST_JS_DIR)/generated
	cd $(HOST_JS_DIR) && $(JCO) transpile ../$(DIST_DIR)/bench-pipeline.wasm -o generated --async-mode jspi

# Node.js 上の JS ホストから同じコンポーネントを実行します。
run-js:
	cd $(HOST_JS_DIR) && node $(NODE_FLAGS) index.js

# ビルド成果物と生成物を削除します。
clean:
	rm -rf $(DIST_DIR) $(HOST_JS_DIR)/generated
