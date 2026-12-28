// QEMU's Multiboot 1 loader starts in flat 32-bit protected mode.
.section .multiboot,"a"
.balign 4
.long 0x1badb002, 3, -(0x1badb002 + 3)

.section .bss,"aw",@nobits
.balign 4096
pml4:           .skip 4096
pdp:            .skip 4096
.global boot_pd
boot_pd:        .skip 4096
.global user_pt
user_pt:        .skip 4096
.balign 16
tss:            .skip 104

.section .data,"aw"
.balign 16
gdt:
    .quad 0
    .quad 0x00af9a000000ffff    // 08 kernel code
    .quad 0x00cf92000000ffff    // 10 kernel data
    .quad 0x00cff2000000ffff    // 18 user data
    .quad 0x00affa000000ffff    // 20 user code
tss_desc:
    .quad 0x0000890000000067    // 28 available TSS, limit 103
    .quad 0
gdt_ptr:
    .word gdt_ptr - gdt - 1
    .long gdt

.section .text.boot,"ax"
.code32
.global _start
_start:
    cli
    cld
    mov edi, offset __bss_start
    mov ecx, offset __bss_end
    sub ecx, edi
    xor eax, eax
    rep stosb

    // Temporary identity map with supervisor-only 2 MiB pages.
    // Rust replaces this with W^X 4 KiB mappings before enabling users.
    mov eax, offset pdp
    or eax, 7
    mov [pml4], eax
    mov eax, offset boot_pd
    or eax, 7
    mov [pdp], eax
    mov edi, offset boot_pd
    mov eax, 0x83
    mov ecx, {kernel_slots}
1:
    mov [edi], eax
    add edi, 8
    add eax, 0x200000
    loop 1b
    mov eax, offset user_pt
    or eax, 7
    mov [boot_pd + {user_offset}], eax

    mov eax, offset tss
    mov [tss_desc + 2], ax
    shr eax, 16
    mov [tss_desc + 4], al
    mov [tss_desc + 7], ah
    mov word ptr [tss + 102], 104   // no userspace I/O bitmap
    lgdt [gdt_ptr]

    mov eax, cr4
    or eax, 1 << 5                 // PAE
    mov cr4, eax
    mov eax, offset pml4
    mov cr3, eax
    mov ecx, 0xc0000080
    rdmsr
    or eax, (1 << 8) | (1 << 11)  // LME and NXE
    wrmsr
    mov eax, cr0
    or eax, (1 << 31) | (1 << 16) | (1 << 2) // paging, WP, no shared x87 state
    mov cr0, eax
    .byte 0xea
    .long long_mode
    .word 0x08
.code64
long_mode:
    mov ax, 0x10
    mov ss, ax
    mov ds, ax
    mov es, ax
    mov ax, 0x28
    ltr ax
    lea rsp, [rip + __stack_top]
    xor ebp, ebp
    call kmain
    ud2
