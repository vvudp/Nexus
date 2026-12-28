OUTPUT_ARCH(riscv)
ENTRY(_start)

MEMORY {
    RAM (rwx) : ORIGIN = 0x80000000, LENGTH = 128M
}

SECTIONS {
    .text : {
        KEEP(*(.text.boot))
        *(.text .text.*)
        . = ALIGN(4096);
        __text_end = .;
    } > RAM

    .rodata : {
        *(.rodata .rodata.* .srodata .srodata.*)
        . = ALIGN(4096);
        __rodata_end = .;
    } > RAM

    .data : {
        *(.data .data.* .got .got.*)
        PROVIDE(__global_pointer$ = . + 0x800);
        *(.sdata .sdata.*)
    } > RAM

    .bss (NOLOAD) : {
        . = ALIGN(16);
        __bss_start = .;
        *(.sbss .sbss.* .bss .bss.* COMMON)
        . = ALIGN(16);
        __bss_end = .;
        . += 1M;
        __stack_top = .;
    } > RAM

    /DISCARD/ : { *(.eh_frame .eh_frame_hdr) }
}
