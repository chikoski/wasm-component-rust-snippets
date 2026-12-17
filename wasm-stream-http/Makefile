# WASI 0.3 stream<u8> と wasi:http/handler@0.3.0 のビルド・トランスパイル・実行を管理する Makefile です。
TARGET := wasm32-wasip3
RELEASE_DIR := target/$(TARGET)/release
DIST_DIR := dist
HOST_DIR := host
JCO := ./node_modules/.bin/jco
NODE_FLAGS := --experimental-wasm-jspi

.PHONY: all build transpile run clean

# ビルドからホスト実行までの一連の工程を順番に実行します。
all: build transpile run

# Rust ゲストを wasm32-wasip3 でビルドし、コンポーネント形式を検証します。
build:
	cargo build --target $(TARGET) --release
	mkdir -p $(DIST_DIR)
	cp $(RELEASE_DIR)/wasm_stream_http.wasm $(DIST_DIR)/wasm-stream-http.wasm
	wasm-tools validate --features all $(DIST_DIR)/wasm-stream-http.wasm

# コンポーネントを jco で JSPI 有効の JS モジュールへトランスパイルします。
transpile: build
	@if [ ! -x "$(HOST_DIR)/node_modules/.bin/jco" ]; then \
		echo "jco not found in $(HOST_DIR)/node_modules. Run 'cd $(HOST_DIR) && npm install' first."; \
		exit 1; \
	fi
	rm -rf $(HOST_DIR)/generated
	cd $(HOST_DIR) && $(JCO) transpile ../$(DIST_DIR)/wasm-stream-http.wasm -o generated --async-mode jspi

# Node.js 上の JS ホストからストリーミング HTTP ハンドラを実行します。
run:
	cd $(HOST_DIR) && node $(NODE_FLAGS) index.js

# ビルド成果物とトランスパイル生成物を削除します。
clean:
	rm -rf $(DIST_DIR) $(HOST_DIR)/generated
