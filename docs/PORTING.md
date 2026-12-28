# 向 Nexus 添加架构

当前平台合同假定 64 位、小端、4 KiB 页、单核、内核 RAM 恒等映射，以及可由 CPU 地址直接访问的设备。用户地址窗口是 2 MiB 对齐的连续虚拟区，背后的物理页可以离散。移植到 32 位、大端、非恒等映射或非一致性 DMA 平台时，需要相应修改 ABI、页框地址换算或缓存维护。

## 增加平台

1. 在 [Makefile](../Makefile) 中加入 Rust target 与镜像转换规则，在 [scripts/qemu.py](../scripts/qemu.py) 加入机器定义。为该目标提供可用的 core、compiler_builtins 和链接器。
2. 新建 `kernel/link/<arch>.ld` 与 `kernel/src/arch/<arch>.rs`。启动汇编可以放在同名子目录，使用 global_asm! 引入。在 [arch/mod.rs](../kernel/src/arch/mod.rs) 通过 cfg 选择新平台和磁盘实现。共享内核不按架构分派。
3. 启动代码需要停驻其余 CPU，建立可写栈，清零 BSS，设置合适的特权级，关中断后以 C 调用约定进入 `kmain`。链接脚本应验证镜像、页池和内核栈均在 RAM 内。启动后内核代码只读可执行，数据可写且不可执行。
4. 实现以下符号。现有后端使用编译期模块选择，Context 是每个平台自己的寄存器布局。具体保存和恢复序列可参考 [RISC-V 陷入代码](../kernel/src/arch/riscv64/trap.S)。

| 符号 | 约定 |
| --- | --- |
| `ELF_MACHINE: usize` | 目标 ELF e_machine |
| `Context: Copy + Clone` | 包含恢复用户任务所需的寄存器。汇编字段必须使用明确布局 |
| `Context::empty() -> Self` | const 函数，用于初始化未占用的进程槽。尽量全零以便放入 BSS |
| `Context::new(entry, sp, argc, argv) -> Self` | 参数均为 usize。设置用户权限、初始栈和 C ABI 的前两个参数。sp 由内核按 16 对齐，x86_64 后端额外保留返回地址位置 |
| `Context::set_ret(&mut self, value: isize)` | 写用户返回寄存器 |
| `init()` | 建立内核映射、异常向量、串口和约 100 Hz 的用户态抢占时钟 |
| `run(&mut Context, &[usize; 512], &[u8; 512]) -> Trap` | 两个数组按虚拟页号给出物理页首地址与权限。位 0、1、2 分别表示 R、W、X，0 表示未映射。切换映射后刷新 TLB，必要时同步指令缓存 |
| `millis() -> usize`、`idle()` | 单调毫秒计数，以及等待时钟或设备唤醒。无就绪进程时仍需定期返回，供调度循环检查串口和睡眠截止值 |
| `putchar(u8)`、`getchar() -> Option<u8>`、`shutdown() -> !` | 原始串口字节输出、非阻塞输入和关机 |
| `disk::init()`、`disk::transfer(usize, &mut [u8; 512], bool) -> bool` | 单个扇区的同步读写，最后一个参数为 true 表示写。重用 VirtIO MMIO 时提供 BUS 三元组，即基址、步长和插槽数 |

5. `run` 进入最低特权级。异常入口先保存用户寄存器，切回内核栈和内核寄存器，再返回 `Trap::Syscall(调用号, 六个参数)`、`Trap::Timer` 或 `Trap::Fault(原因, 地址)`。系统调用的保存 PC 应指向下一条指令。定时中断要完成确认和重新装载。内核自身异常应报告现场并停止。不要让内核在活跃的 Rust 借用期间重入调度器。
6. 在 [用户 ABI 入口](../user/src/arch.rs) 添加陷入指令，在 [用户态测试](../user/src/tests.rs) 为 protection 用例添加一次真实越界读取。若 ABI 兼容则复用 user/link.ld 与所有命令。

| 平台 | 陷入 | 编号 | 前三个参数 | 返回 |
| --- | --- | --- | --- | --- |
| RISC-V | ecall | a7 | a0、a1、a2 | a0 |
| x86_64 | int 0x80 | rax | rdi、rsi、rdx | rax |
| AArch64 | svc 0 | x8 | x0、x1、x2 | x0 |

7. 将新架构加到 `test-all` 和打包列表。先验证启动、控制台和磁盘，再运行 `make test ARCH=<arch>`。特别关注死循环子进程是否被抢占、只读页写入是否被拒绝、跨页数据复制、孤儿回收、关机和日志重放。

## 增加独立用户程序

以 [pingpong.rs](../user/src/pingpong.rs) 为模板，链接 nexus_user 用户库，以 `_start` 为入口，通过 `exit` 返回。将二进制目标加入 user/Cargo.toml，在 Makefile 的 user 目标按同样规则生成剥离调试信息的 ELF。最后在 Kernel::start 挂载文件系统后调用 `self.fs.install` 嵌入该程序。使用独立 ELF 时命令名由安装路径决定，复制文件后仍能以任意名称启动。修改多调用程序时，入口分派在 user/src/main.rs 与 tools.rs，新命令的初始硬链接列表在 fs.rs 的 COMMANDS，已格式化盘需要另行迁移新增的命令名。

## 调试

`target/<arch>/kernel.elf` 保留调试符号。可在 scripts/qemu.py 的 command 函数返回前追加 `args += ['-S', '-gdb', 'tcp:127.0.0.1:1234']`，然后用匹配目标的 GDB 加载对应 ELF，连接 `target remote 127.0.0.1:1234`，在 `kmain` 设置断点。RISC-V 启动直接加载 ELF，x86_64 的 kernel.img 是包含长模式代码的 ELF32 Multiboot 容器，AArch64 则使用原始镜像。
