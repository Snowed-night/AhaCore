.altmacro
.macro SAVE_GP n
    sd x\n, \n*8(sp)
.endm
.macro LOAD_GP n
    ld x\n, \n*8(sp)
.endm
    .section .text.trampoline
    .globl __alltraps
    .globl __restore
    .align 2
__alltraps:
    csrrw sp, sscratch, sp
    # now sp->*TrapContext in user space, sscratch->user stack
    # save other general purpose registers
    sd x1, 1*8(sp)
    # skip sp(x2), we will save it later
    sd x3, 3*8(sp)
    sd x4, 4*8(sp)
    # save x5~x31
    .set n, 5
    .rept 27
        SAVE_GP %n
        .set n, n+1
    .endr
    # we can use t0/t1/t2 freely, because they have been saved in TrapContext
    csrr t0, sstatus
    csrr t1, sepc
    sd t0, 32*8(sp)
    sd t1, 33*8(sp)
    .option push
    .option arch, +d
    li t2, 0x6000
    and t2, t0, t2
    beqz t2, 1f
    frcsr t2
    sd t2, 552(sp)
    fsd f0, 296(sp)
    fsd f1, 304(sp)
    fsd f2, 312(sp)
    fsd f3, 320(sp)
    fsd f4, 328(sp)
    fsd f5, 336(sp)
    fsd f6, 344(sp)
    fsd f7, 352(sp)
    fsd f8, 360(sp)
    fsd f9, 368(sp)
    fsd f10, 376(sp)
    fsd f11, 384(sp)
    fsd f12, 392(sp)
    fsd f13, 400(sp)
    fsd f14, 408(sp)
    fsd f15, 416(sp)
    fsd f16, 424(sp)
    fsd f17, 432(sp)
    fsd f18, 440(sp)
    fsd f19, 448(sp)
    fsd f20, 456(sp)
    fsd f21, 464(sp)
    fsd f22, 472(sp)
    fsd f23, 480(sp)
    fsd f24, 488(sp)
    fsd f25, 496(sp)
    fsd f26, 504(sp)
    fsd f27, 512(sp)
    fsd f28, 520(sp)
    fsd f29, 528(sp)
    fsd f30, 536(sp)
    fsd f31, 544(sp)
1:
    .option pop
    # read user stack from sscratch and save it in TrapContext
    csrr t2, sscratch
    sd t2, 2*8(sp)
    # load kernel_satp into t0
    ld t0, 34*8(sp)
    # load trap_handler into t1
    ld t1, 36*8(sp)
    # move to kernel_sp
    ld sp, 35*8(sp)
    # switch to kernel space
    csrw satp, t0
    sfence.vma
    # jump to trap_handler
    jr t1

__restore:
    # a0: *TrapContext in user space(Constant); a1: user space token
    # switch to user space
    csrw satp, a1
    sfence.vma
    csrw sscratch, a0
    mv sp, a0
    # now sp points to TrapContext in user space, start restoring based on it
    # restore sstatus/sepc
    ld t0, 32*8(sp)
    ld t1, 33*8(sp)
    csrw sstatus, t0
    csrw sepc, t1
    .option push
    .option arch, +d
    li t2, 0x6000
    csrs sstatus, t2
    ld t2, 552(sp)
    fscsr t2
    fld f0, 296(sp)
    fld f1, 304(sp)
    fld f2, 312(sp)
    fld f3, 320(sp)
    fld f4, 328(sp)
    fld f5, 336(sp)
    fld f6, 344(sp)
    fld f7, 352(sp)
    fld f8, 360(sp)
    fld f9, 368(sp)
    fld f10, 376(sp)
    fld f11, 384(sp)
    fld f12, 392(sp)
    fld f13, 400(sp)
    fld f14, 408(sp)
    fld f15, 416(sp)
    fld f16, 424(sp)
    fld f17, 432(sp)
    fld f18, 440(sp)
    fld f19, 448(sp)
    fld f20, 456(sp)
    fld f21, 464(sp)
    fld f22, 472(sp)
    fld f23, 480(sp)
    fld f24, 488(sp)
    fld f25, 496(sp)
    fld f26, 504(sp)
    fld f27, 512(sp)
    fld f28, 520(sp)
    fld f29, 528(sp)
    fld f30, 536(sp)
    fld f31, 544(sp)
    .option pop
    ld x4, 4*8(sp)
    ld x1, 1*8(sp)
    ld x3, 3*8(sp)
    .set n, 5
    .rept 27
        LOAD_GP %n
        .set n, n+1
    .endr
    # back to user stack
    ld sp, 2*8(sp)
    sret

    .section .data
    # emergency stack for kernel trap
    # in order to print trap info even if the kernel stack is corrupted.
__emergency:
    .align 4
    .space 1024 * 4
__emergency_end:


    .section .text
    .globl __trap_from_kernel
    # 2^2=4 bytes aligned for stvec
    .align 2
__trap_from_kernel:
    addi sp, sp, -272
    sd x1, 8(sp)
    .set n, 3
    .rept 29
        SAVE_GP %n
        .set n, n+1
    .endr
    csrr t0, sstatus
    csrr t1, sepc
    sd t0, 256(sp)
    sd t1, 264(sp)
    call trap_from_kernel
    ld t0, 256(sp)
    ld t1, 264(sp)
    csrw sstatus, t0
    csrw sepc, t1
    ld x1, 8(sp)
    .set n, 3
    .rept 29
        LOAD_GP %n
        .set n, n+1
    .endr
    addi sp, sp, 272
    sret
