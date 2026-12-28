// The scheduler runs with IF clear. Save the caller's callee-saved registers,
// then make its current stack top the destination of a privilege switch.
.section .text,"ax"
.global enter_user
enter_user:
    push rbx
    push rbp
    push r12
    push r13
    push r14
    push r15
    push rdi
    mov [rip + tss + 4], rsp
    mov rsp, rdi
    pop rax
    pop rbx
    pop rcx
    pop rdx
    pop rbp
    pop rsi
    pop rdi
    pop r8
    pop r9
    pop r10
    pop r11
    pop r12
    pop r13
    pop r14
    pop r15
    add rsp, 16                 // discard previous vector and error
    iretq

// Provide a uniform stack layout for exceptions with and without error codes.
.macro isr n
    .pushsection .rodata,"a"
    .quad isr_\n
    .popsection
isr_\n:
    .if (\n != 8) && (\n < 10 || \n > 14) && (\n != 17) && (\n != 21) && (\n != 29) && (\n != 30)
        push 0
    .endif
    push \n
    jmp trap_common
.endm
.pushsection .rodata,"a"
.balign 8
.global isr_table
isr_table:
.popsection
.irp vector,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32,128
    isr \vector
.endr

trap_common:
    cld
    test byte ptr [rsp + 24], 3
    jz from_kernel
    push r15
    push r14
    push r13
    push r12
    push r11
    push r10
    push r9
    push r8
    push rdi
    push rsi
    push rbp
    push rdx
    push rcx
    push rbx
    push rax
    // TSS.RSP0 is 16-byte aligned. Just above the trap frame sits
    // the Context pointer that enter_user saved on the kernel stack.
    mov rsi, rsp
    mov rdi, [rsp + 22*8]
    mov ecx, 22
    rep movsq
    lea rsp, [rsi + 8]
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbp
    pop rbx
    ret
from_kernel:
    cmp qword ptr [rsp], 32
    jne kernel_fault
    // IRQ0 interrupted idle(). Acknowledge the master PIC and drop the
    // vector/error pair. IRETQ restores the interrupted kernel stack.
    push rax
    mov al, 0x20
    out 0x20, al
    pop rax
    add rsp, 16
    iretq
kernel_fault:
    mov rdi, [rsp]
    mov rsi, [rsp + 8]
    mov rdx, [rsp + 16]
    and rsp, -16
    call x86_kernel_exception
    ud2
