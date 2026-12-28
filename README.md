# Nexus

Nexus 是按 xv6 的进程、文件和系统调用模型重新实现的 Rust 教学内核。在 QEMU 上，三种架构运行同一套调度器、内存管理器、文件系统、用户态 Shell 和测试。内核与用户程序均使用 `#![no_std]`，不需要宿主 Linux 的系统调用或 C 运行库。

| ARCH | QEMU 机器 | 启动与用户态 | 时钟与磁盘 |
| --- | --- | --- | --- |
| `riscv64` | virt | M 模式启动，S 模式内核，U 模式程序，Sv39 | CLINT、VirtIO MMIO |
| `x86_64` | pc / qemu64 | Multiboot 1 进入保护模式，切换长模式，Ring 3 程序 | PIT、TSC、ATA PIO |
| `aarch64` 或 `arm64` | virt / Cortex-A57 | EL1 内核，EL0 程序，4 KiB 页表 | GICv2、虚拟定时器、VirtIO MMIO |

## 直接运行预编译版

在 Linux 上安装 Python 3.9+ 和所选架构的 QEMU 系统模拟器。解压发布包，进入 Nexus 目录，任选一条命令。预编译版不需要安装 Rust。

```sh
python3 scripts/qemu.py riscv64
python3 scripts/qemu.py x86_64
python3 scripts/qemu.py aarch64
```

脚本查找 `qemu-system-<arch>`。也可设置 `QEMU=/absolute/path/to/qemu-system-aarch64` 指定模拟器。每台机器使用单核、128 MiB RAM 和串口终端。看到 `nexus$ ` 后，可以逐行尝试以下命令。

```sh
help
ls /
cat README
pingpong
mkdir /tmp/demo
cd /tmp/demo
echo "hello from Nexus" > msg
cat < msg | grep Nexus | wc
yes x | head -n 5
sleep 5000 & ps
usertests
shutdown
```

`pingpong` 是独立的 ELF 程序，父子进程通过两个管道交换字节。`usertests` 会故意让一个子进程访问 `0x20200000`，日志中的 `user fault` 是预期结果，最终应看到 `ALL TESTS PASSED`。输入 `exit` 或在空行按 Ctrl-D 会让 PID 1 重启 Shell。用 `shutdown` 关闭模拟器。

首次运行会在 `disks/<arch>.img` 自动创建并格式化 8 MiB 虚拟盘。再次启动后用 `cat /tmp/demo/msg` 检查内容。每种架构独立持久化。`make clean` 保留交互磁盘。**仅当需要清空该架构的数据时**执行 `make reset ARCH=riscv64`。

## 从源码构建

需要 GNU Make、rustup、LLVM 的 `llvm-objcopy` 和相应 QEMU。使用 Debian 或 Ubuntu 时可安装以下主机软件。

```sh
sudo apt install make python3 llvm qemu-system-misc qemu-system-x86 qemu-system-arm
rustup toolchain install 1.85.1 --profile minimal --component rust-src
rustup target add --toolchain 1.85.1 riscv64gc-unknown-none-elf x86_64-unknown-none aarch64-unknown-none-softfloat
make run ARCH=riscv64
make run ARCH=x86_64
make run ARCH=arm64
```

Makefile 优先使用已安装的目标库。若目标库缺失，则使用 `rust-src`，仅为对应的 Cargo 构建进程设置 `RUSTC_BOOTSTRAP=1` 并用 `-Zbuild-std` 编译 core 和 compiler_builtins。这条备用路径首次构建可能要下载工具链依赖。项目自身没有第三方 Rust 依赖。也可在安装对应 target 后使用 `make run TOOLCHAIN=+stable BUILD_STD= ARCH=riscv64`。若 LLVM 工具带有版本后缀，传入 `OBJCOPY=llvm-objcopy-18` 等本机命令。

| 命令 | 作用 |
| --- | --- |
| `make` | 默认构建 RISC-V。用 `ARCH=` 切换后端 |
| `make build ARCH=x86_64` | 生成 `target/x86_64/{kernel.elf,kernel.img,init.elf,pingpong.elf}` |
| `make test-host` | 在主机对实际文件系统实现进行故障注入测试 |
| `make test ARCH=arm64` | 构建并在该架构上完成三次启动，检查串口输出和退出状态 |
| `make test-all` | 主机测试和三种架构的全部回归 |
| `make package` | 测试通过后打包源码、文档和镜像至 `dist/` |

只测试预编译版可运行 `python3 scripts/qemu.py riscv64 --test`。自动测试使用独立的 `target/<arch>/test.img`，每次重建，不写交互磁盘。

## 阅读源码

1. 从 [架构入口](kernel/src/arch/mod.rs) 选择平台，跟踪启动汇编到 [kmain](kernel/src/main.rs)，再看 [Kernel::start](kernel/src/proc.rs) 如何启动 PID 1。
2. [vm.rs](kernel/src/vm.rs) 分配物理页、验证 ELF64 和用户指针。[proc.rs](kernel/src/proc.rs) 完成陷入分派、轮转、阻塞重试、退出、孤儿收养及回收。
3. [file.rs](kernel/src/file.rs) 处理描述符、共享偏移、管道和终端。[fs.rs](kernel/src/fs.rs) 维护 inode、目录、块位图与写前日志。
4. [abi.rs](abi.rs) 为两端共享的调用号、标志和数据结构。[user/src](user/src) 包含运行库、命令、Shell 与测试。大部分命令是同一 ELF 的硬链接，按 argv[0] 分派。`pingpong` 展示如何单独编译、装载一个程序。

进一步阅读 [内核设计与 ABI](docs/DESIGN.md) 和 [移植指南](docs/PORTING.md)。

## 范围

当前目标是三种 QEMU 机型的单核教学系统。使用 Nexus 自己的磁盘格式和系统调用 ABI，不能直接挂载 xv6 的 fs.img 或运行 Linux 二进制文件。没有 SMP、网络、图形界面、动态链接或浮点和向量上下文切换。磁盘同步轮询，串口输入按行处理。没有对实体开发板做验证。
