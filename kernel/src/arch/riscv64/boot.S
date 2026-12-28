# QEMU virt, -bios none. Only hart 0 owns the kernel stack and page tables.
.section .text.boot, "ax"
.global _start
_start:
    csrw mie, zero
    csrr t0, mhartid
    bnez t0, .Lpark
    csrw satp, zero
    .option push
    .option norelax
    lla gp, __global_pointer$
    .option pop
    lla sp, __stack_top
    lla t0, __bss_start
    lla t1, __bss_end
.Lclear:
    bgeu t0, t1, .Lcleared
    sd zero, 0(t0)
    addi t0, t0, 8
    j .Lclear
.Lcleared:
    # PMP admits physical accesses from S-mode. Sv39 restricts U-mode.
    li t0, -1
    csrw pmpaddr0, t0
    li t0, 15
    csrw pmpcfg0, t0
    li t0, 0xb1ff                 # Including user ecall and page faults
    csrw medeleg, t0
    li t0, 2                      # SSIP
    csrw mideleg, t0
    csrw sscratch, zero
    lla t0, rv_trap
    csrw stvec, t0
    lla t0, .Ltimer
    csrw mtvec, t0
    lla t0, .Lscratch
    csrw mscratch, t0
    li t0, 0x200bff8              # mtime
    ld t1, 0(t0)
    li t2, 100000                 # 10 MHz / 100 Hz
    add t1, t1, t2
    li t0, 0x2004000              # hart 0 mtimecmp
    sd t1, 0(t0)
    li t0, 0x82                   # MTIE | SSIE
    csrw mie, t0
    li t0, 0x800                  # MPP = S, SIE = 0
    csrw mstatus, t0
    lla t0, kmain
    csrw mepc, t0
    mret

.Lpark:
    wfi
    j .Lpark

# No stack access here. A machine timer can interrupt any instruction,
# including the register exchange between kernel and user.
.balign 4
.Ltimer:
    csrrw t0, mscratch, t0
    sd t1, 0(t0)
    sd t2, 8(t0)
    csrr t1, mcause
    bgez t1, .Lpark
    li t1, 0x200bff8
    ld t1, 0(t1)
    li t2, 100000
    add t1, t1, t2
    li t2, 0x2004000
    sd t1, 0(t2)
    csrsi mip, 2                  # S-mode acknowledges by clearing sip.SSIP
    ld t1, 0(t0)
    ld t2, 8(t0)
    csrrw t0, mscratch, t0
    mret

.section .bss
.balign 8
.Lscratch:
    .space 16
