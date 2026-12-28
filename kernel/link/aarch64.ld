OUTPUT_ARCH(aarch64)
ENTRY(_start)

SECTIONS
{
  /* QEMU virt loads a raw AArch64 Image at RAM + 512 KiB. */
  . = 0x40080000;
  __text_start = .;
  .text : {
    KEEP(*(.text.boot))
    *(.text .text.*)
  }
  __text_end = .;
  .rodata : ALIGN(4096) { *(.rodata .rodata.*) }
  __ro_end = .;
  ASSERT(__ro_end <= 0x40200000, "read-only image exceeds the first RAM table")
  .data : ALIGN(4096) { *(.data .data.* .got .got.*) }
  .bss (NOLOAD) : ALIGN(4096) {
    __bss_start = .;
    *(.bss .bss.* COMMON)
    . = ALIGN(16);
    __bss_end = .;
    . += 512K;
    __stack_top = .;
  }
  ASSERT(__stack_top <= 0x48000000, "kernel exceeds 128 MiB of RAM")
  /DISCARD/ : { *(.eh_frame* .comment .note*) }
}
