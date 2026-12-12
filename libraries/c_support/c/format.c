/*
 * C library formatting functions for targets without a C library.
 *
 * The C libraries that Xila links (LVGL, WAMR) call `vsnprintf` and
 * `snprintf`. The formatter is eyalroz/printf 6.2.0 (`printf/`, MIT licence),
 * compiled once by `build.rs`. Its functions have a trailing underscore, so
 * these two functions give it the standard names.
 *
 * Both definitions are weak. A binary library can bring its own strong
 * definitions: on the ESP32 and the ESP32-S3, the radio libraries always link
 * `libprintf.a`, which defines the whole `printf` family. The linker then uses
 * those and discards this formatter, so the firmware holds one copy only
 * (xila-project/core#1219).
 *
 * Keep this file in C: a Rust function that receives a `va_list` from C reads
 * wrong data on Xtensa (xila-project/applications#469).
 */

#include <stdarg.h>
#include <stddef.h>

#include <printf/printf.h>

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
