# WASI 0.3 ストリーム学習用ベンチマークのビルド、合成、トランスパイル、実行を管理する Makefile です。
TARGET := wasm32-wasip3
RELEASE_DIR := target/$(TARGET)/release
DIST_DIR := dist
HOST_DIR := host
JCO := ./node_modules/.bin/jco
NODE_FLAGS := --experimental-wasm-jspi

.PHONY: all build compose transpile run clean

# ビルドからベンチマーク実行までの一連の工程を順番に実行します。
all: build compose transpile run

# Rust ゲストの 3 コンポーネントを wasm32-wasip3 でビルドし、コンポーネント形式を検証します。
build:
	cargo build --target $(TARGET) --release
	mkdir -p $(DIST_DIR)
	cp $(RELEASE_DIR)/bench_workload.wasm $(DIST_DIR)/bench-workload.wasm
	cp $(RELEASE_DIR)/bench_runner.wasm $(DIST_DIR)/bench-runner.wasm
	cp $(RELEASE_DIR)/bench_mapper.wasm $(DIST_DIR)/bench-mapper.wasm
	wasm-tools validate --features all $(DIST_DIR)/bench-workload.wasm
	wasm-tools validate --features all $(DIST_DIR)/bench-runner.wasm
	wasm-tools validate --features all $(DIST_DIR)/bench-mapper.wasm

# wac plug で 3 つのコンポーネントを段階的に合成して 1 つのパイプラインコンポーネントを生成します。
compose: build
	wac plug --plug $(DIST_DIR)/bench-workload.wasm $(DIST_DIR)/bench-runner.wasm -o $(DIST_DIR)/bench-runner-composed.wasm
	wac plug --plug $(DIST_DIR)/bench-runner-composed.wasm $(DIST_DIR)/bench-mapper.wasm -o $(DIST_DIR)/bench-pipeline.wasm
	wasm-tools validate --features all $(DIST_DIR)/bench-pipeline.wasm

# 合成済みコンポーネントを jco で JSPI 有効の JS モジュールへトランスパイルします。
transpile: compose
	@if [ ! -x "$(HOST_DIR)/node_modules/.bin/jco" ]; then \
		echo "jco not found in $(HOST_DIR)/node_modules. Run 'cd $(HOST_DIR) && npm install' first."; \
		exit 1; \
	fi
	rm -rf $(HOST_DIR)/generated
	cd $(HOST_DIR) && $(JCO) transpile ../$(DIST_DIR)/bench-pipeline.wasm -o generated --async-mode jspi

# Node.js 上の JS ホストからベンチマークを実行します。
run:
	cd $(HOST_DIR) && node $(NODE_FLAGS) index.js

# ビルド成果物とトランスパイル生成物を削除します。
clean:
	rm -rf $(DIST_DIR) $(HOST_DIR)/generated
