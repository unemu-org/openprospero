; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; A uniform if on an SGPR compare (s_cbranch_scc).
; expect-loops: 0

define amdgpu_ps void @main(float %a, i32 inreg %u) {
entry:
  %c = icmp eq i32 %u, 3
  br i1 %c, label %then, label %end
then:
  %x = fmul float %a, %a
  br label %end
end:
  %r = phi float [%x, %then], [%a, %entry]
  call void @llvm.amdgcn.exp.f32(i32 0, i32 15, float %r, float %r, float %r, float %r, i1 true, i1 true)
  ret void
}

declare void @llvm.amdgcn.kill(i1)
declare void @llvm.amdgcn.exp.f32(i32, i32, float, float, float, float, i1, i1)
