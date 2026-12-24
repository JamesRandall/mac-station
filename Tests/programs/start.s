    .set noreorder
    .globl _start
_start:
    lui     $sp, 0x801F
    jal     main
    ori     $sp, $sp, 0xFFF0
1:  b       1b
    nop
