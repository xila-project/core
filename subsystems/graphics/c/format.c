/*
 * LVGL's formatting hooks (`LV_USE_STDLIB_SPRINTF LV_STDLIB_CUSTOM`).
 *
 * They forward to the C library `vsnprintf`: the system one on hosted targets,
 * the one of `c_support` or of a linked binary library on the others
 * (xila-project/core#1219). This does not use `LV_STDLIB_CLIB`, because
 * LVGL's `lv_sprintf_clib.c` includes <stdio.h>, which the freestanding clang
 * builds do not have.
 *
 * Keep this file in C: a Rust function that receives a `va_list` from C reads
 * wrong data on Xtensa (xila-project/applications#469).
 */

#include <stdarg.h>
#include <stddef.h>

int vsnprintf(char *buffer, size_t count, const char *format, va_list arguments);

int lv_vsnprintf(char *buffer, size_t count, const char *format, va_list arguments)
{
    return vsnprintf(buffer, count, format, arguments);
}

int lv_snprintf(char *buffer, size_t count, const char *format, ...)
{
    va_list arguments;
    va_start(arguments, format);
    int length = vsnprintf(buffer, count, format, arguments);
    va_end(arguments);
    return length;
}
