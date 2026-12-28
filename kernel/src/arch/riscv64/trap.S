.section .text
.global rv_enter
rv_enter:
    # Save the kernel's callee-saved registers on its own stack.
    addi sp, sp, -128
    sd ra, 0(sp)
    sd gp, 8(sp)
    sd tp, 16(sp)
    sd s0, 24(sp)
    sd s1, 32(sp)
    .irp n,18,19,20,21,22,23,24,25,26,27
    sd x\n, (\n - 13)*8(sp)
    .endr

    # Context.x[0] is free, since user x0 is hardwired to zero.
    mv t6, a0
    sd sp, 0(t6)
    ld t0, 256(t6)
    csrw sepc, t0
    li t0, 0x20                  # SPIE = 1, SPP = U, FS = Off
    csrw sstatus, t0
    csrw sscratch, t6
    .irp n,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30
    ld x\n, (\n * 8)(t6)
    .endr
    ld t6, 248(t6)
    sret

.balign 4
.global rv_trap
rv_trap:
    csrrw t6, sscratch, t6
    beqz t6, .Lkernel_fault
    .irp n,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30
    sd x\n, (\n * 8)(t6)
    .endr
    csrrw t0, sscratch, zero
    sd t0, 248(t6)
    csrr t0, sepc
    sd t0, 256(t6)
    ld sp, 0(t6)
    .option push
    .option arch, +a
    sc.d zero, zero, (t6)        # Cancel any user LR/SC reservation.
    .option pop
    sd zero, 0(t6)

    ld ra, 0(sp)
    ld gp, 8(sp)
    ld tp, 16(sp)
    ld s0, 24(sp)
    ld s1, 32(sp)
    .irp n,18,19,20,21,22,23,24,25,26,27
    ld x\n, (\n - 13)*8(sp)
    .endr
    addi sp, sp, 128
    csrr a0, scause
    csrr a1, stval
    ret

.Lkernel_fault:
    csrw sscratch, zero
    csrr a0, scause
    csrr a1, stval
    csrr a2, sepc
    tail rv_kernel_fault
