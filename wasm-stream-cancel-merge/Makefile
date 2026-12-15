# WASI 0.3 ストリームのキャンセル・タイムアウト・ファンイン合流検証用 Makefile です。
TARGET := wasm32-wasip3
RELEASE_DIR := target/$(TARGET)/release
DIST_DIR := dist
HOST_DIR := host
JCO := ./node_modules/.bin/jco
NODE_FLAGS := --experimental-wasm-jspi

.PHONY: all build compose transpile run clean

# ビルドからホスト実行までの一連の工程を順番に実行します。
all: build compose transpile run

# Rust ゲストの各コンポーネントを wasm32-wasip3 でビルドし、コンポーネント形式を検証します。
build:
	cargo build --target $(TARGET) --release
	mkdir -p $(DIST_DIR)
	cp $(RELEASE_DIR)/bench_workload_a.wasm $(DIST_DIR)/bench-workload-a.wasm
	cp $(RELEASE_DIR)/bench_workload_b.wasm $(DIST_DIR)/bench-workload-b.wasm
	cp $(RELEASE_DIR)/bench_runner_a.wasm $(DIST_DIR)/bench-runner-a.wasm
	cp $(RELEASE_DIR)/bench_runner_b.wasm $(DIST_DIR)/bench-runner-b.wasm
	cp $(RELEASE_DIR)/bench_merger.wasm $(DIST_DIR)/bench-merger.wasm
	wasm-tools validate --features all $(DIST_DIR)/bench-workload-a.wasm
	wasm-tools validate --features all $(DIST_DIR)/bench-workload-b.wasm
	wasm-tools validate --features all $(DIST_DIR)/bench-runner-a.wasm
	wasm-tools validate --features all $(DIST_DIR)/bench-runner-b.wasm
	wasm-tools validate --features all $(DIST_DIR)/bench-merger.wasm

# wac plug で workload・runner・merger を段階的に合成して 1 つのコンポーネントを生成します。
compose: build
	wac plug --plug $(DIST_DIR)/bench-workload-a.wasm $(DIST_DIR)/bench-runner-a.wasm -o $(DIST_DIR)/bench-runner-a-composed.wasm
	wac plug --plug $(DIST_DIR)/bench-workload-b.wasm $(DIST_DIR)/bench-runner-b.wasm -o $(DIST_DIR)/bench-runner-b-composed.wasm
	wac plug --plug $(DIST_DIR)/bench-runner-a-composed.wasm --plug $(DIST_DIR)/bench-runner-b-composed.wasm $(DIST_DIR)/bench-merger.wasm -o $(DIST_DIR)/bench-pipeline.wasm
	wasm-tools validate --features all $(DIST_DIR)/bench-pipeline.wasm

# 合成済みコンポーネントを jco で JSPI 有効の JS モジュールへトランスパイルします。
transpile: compose
	@if [ ! -x "$(HOST_DIR)/node_modules/.bin/jco" ]; then \
		echo "jco not found in $(HOST_DIR)/node_modules. Run 'cd $(HOST_DIR) && npm install' first."; \
		exit 1; \
	fi
	rm -rf $(HOST_DIR)/generated
	cd $(HOST_DIR) && $(JCO) transpile ../$(DIST_DIR)/bench-pipeline.wasm -o generated --async-mode jspi

# Node.js 上の JS ホストから全シナリオを実行します。
run:
	cd $(HOST_DIR) && node $(NODE_FLAGS) index.js

# ビルド成果物とトランスパイル生成物を削除します。
clean:
	rm -rf $(DIST_DIR) $(HOST_DIR)/generated
