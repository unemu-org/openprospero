# T2: GnmCompositor waits for an EOP event (op-mol.76, 2026-10-25)

S24 r86 (`obj/s24/runs/r86`, branch t2/comp-stall tooling on main 2cb8d1a) captured the compositor's
GPU work and the final thread states. MEASURED:

- **One submit** from GnmCompositor on queue 3, three IBs. The PM4 decoder (`graphics/pm4`) lists
  `CLEAR_STATE`, `CONTEXT_CONTROL`, 52 `SET_CONTEXT_REG`, 25 `SET_SH_REG`, one `SET_UCONFIG_REG`,
  `NUM_INSTANCES`, one `DRAW_INDEX_AUTO`, two `ACQUIRE_MEM`, eight `NOP` and **six `EVENT_WRITE_EOP`**
  (`gpu-ib-decoded.txt`).
- Every `EVENT_WRITE_EOP` has `data_sel=4` (write the 64-bit GPU timestamp) and targets a label in
  `0xff8000500..0xff8000618`; the last one also has `int_sel=2` (raise the EOP interrupt after the
  write is confirmed).
- GnmCompositor's main thread sleeps in `kqread`; its IPC worker waits for client state 6; ShellUI
  waits for the reply to compositor command 0 (`stacks.txt`, `gpu-ipc-summary.json`).

Conclusion: the compositor waits for the EOP event of its first submit. Nothing executes PM4 in the VM,
so no label is written and no EOP event is delivered. This is the GPU execution boundary; the next step
is the no-draw executor in the opgpu runtime (op-xe1.1, owner decision 2026-10-25), which must at least
execute `EVENT_WRITE_EOP` (timestamp write, EOP event delivery for `int_sel=2`) and skip the draw.
