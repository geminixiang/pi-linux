/* Put the two RW pages in separate PT_LOADs with adjacent guest addresses. */
ENTRY(_start)
PHDRS {
    text PT_LOAD FLAGS(5);
    lo PT_LOAD FLAGS(6);
    hi PT_LOAD FLAGS(6);
    ro PT_LOAD FLAGS(4);
    far PT_LOAD FLAGS(6);
}
SECTIONS {
    . = 0x210000;
    .text : { *(.text) } :text
    . = ALIGN(4096);
    .lo (NOLOAD) : { *(.lo) } :lo
    . = ALIGN(4096);
    .hi (NOLOAD) : { *(.hi) } :hi
    . = ALIGN(4096);
    .ro : { *(.ro) } :ro
    .far ADDR(.lo) + 0x400000 (NOLOAD) : { *(.far) } :far
}
