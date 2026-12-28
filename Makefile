ARCH ?= riscv64
ifeq ($(ARCH),arm64)
override ARCH := aarch64
endif
TARGET_riscv64 = riscv64gc-unknown-none-elf
TARGET_x86_64 = x86_64-unknown-none
TARGET_aarch64 = aarch64-unknown-none-softfloat
TARGET = $(TARGET_$(ARCH))
ifeq ($(TARGET),)
$(error ARCH must be riscv64, x86_64 or aarch64)
endif
OUT = target/$(ARCH)
BIN = target/$(TARGET)/release
OBJCOPY ?= llvm-objcopy
# Prefer prebuilt targets. A toolchain with rust-src also works without the target.
TOOLCHAIN ?= +1.85.1
SYSROOT = $(shell rustc $(TOOLCHAIN) --print sysroot)
ifeq ($(wildcard $(SYSROOT)/lib/rustlib/$(TARGET)/lib/libcore-*.rlib),)
BUILD_STD ?= -Zbuild-std=core,compiler_builtins -Zbuild-std-features=compiler-builtins-mem
endif
CARGO = $(if $(BUILD_STD),RUSTC_BOOTSTRAP=1) cargo $(TOOLCHAIN) rustc $(BUILD_STD) --target $(TARGET) --release
FLAGS = -C relocation-model=static -C link-arg=-z -C link-arg=max-page-size=4096
ifeq ($(ARCH),riscv64)
FLAGS += -C link-arg=--no-relax
endif
.PHONY: all build user run test test-all clean reset
all: build
user:
	mkdir -p $(OUT)
	$(CARGO) -p nexus-user --bin nexus-user -- $(FLAGS) -C link-arg=-Tuser/link.ld
	$(OBJCOPY) --strip-all $(BIN)/nexus-user $(OUT)/init.elf
	$(CARGO) -p nexus-user --bin pingpong -- $(FLAGS) -C link-arg=-Tuser/link.ld
	$(OBJCOPY) --strip-all $(BIN)/pingpong $(OUT)/pingpong.elf
build: user
	NEXUS_APPS="$(abspath $(OUT))" $(CARGO) -p nexus-kernel -- $(FLAGS) -C link-arg=-Tkernel/link/$(ARCH).ld
	cp $(BIN)/nexus-kernel $(OUT)/kernel.elf
ifeq ($(ARCH),x86_64)
	$(OBJCOPY) -O elf32-i386 $(OUT)/kernel.elf $(OUT)/kernel.img
else ifeq ($(ARCH),aarch64)
	$(OBJCOPY) -O binary $(OUT)/kernel.elf $(OUT)/kernel.img
else
	cp $(OUT)/kernel.elf $(OUT)/kernel.img
endif
run: build
	python3 scripts/qemu.py $(ARCH)
test: build
	python3 scripts/qemu.py $(ARCH) --test
test-all: test-host
	@for arch in riscv64 x86_64 aarch64; do $(MAKE) test ARCH=$$arch || exit 1; done
reset:
	rm -f disks/$(ARCH).img
clean:
	cargo clean

.PHONY: test-host
test-host:
	mkdir -p target
	rustc $(TOOLCHAIN) --edition=2021 -O --test tests/storage.rs -o target/storage-tests
	RUST_MIN_STACK=16777216 target/storage-tests

.PHONY: package
package: test-all
	python3 scripts/package.py
