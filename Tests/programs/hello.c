/* A small program with source lines, for testing the debugger:
   Tests/programs/build.sh makes build/tests/hello.elf. */
typedef unsigned int u32;
#define GP0 (*(volatile u32 *)0x1F801810)
#define GP1 (*(volatile u32 *)0x1F801814)

volatile int frames;

static void putchar_(char c) {
    register int a0 __asm__("a0") = c;
    register int t1 __asm__("t1") = 0x3C;
    register int t2 __asm__("t2") = 0xA0;
    __asm__ volatile("jalr %2" : "+r"(a0), "+r"(t1), "+r"(t2) : : "ra", "v0", "v1", "a1", "a2", "a3", "t0", "t3", "t4", "t5", "t6", "t7", "t8", "t9", "at", "memory");
}

__attribute__((noinline)) void print(const char *s) {
    while (*s) putchar_(*s++);
}

__attribute__((noinline)) int triangle(int x, int y) {
    GP0 = 0x300000FF;
    GP0 = (u32)y << 16 | (u32)x;
    GP0 = 0x0000FF00;
    GP0 = (u32)(y + 80) << 16 | (u32)(x + 50);
    GP0 = 0x00FF0000;
    GP0 = (u32)(y + 80) << 16 | (u32)(x - 50);
    return x + y;
}

int main(void) {
    print("Hello from hello.c\n");
    GP1 = 0;
    GP1 = 0x03000000;
    GP0 = 0xE4000000 | 239 << 10 | 319;
    GP0 = 0xE1000400;
    for (;;) {
        frames++;
        triangle(160, 60);
    }
}
