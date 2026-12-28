// QEMU virt with GICv2 and PSCI (HVC), entered at EL1.
.section .text.boot,"ax"
.global _start
_start:
    msr daifset, #0xf
    msr spsel, #1
    ldr x0, =__stack_top
    mov sp, x0
    adr x0, vectors
    msr vbar_el1, x0
    isb

    ldr x0, =__bss_start
    ldr x1, =__bss_end
1:
    cmp x0, x1
    b.hs kmain
    stp xzr, xzr, [x0], #16
    b 1b

.macro vector target
    .balign 128
    b \target
.endm

.balign 2048
vectors:
    .rept 8                     // current EL, either stack
    vector kernel_exception
    .endr
    vector user_sync            // EL0, AArch64
    vector user_irq
    vector kernel_exception
    vector kernel_exception
    .rept 4                     // EL0, AArch32 (unsupported)
    vector kernel_exception
    .endr
    .balign 128

kernel_exception:
    mrs x0, esr_el1
    mrs x1, far_el1
    mrs x2, elr_el1
    b arm_kernel_fault

// The kernel continuation and context pointer remain on SP_EL1. EL0
// runs with its own SP. The next synchronous exception or IRQ returns
// directly to the caller of arm_enter, with interrupts masked again.
.global arm_enter
arm_enter:
    stp x18, x19, [sp, #-112]!
    stp x20, x21, [sp, #16]
    stp x22, x23, [sp, #32]
    stp x24, x25, [sp, #48]
    stp x26, x27, [sp, #64]
    stp x28, x29, [sp, #80]
    stp x30, x0,  [sp, #96]

    ldp x1, x2, [x0, #248]
    msr sp_el0, x1
    msr elr_el1, x2
    ldp x1, x2, [x0, #264]
    msr spsr_el1, x1
    msr tpidr_el0, x2
    ldr x30, [x0, #240]
    ldp x28, x29, [x0, #224]
    ldp x26, x27, [x0, #208]
    ldp x24, x25, [x0, #192]
    ldp x22, x23, [x0, #176]
    ldp x20, x21, [x0, #160]
    ldp x18, x19, [x0, #144]
    ldp x16, x17, [x0, #128]
    ldp x14, x15, [x0, #112]
    ldp x12, x13, [x0, #96]
    ldp x10, x11, [x0, #80]
    ldp x8, x9, [x0, #64]
    ldp x6, x7, [x0, #48]
    ldp x4, x5, [x0, #32]
    ldp x2, x3, [x0, #16]
    ldp x0, x1, [x0]
    eret

user_sync:
    stp x0, x1, [sp, #-16]!
    mov x0, #0
    b save
user_irq:
    stp x0, x1, [sp, #-16]!
    mov x0, #1
save:
    ldr x1, [sp, #120]          // context pointer at 16 + 104
    stp x2, x3, [x1, #16]
    stp x4, x5, [x1, #32]
    stp x6, x7, [x1, #48]
    stp x8, x9, [x1, #64]
    stp x10, x11, [x1, #80]
    stp x12, x13, [x1, #96]
    stp x14, x15, [x1, #112]
    stp x16, x17, [x1, #128]
    stp x18, x19, [x1, #144]
    stp x20, x21, [x1, #160]
    stp x22, x23, [x1, #176]
    stp x24, x25, [x1, #192]
    stp x26, x27, [x1, #208]
    stp x28, x29, [x1, #224]
    mrs x2, sp_el0
    stp x30, x2, [x1, #240]
    mrs x2, elr_el1
    mrs x3, spsr_el1
    stp x2, x3, [x1, #256]
    mrs x2, tpidr_el0
    str x2, [x1, #272]
    ldp x2, x3, [sp], #16
    stp x2, x3, [x1]
    clrex

    ldp x30, x1, [sp, #96]
    ldp x28, x29, [sp, #80]
    ldp x26, x27, [sp, #64]
    ldp x24, x25, [sp, #48]
    ldp x22, x23, [sp, #32]
    ldp x20, x21, [sp, #16]
    ldp x18, x19, [sp], #112
    ret
