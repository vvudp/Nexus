OUTPUT_FORMAT(elf64-x86-64)
ENTRY(_start)
SECTIONS
{
    . = 0x100000;
    .text : {
        __text_start = .;
        KEEP(*(.multiboot))
        KEEP(*(.text.boot))
        *(.text .text.*)
    }
    .rodata ALIGN(4096) : {
        __rodata_start = .;
        *(.rodata .rodata.*)
    }
    .data ALIGN(4096) : {
        __data_start = .;
        *(.data .data.*) *(.got .got.*)
    }
    .bss (NOLOAD) : {
        __bss_start = .;
        *(.bss .bss.*) *(COMMON)
        . = ALIGN(16);
        . += 512K;
        __stack_top = .;
        __bss_end = .;
    }
    ASSERT(__bss_end < 128M, "kernel exceeds PC RAM")
    /DISCARD/ : { *(.eh_frame*) *(.comment*) *(.note*) }
}
