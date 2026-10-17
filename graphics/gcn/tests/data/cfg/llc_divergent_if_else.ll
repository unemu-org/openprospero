; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; A divergent if/else on a VGPR compare.
; expect-loops: 0

define amdgpu_ps void @main(float %a, float %b) {
entry:
  %c = fcmp olt float %a, %b
  br i1 %c, label %then, label %else
then:
  %x = fmul float %a, %b
  br label %end
else:
  %y = fadd float %a, %b
  br label %end
end:
  %r = phi float [%x, %then], [%y, %else]
  call void @llvm.amdgcn.exp.f32(i32 0, i32 15, float %r, float %r, float %r, float %r, i1 true, i1 true)
  ret void
}

declare void @llvm.amdgcn.kill(i1)
declare void @llvm.amdgcn.exp.f32(i32, i32, float, float, float, float, i1, i1)
