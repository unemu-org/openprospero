/* Own-title bounds: 608 does not enumerate PT_SCE_RELRO on our VM. */
SECTIONS {
  HIDDEN(op_d599_got_start = ADDR(.got.plt));
  HIDDEN(op_d599_got_end = ADDR(.got.plt) + SIZEOF(.got.plt));
}
INSERT AFTER .got.plt;
