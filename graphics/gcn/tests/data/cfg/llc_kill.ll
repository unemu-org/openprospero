; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; Two kills, one inside a divergent if: the shared early-exit block.
; expect-loops: 0

define amdgpu_ps void @main(float %a, float %b) {
entry:
  %c = fcmp olt float %a, 0.0
  call void @llvm.amdgcn.kill(i1 %c)
  %d = fcmp olt float %b, %a
  br i1 %d, label %t, label %e
t:
  %c2 = fcmp olt float %b, 0.5
  call void @llvm.amdgcn.kill(i1 %c2)
  br label %e
e:
  call void @llvm.amdgcn.exp.f32(i32 0, i32 15, float %a, float %b, float %a, float %b, i1 true, i1 true)
  ret void
}

declare void @llvm.amdgcn.kill(i1)
declare void @llvm.amdgcn.exp.f32(i32, i32, float, float, float, float, i1, i1)
