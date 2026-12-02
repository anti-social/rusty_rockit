.PHONY: examples goke-examples host host-test
examples:
	cross build --target armv7-unknown-linux-gnueabihf --release --examples

# Goke GK7205V200/V300 (OpenIPC): musl, linked against the vendor libraries
goke-examples:
	cross build --target armv7-unknown-linux-musleabi --release -p goke-sys --examples
	cross build --target armv7-unknown-linux-musleabi --release --no-default-features --features goke,openipc --examples

# Build and test on a non-ARM host against the fake Rockit library
host:
	cargo build --examples

host-test:
	cargo test --workspace
