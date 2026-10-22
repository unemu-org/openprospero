/* Native ET_EXEC with a stray OS-specific PHDR; also supports native rtld. */
PHDRS
{
	text PT_LOAD FILEHDR PHDRS FLAGS(5);
	data PT_LOAD FLAGS(6);
	fake 0x61000001 FLAGS(4);
#ifdef DYNAMIC
	interp PT_INTERP FLAGS(4);
	dynamic PT_DYNAMIC FLAGS(6);
#endif
}
SECTIONS
{
	. = 0x200000 + SIZEOF_HEADERS;
#ifdef DYNAMIC
	.interp : { *(.interp) } :text :interp
#endif
	.text : { *(.text .text.*) } :text
	.rodata : { *(.rodata .rodata.*) } :text
	.fake_procparam : { *(.fake_procparam) } :text :fake
#ifdef DYNAMIC
	.dynsym : { *(.dynsym) } :text
	.dynstr : { *(.dynstr) } :text
	.hash : { *(.hash) } :text
	.gnu.hash : { *(.gnu.hash) } :text
	.rela.dyn : { *(.rela.dyn) } :text
#endif
	. = ALIGN(0x1000);
#ifdef DYNAMIC
	.dynamic : { *(.dynamic) } :data :dynamic
#endif
	.data : { *(.data .data.*) BYTE(0) } :data
	.bss : { *(.bss .bss.*) *(COMMON) } :data
	/DISCARD/ : { *(.comment) *(.note*) *(.eh_frame*) }
}
ENTRY(_start)
