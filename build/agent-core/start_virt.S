/* AOS ESP32 最小身体 —— qemu-system-riscv32 virt 启动（RV32IMC，无 FPU） */
    .section .text.init
    .globl _start
    .type _start, @function
_start:
    .option push
    .option norelax
    la      sp, _stack_top
    .option pop
    la      t0, __bss_start
    la      t1, __bss_end
1:
    bgeu    t0, t1, 2f
    sb      zero, 0(t0)
    addi    t0, t0, 1
    j       1b
2:
    call    body_main
    call    board_exit
3:
    j       3b
    .size _start, . - _start
