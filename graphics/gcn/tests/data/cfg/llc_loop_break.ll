; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; A divergent loop with a break and a divergent trip count.
; expect-loops: 1

define amdgpu_ps void @main(float %a, i32 %n) {
entry:
  br label %loop
loop:
  %i = phi i32 [0, %entry], [%i1, %cont]
  %acc = phi float [%a, %entry], [%acc1, %cont]
  %acc1 = fmul float %acc, %a
  %brk = fcmp ogt float %acc1, 100.0
  br i1 %brk, label %exit, label %cont
cont:
  %i1 = add i32 %i, 1
  %done = icmp eq i32 %i1, %n
  br i1 %done, label %exit, label %loop
exit:
  %r = phi float [%acc1, %loop], [%acc1, %cont]
  call void @llvm.amdgcn.exp.f32(i32 0, i32 15, float %r, float %r, float %r, float %r, i1 true, i1 true)
  ret void
}

declare void @llvm.amdgcn.kill(i1)
declare void @llvm.amdgcn.exp.f32(i32, i32, float, float, float, float, i1, i1)
