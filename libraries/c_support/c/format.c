/*
 * C library formatting functions for targets without a C library.
 *
 * The C libraries that Xila links (LVGL, WAMR) call `vsnprintf` and
 * `snprintf`. The formatter is eyalroz/printf 6.2.0 (`printf/`, MIT licence),
 * compiled once by `build.rs` as part of this file.
 *
 * `PRINTF_VISIBILITY static` gives every eyalroz/printf function internal
 * linkage. Its own names, such as `fctprintf`, then cannot clash with another
 * library: the ESP32 and ESP32-S3 radio libraries link `libprintf.a`, which
 * defines `fctprintf` and the whole `printf` family.
 *
 * `vsnprintf` and `snprintf` are exported only on targets without a C library
 * (`XILA_EXPORT_C_LIBRARY_NAMES`), and they are weak. A strong definition,
 * such as the one of `libprintf.a`, replaces them, and the linker discards
 * this formatter, so the firmware holds one copy only
 * (xila-project/core#1219).
 *
 * `build.rs` sets `PRINTF_SUPPORT_DECIMAL_SPECIFIERS` to 0: `%f` then prints a
 * literal `f` and does not consume its argument. LVGL (`LV_USE_FLOAT` 0) and
 * WAMR do not use `%f`.
 *
 * `c_support_snprintf` exists for the host tests of `src/format.rs`. Section
 * garbage collection removes it from the firmware.
 *
 * Keep this file in C: a Rust function that receives a `va_list` from C reads
 * wrong data on Xtensa (xila-project/applications#469).
 */

#define PRINTF_VISIBILITY static
#include "printf/printf.c"

/* The output hook of eyalroz/printf's `printf_`. Nothing calls `printf_`, so
 * the compiler removes both. */
static void putchar_(char character)
{
    (void)character;
}

#ifdef XILA_EXPORT_C_LIBRARY_NAMES

__attribute__((weak)) int vsnprintf(char *buffer, size_t count, const char *format,
                                    va_list arguments)
{
    return vsnprintf_(buffer, count, format, arguments);
}

__attribute__((weak)) int snprintf(char *buffer, size_t count, const char *format, ...)
{
    va_list arguments;
    va_start(arguments, format);
    int length = vsnprintf_(buffer, count, format, arguments);
    va_end(arguments);
    return length;
}

#endif

int c_support_snprintf(char *buffer, size_t count, const char *format, ...)
{
    va_list arguments;
    va_start(arguments, format);
    int length = vsnprintf_(buffer, count, format, arguments);
    va_end(arguments);
    return length;
}
