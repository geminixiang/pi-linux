/* One RX segment including the ELF headers, no load-time relocations. */
PHDRS {
    image PT_LOAD FILEHDR PHDRS FLAGS(5);
    dynamic PT_DYNAMIC FLAGS(4);
}
SECTIONS {
    . = SIZEOF_HEADERS;
    .text : { *(.text .text.*) } :image
    .rodata : { *(.rodata .rodata.*) } :image
    .hash : { *(.hash) } :image
    .dynsym : { *(.dynsym) } :image
    .dynstr : { *(.dynstr) } :image
    .gnu.version : { *(.gnu.version) } :image
    .gnu.version_d : { *(.gnu.version_d) } :image
    .dynamic : { *(.dynamic) } :image :dynamic
    ASSERT(. <= 4096, "vDSO must fit one RX page")
    ASSERT(SIZEOF(.rela.dyn) == 0, "vDSO must not need relocation")
    .rela.dyn : { *(.rela*) } :image
    HIDDEN(clock_page = -4096);
    /DISCARD/ : { *(.comment .eh_frame*) }
}
VERSION {
    LINUX_2.6.39 {
        global: __kernel_clock_gettime; __kernel_clock_getres; __kernel_gettimeofday;
        local: *;
    };
}
