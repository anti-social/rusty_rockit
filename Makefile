.PHONY: examples goke-examples host host-test

# Rockchip RV1103/RV1106 (Rockit), linked with the Rockchip uClibc toolchain
examples:
	cross build --target armv7-unknown-linux-gnueabihf --release --features aiq --examples

# Goke GK7205V200/V300 (OpenIPC): musl, linked against the vendor libraries
goke-examples:
	cross build --target armv7-unknown-linux-musleabi --release -p goke-sys --examples
	cross build --target armv7-unknown-linux-musleabi --release --features openipc --examples

# Build and test on a non-ARM host: Rockit against the fake library, Goke
# without linking (only the unit tests that don't call into the MPI)
host:
	cargo build --features aiq --examples

host-test:
	cargo test --workspace --features rusty-rockit/aiq
	cargo test -p rusty-rockit --features openipc --lib
