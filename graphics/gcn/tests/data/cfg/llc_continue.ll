; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; A loop with a divergent continue and a divergent break.
; expect-loops: 1

define amdgpu_ps void @main(float %a, float %b, i32 %n) {
entry:
  br label %loop
loop:
  %i = phi i32 [0, %entry], [%i1, %latch]
  %acc = phi float [%a, %entry], [%acc2, %latch]
  %skip = fcmp olt float %acc, %b
  br i1 %skip, label %latch, label %body
body:
  %acc1 = fmul float %acc, %a
  %brk = fcmp ogt float %acc1, 1000.0
  br i1 %brk, label %exit, label %latch
latch:
  %acc2 = phi float [%acc, %loop], [%acc1, %body]
  %i1 = add i32 %i, 1
  %d = icmp slt i32 %i1, %n
  br i1 %d, label %loop, label %exit
exit:
  %r = phi float [%acc1, %body], [%acc2, %latch]
  call void @llvm.amdgcn.exp.f32(i32 0, i32 15, float %r, float %r, float %r, float %r, i1 true, i1 true)
  ret void
}

declare void @llvm.amdgcn.kill(i1)
declare void @llvm.amdgcn.exp.f32(i32, i32, float, float, float, float, i1, i1)
