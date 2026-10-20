/* Independently written path-choice test API in our libkernel double.
 * Behavioural source: m3-sandbox-path.md. This is not Sony's implementation.
 */
static long path_call(long nr, long a, long b, long c, int *failed)
{
    register long r8 __asm__("r8") = 0;
    register long r9 __asm__("r9") = 0;
    register long r10 __asm__("r10") = 0;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1"
                     : "+a"(nr), "=r"(carry), "+r"(r8), "+r"(r9), "+r"(r10)
                     : "D"(a), "S"(b), "d"(c)
                     : "rcx", "r11", "memory", "cc");
    *failed = carry != 0;
    return nr;
}

int testkernel_load_system_module(void)
{
    char word[256], path[300];
    const char *root = "system", *suffix = "/common/lib/bootdep.sprx";
    unsigned long len = 255, n = 0, i;
    int failed, handle = -1;
    long r = path_call(585, 0, 0, 0, &failed);

    if (failed)
        return -(int)r;
    if (r != 0) {
        r = path_call(602, 0, (long)word, (long)&len, &failed);
        if (failed)
            return -(int)r;
        root = word;
        /* Bound the test helper even if the kernel returns malformed data. */
        word[255] = 0;
    }
    path[n++] = '/';
    for (i = 0; root[i]; i++) path[n++] = root[i];
    for (i = 0; suffix[i]; i++) path[n++] = suffix[i];
    path[n] = 0;
    r = path_call(594, (long)path, 0, (long)&handle, &failed);
    return failed ? -(int)r : handle;
}
